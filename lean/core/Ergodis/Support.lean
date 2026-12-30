import Ergodis.LeastCost

/-!
# One-pass kernel-checked support certificates (zero Mathlib)

Checks a proposed valuation `values`, derivation ranks `ranks`, and rule
witness indices `witnesses` in a single pass over coordinates and rules — no
`k`-round matrix replay, no `maxRecDepth` blowup. A last scan of the rules refuses
a valuation in which a derivable fact is infinite only because its cost does not
fit, so an accepted certificate gives exact least costs over the unbounded
natural numbers.
-/

namespace Ergodis

private def getCost (values : List Cost) (i : Nat) : Cost :=
  values.getD i infinity

private def getNat (xs : List Nat) (i : Nat) : Nat :=
  xs.getD i 0

private def checkRuleClosed {n : Nat} (values : List Cost) (r : ProductRule n) : Bool :=
  (getCost values r.output.val).val ≤ (costMul (getCost values r.left.val) (getCost values r.right.val)).val

private def checkCoordSupport {n : Nat} (P : Program n)
    (values : List Cost) (ranks witnesses : List Nat) (i : Fin n) : Bool :=
  let v := getCost values i.val
  let inp := P.inputs i
  decide (v.val ≤ inp.val) &&
  (if v.val == infinityVal then
    true
  else
    let rank := getNat ranks i.val
    if rank == 0 then
      v.val == inp.val
    else
      match getNat witnesses i.val with
      | 0 => false
      | w + 1 =>
        match P.rules[w]? with
        | none => false
        | some r =>
          r.output.val == i.val &&
          decide (getNat ranks r.left.val < rank) &&
          decide (getNat ranks r.right.val < rank) &&
          v.val == (costAdd inp (costMul (getCost values r.left.val) (getCost values r.right.val))).val)

/-- One-pass Boolean checker for a support certificate. The last condition refuses
a program in which a derivable fact has a least cost of `infinityVal` or more. -/
def checkSupport {n : Nat} (P : Program n)
    (values : List Cost) (ranks witnesses : List Nat) : Bool :=
  values.length == n &&
  ranks.length == n &&
  witnesses.length == n &&
  P.rules.all (checkRuleClosed values) &&
  (List.finRange n).all (checkCoordSupport P values ranks witnesses) &&
  noHiddenCost P (listState values)

private theorem checkSupport_closed {n : Nat} (P : Program n)
    (values : List Cost) (ranks witnesses : List Nat)
    (h : checkSupport P values ranks witnesses = true) :
    IsClosed P (listState values) := by
  unfold checkSupport at h
  simp only [Bool.and_eq_true, beq_iff_eq, List.all_eq_true] at h
  obtain ⟨⟨⟨⟨⟨_, _⟩, _⟩, hrules⟩, hcoords⟩, _⟩ := h
  constructor
  · intro i
    have hi := hcoords i (List.mem_finRange i)
    unfold checkCoordSupport at hi
    simp only [Bool.and_eq_true, decide_eq_true_eq] at hi
    exact hi.1
  · intro r hr
    have hrule := hrules r hr
    unfold checkRuleClosed at hrule
    unfold InfoLe
    exact of_decide_eq_true hrule

