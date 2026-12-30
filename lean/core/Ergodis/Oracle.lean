import Ergodis.Support
import Lean

/-!
# Direct Lean 4 -> Ergodis elaborator and `by ergodis` tactic (zero Mathlib, zero Python)

Reflects a Lean `Program n` directly in `MetaM`, serializes it in memory to
`finite-min-plus-rules.v1` JSON, pipes it on stdin to `ergodis rules-cert --input - --support`,
and kernel-checks the returned support certificate in a single pass.

No external JSON fixture files, no Python/ctypes wrapper, and no custom axioms.
-/

namespace Ergodis
open Lean Meta Elab Term Tactic

private def byteLimit : Nat := 1048576

private def resolveBinary : IO String := do
  if let some bin ← IO.getEnv "ERGODIS_BIN" then
    return bin
  let candidates : List String := [
    "../../target/release/ergodis",
    "../../../.cache/ergodis/target/ergodis/release/ergodis",
    "ergodis"
  ]
  for cand in candidates do
    if cand == "ergodis" then
      return cand
    if ← System.FilePath.pathExists cand then
      return cand
  return "ergodis"

private def timeoutMillis : IO Nat := do
  match (← IO.getEnv "ERGODIS_RULE_ORACLE_TIMEOUT_MS") with
  | some text => pure (text.trimAscii.toString.toNat?.getD 60000)
  | none => pure 60000

private def runErgodisRulesCert (jsonInput : String) : IO String := do
  let bin ← resolveBinary
  let child ← IO.Process.spawn
    { cmd := bin
      args := #["rules-cert", "--input", "-", "--support"]
      stdin := .piped
      stdout := .piped
      stderr := .piped }
  let child ← do
    let (stdin, child) ← child.takeStdin
    stdin.putStr jsonInput
    stdin.flush
    pure child
  let reader ← IO.asTask do
    let mut bytes := ByteArray.empty
    repeat
      let chunk ← child.stdout.read (byteLimit + 1 - bytes.size).toUSize
      if chunk.isEmpty then break
      bytes := bytes ++ chunk
      if bytes.size > byteLimit then break
    return bytes
  let errReader ← IO.asTask do
    child.stderr.readToEnd
  let deadline := (← IO.monoMsNow) + (← timeoutMillis)
  let mut timedOut := false
  let mut exitCode : UInt32 := 1
  repeat
    if let some code ← child.tryWait then
      exitCode := code
      break
    if (← IO.monoMsNow) ≥ deadline then
      timedOut := true
      try child.kill catch _ => pure ()
      let _ ← child.wait
      break
    IO.sleep 5
  let bytes ← IO.ofExcept reader.get
  let errMsg ← IO.ofExcept errReader.get
  if timedOut then
    throw <| IO.userError s!"ergodis rules-cert timed out ({bin})"
  if bytes.size > byteLimit then
    throw <| IO.userError "ergodis rules-cert output exceeded 1 MiB byte limit"
  if exitCode != 0 then
    throw <| IO.userError s!"ergodis rules-cert failed (exit {exitCode}): {errMsg.trimAscii.toString}"
  match String.fromUTF8? bytes with
  | some s => pure s
  | none => throw <| IO.userError "ergodis rules-cert returned non-UTF-8 output"

private def evalConcreteNat (e : Expr) : MetaM (Option Nat) := do
  let r ← reduce (skipTypes := true) (skipProofs := true) e
  if let some n := r.rawNatLit? then
    return some n
  if let some n := r.nat? then
    return some n
  return none

private def extractFinVal (e : Expr) : MetaM Nat := do
  if let some n ← evalConcreteNat e then
    return n
  let r ← reduce (skipTypes := true) (skipProofs := true) e
  if r.isAppOfArity ``Fin.mk 3 then
    if let some n ← evalConcreteNat (r.getArg! 1) then
      return n
  throwError "ergodis: could not reduce coordinate/cost expression to a concrete Nat: {r}"

private partial def extractRules (e : Expr) : MetaM (List (Nat × Nat × Nat)) := do
  let r ← reduce (skipTypes := true) (skipProofs := true) e
  if r.isAppOfArity ``List.nil 1 then
    return []
  if r.isAppOfArity ``List.cons 3 then
    let head ← reduce (skipTypes := true) (skipProofs := true) (r.getArg! 1)
    let tail := r.getArg! 2
    if head.isAppOfArity ``ProductRule.mk 4 then
      let out ← extractFinVal (head.getArg! 1)
      let lhs ← extractFinVal (head.getArg! 2)
      let rhs ← extractFinVal (head.getArg! 3)
      let rest ← extractRules tail
      return (out, lhs, rhs) :: rest
    throwError "ergodis: expected ProductRule.mk in Program.rules, got {head}"
  throwError "ergodis: could not reduce Program.rules to a concrete List: {r}"

private def evalInputAt {n : Nat} (P : Program n) (i : Nat) : Nat :=
  if h : i < n then (P.inputs ⟨i, h⟩).val else infinityVal