private theorem checkSupport_least_aux {n : Nat} (P : Program n)
    (values : List Cost) (ranks witnesses : List Nat)
    (h : checkSupport P values ranks witnesses = true)
    (w : State n) (hw : IsClosed P w) :
    ∀ k : Nat, ∀ i : Fin n, getNat ranks i.val ≤ k → InfoLe (listState values i) (w i) := by
  unfold checkSupport at h
  simp only [Bool.and_eq_true, beq_iff_eq, List.all_eq_true] at h
  obtain ⟨⟨⟨⟨⟨_, _⟩, _⟩, _⟩, hcoords⟩, _⟩ := h
  intro k
  induction k with
  | zero =>
    intro i hrank
    have hi := hcoords i (List.mem_finRange i)
    unfold checkCoordSupport at hi
    simp only [Bool.and_eq_true] at hi
    have hsupp := hi.2
    have hrank0 : getNat ranks i.val = 0 := Nat.eq_zero_of_le_zero hrank
    by_cases hinf : (getCost values i.val).val = infinityVal
    · have hval : listState values i = infinity := Fin.ext hinf
      rw [hval]
      exact inf_le (w i)
    · have hinf_f : ((getCost values i.val).val == infinityVal) = false := beq_false_of_ne hinf
      simp only [hinf_f, Bool.false_eq_true, ↓reduceIte, hrank0, beq_self_eq_true,
        beq_iff_eq] at hsupp
      have hval : listState values i = P.inputs i := Fin.ext hsupp
      rw [hval]
      exact hw.1 i
  | succ k ih =>
    intro i hrank
    by_cases hle_k : getNat ranks i.val ≤ k
    · exact ih i hle_k
    · have hi := hcoords i (List.mem_finRange i)
      unfold checkCoordSupport at hi
      simp only [Bool.and_eq_true] at hi
      have hsupp := hi.2
      have hrank_pos : getNat ranks i.val ≠ 0 := by omega
      by_cases hinf : (getCost values i.val).val = infinityVal
      · have hval : listState values i = infinity := Fin.ext hinf
        rw [hval]
        exact inf_le (w i)
      · have hinf_f : ((getCost values i.val).val == infinityVal) = false := beq_false_of_ne hinf
        have hrank_f : (getNat ranks i.val == 0) = false := beq_false_of_ne hrank_pos
        simp only [hinf_f, hrank_f, Bool.false_eq_true, ↓reduceIte] at hsupp
        cases hwit : getNat witnesses i.val with
        | zero => simp [hwit] at hsupp
        | succ widx =>
          simp only [hwit] at hsupp
          cases hget : P.rules[widx]? with
          | none => simp [hget] at hsupp
          | some r =>
            simp only [hget, Bool.and_eq_true, beq_iff_eq, decide_eq_true_eq] at hsupp
            obtain ⟨⟨⟨hout, hrl⟩, hrr⟩, hval_eq⟩ := hsupp
            have hr_mem : r ∈ P.rules := List.mem_of_getElem? hget
            have hleft : InfoLe (listState values r.left) (w r.left) := ih r.left (by omega)
            have hright : InfoLe (listState values r.right) (w r.right) := ih r.right (by omega)
            have hmul : InfoLe (costMul (listState values r.left) (listState values r.right))
                (costMul (w r.left) (w r.right)) := costMul_mono hleft hright
            have hr_out : r.output = i := Fin.ext hout
            have hr_closed : InfoLe (costMul (w r.left) (w r.right)) (w i) := by
              rw [← hr_out]; exact hw.2 r hr_mem
            have hprod : InfoLe (costMul (listState values r.left) (listState values r.right)) (w i) :=
              info_trans hmul hr_closed
            have hval : listState values i =
                costAdd (P.inputs i) (costMul (listState values r.left) (listState values r.right)) :=
              Fin.ext hval_eq
            rw [hval]
            exact costAdd_least (hw.1 i) hprod

/-- Soundness over the bounded costs: if `checkSupport` returns `true`,
`listState values` is the least closed state. The bounded statement does not say
what an infinite value means; `checkSupport_leastCost` does. -/
theorem checkSupport_sound {n : Nat} (P : Program n)
    (values : List Cost) (ranks witnesses : List Nat)
    (h : checkSupport P values ranks witnesses = true) :
    IsLeastClosed P (listState values) := by
  refine ⟨checkSupport_closed P values ranks witnesses h, ?_⟩
  intro w hw i
  exact checkSupport_least_aux P values ranks witnesses h w hw (getNat ranks i.val) i (Nat.le_refl _)

/-- Main soundness theorem. If `checkSupport` returns `true`, then for every coordinate:
a finite value is exactly the least cost of a derivation, with costs added as
ordinary natural numbers and no upper limit; and an infinite value means that the
coordinate has no derivation at all, at any cost. -/
theorem checkSupport_leastCost {n : Nat} (P : Program n)
    (values : List Cost) (ranks witnesses : List Nat)
    (h : checkSupport P values ranks witnesses = true) :
    IsLeastCost P (listState values) := by
  refine (checkSupport_sound P values ranks witnesses h).leastCost ?_
  unfold checkSupport at h
  simp only [Bool.and_eq_true] at h
  exact h.2

/-- No certificate is accepted for a program that has a derivable coordinate whose
every derivation costs `infinityVal` or more. -/
theorem checkSupport_refuses {n : Nat} (P : Program n) {i : Fin n} {c : Nat}
    (derivable : Derives P i c) (large : ∀ d, Derives P i d → infinityVal ≤ d)
    (values : List Cost) (ranks witnesses : List Nat) :
    checkSupport P values ranks witnesses = false := by
  refine Bool.eq_false_iff.mpr fun h => ?_
  have exact := checkSupport_leastCost P values ranks witnesses h i
  by_cases inf : (listState values i).val = infinityVal
  · exact exact.1 inf c derivable
  · have := large _ (exact.2 inf).1
    have := (listState values i).isLt
    omega

/-- A kernel-checked solution for `P` backed by a one-pass support certificate. -/
structure SupportedSolution {n : Nat} (P : Program n) where
  values : List Cost
  ranks : List Nat
  witnesses : List Nat
  checked : checkSupport P values ranks witnesses = true

/-- The values of a checked solution are the least closed state of the bounded costs.
This statement alone does not say what an infinite value means;
`SupportedSolution.leastCost` does. -/
theorem SupportedSolution.least {n : Nat} {P : Program n} (s : SupportedSolution P) :
    IsLeastClosed P (listState s.values) :=
  checkSupport_sound P s.values s.ranks s.witnesses s.checked

/-- The values of a checked solution are exact least costs, and infinite means that
no derivation exists. -/
theorem SupportedSolution.leastCost {n : Nat} {P : Program n} (s : SupportedSolution P) :
    IsLeastCost P (listState s.values) :=
  checkSupport_leastCost P s.values s.ranks s.witnesses s.checked

end Ergodis