private def reflectProgramToJson (progExpr : Expr) : MetaM (Nat × String) := do
  let progTy ← whnf (← inferType progExpr)
  unless progTy.isAppOfArity ``Program 1 do
    throwError "ergodis: expected an expression of type `Ergodis.Program n`, got {progTy}"
  let some n ← evalConcreteNat (progTy.getArg! 0)
    | throwError "ergodis: program size `n` must reduce to a concrete Nat, got {progTy.getArg! 0}"
  let mut facts : Array Json := #[]
  for i in [:n] do
    let inpApp ← mkAppM ``evalInputAt #[progExpr, mkNatLit i]
    let cost ← extractFinVal inpApp
    if cost < infinityVal then
      facts := facts.push <| Json.mkObj [
        ("relation", Json.str "s"),
        ("tuple", Json.arr #[Json.num i]),
        ("cost", Json.num cost)
      ]
  let rulesApp ← mkAppM ``Program.rules #[progExpr]
  let ruleTriples ← extractRules rulesApp
  let rulesJson : Array Json := ruleTriples.toArray.map fun (out, lhs, rhs) =>
    Json.mkObj [
      ("head", Json.mkObj [
        ("relation", Json.str "s"),
        ("terms", Json.arr #[Json.mkObj [("constant", Json.num out)]])
      ]),
      ("body", Json.arr #[
        Json.mkObj [
          ("relation", Json.str "s"),
          ("terms", Json.arr #[Json.mkObj [("constant", Json.num lhs)]])
        ],
        Json.mkObj [
          ("relation", Json.str "s"),
          ("terms", Json.arr #[Json.mkObj [("constant", Json.num rhs)]])
        ]
      ])
    ]
  let doc := Json.mkObj [
    ("schema", Json.str "finite-min-plus-rules.v1"),
    ("semiring", Json.str "bounded-min-plus-u32"),
    ("stability", Json.num 0),
    ("domain", Json.num n),
    ("relations", Json.arr #[Json.mkObj [
      ("name", Json.str "s"),
      ("arity", Json.num 1),
      ("input", Json.bool false)
    ]]),
    ("facts", Json.arr facts),
    ("rules", Json.arr rulesJson),
    ("symmetries", Json.arr #[])
  ]
  return (n, doc.compress)

private def decodeSupport (payload : String) (n : Nat) :
    Except String (List Nat × List Nat × List Nat) := do
  let json ← Json.parse payload
  let schema ← json.getObjValAs? String "schema"
  if schema != "finite-min-plus-support-certificate.v1" then
    throw s!"unexpected certificate schema: {schema}"
  let values ← json.getObjValAs? (List Nat) "values"
  let ranks ← json.getObjValAs? (List Nat) "ranks"
  let witnesses ← json.getObjValAs? (List Nat) "witnesses"
  if values.length < n || ranks.length < n || witnesses.length < n then
    throw s!"certificate shorter than program size {n}"
  return (values.take n, ranks.take n, witnesses.take n)

private def costListSyntax (values : List Nat) : TermElabM (TSyntax `term) := do
  let elems ← values.toArray.mapM fun v => do
    let lit := Syntax.mkNumLit (toString v)
    `(⟨$lit, by decide⟩)
  `([$elems,*])

private def natListSyntax (values : List Nat) : TermElabM (TSyntax `term) := do
  let elems := values.toArray.map fun v => Syntax.mkNumLit (toString v)
  `([$elems,*])

/-- Solve a Lean `Program n` in memory via `ergodis rules-cert --input - --support`
and return a kernel-checked `SupportedSolution P`. -/
syntax "ergodis_solve " term : term

elab_rules : term
  | `(ergodis_solve $prog) => do
    let progExpr ← elabTerm prog none
    let (n, jsonReq) ← reflectProgramToJson progExpr
    let rawResp ← liftM (runErgodisRulesCert jsonReq)
    let (values, ranks, witnesses) ← match decodeSupport rawResp n with
      | .ok triple => pure triple
      | .error msg => throwError "ergodis_solve: {msg}"
    let vStx ← costListSyntax values
    let rStx ← natListSyntax ranks
    let wStx ← natListSyntax witnesses
    let proofStx ← `(SupportedSolution.mk (P := $prog) $vStx $rStx $wStx (by decide))
    elabTerm proofStx none

/-- Tactic `by ergodis`: closes goals of the form `SupportedSolution P`,
`IsLeastCost P (listState vals)` or `IsLeastClosed P (listState vals)`. Prefer
`IsLeastCost`: it says that an infinite value has no derivation. All three forms
fail for a program in which a derivable fact costs `infinityVal` or more. -/
syntax "ergodis" : tactic

elab_rules : tactic
  | `(tactic| ergodis) => withMainContext do
    let goal ← instantiateMVars (← getMainTarget)
    if goal.isAppOfArity ``SupportedSolution 2 then
      let progExpr := goal.getArg! 1
      let (n, jsonReq) ← reflectProgramToJson progExpr
      let rawResp ← liftM (runErgodisRulesCert jsonReq)
      let (values, ranks, witnesses) ← match decodeSupport rawResp n with
        | .ok triple => pure triple
        | .error msg => throwError "ergodis tactic: {msg}"
      let vStx ← costListSyntax values
      let rStx ← natListSyntax ranks
      let wStx ← natListSyntax witnesses
      evalTactic (← `(tactic| exact SupportedSolution.mk $vStx $rStx $wStx (by decide)))
    else if goal.isAppOfArity ``IsLeastClosed 3 || goal.isAppOfArity ``IsLeastCost 3 then
      let progExpr := goal.getArg! 1
      let (n, jsonReq) ← reflectProgramToJson progExpr
      let rawResp ← liftM (runErgodisRulesCert jsonReq)
      let (values, ranks, witnesses) ← match decodeSupport rawResp n with
        | .ok triple => pure triple
        | .error msg => throwError "ergodis tactic: {msg}"
      let rStx ← natListSyntax ranks
      let wStx ← natListSyntax witnesses
      let _ := values
      if goal.isAppOfArity ``IsLeastCost 3 then
        evalTactic (← `(tactic| exact checkSupport_leastCost _ _ $rStx $wStx (by decide)))
      else
        evalTactic (← `(tactic| exact checkSupport_sound _ _ $rStx $wStx (by decide)))
    else
      throwError "ergodis tactic expects a goal of form `SupportedSolution P`, `IsLeastCost P (listState vals)` or `IsLeastClosed P (listState vals)`, got {goal}"

end Ergodis
