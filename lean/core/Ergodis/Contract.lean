/-!
# Zero-Mathlib finite weighted-rule contract

Pure Lean 4 (`Init`-only) formulation of finite min-plus polynomial programs,
information order, fixed points, and least fixed points. No Mathlib imports.
-/

namespace Ergodis

/-- Bounded unsigned 32-bit min-plus cost (`4294967295` represents infinity). -/
abbrev infinityVal : Nat := 4294967295

abbrev Cost := Fin (infinityVal + 1)

def infinity : Cost := ⟨infinityVal, Nat.lt_succ_self _⟩

def zeroCost : Cost := ⟨0, by decide⟩

def costAdd (a b : Cost) : Cost :=
  if a.val ≤ b.val then a else b

def costMul (a b : Cost) : Cost :=
  if a.val = infinityVal ∨ b.val = infinityVal then
    infinity
  else if h : a.val + b.val < infinityVal then
    ⟨a.val + b.val, Nat.lt_succ_of_lt h⟩
  else
    infinity

/-- Information order on min-plus costs: `a ≤ᵢ b` iff `b.val ≤ a.val` (smaller cost is more informative). -/
def InfoLe (a b : Cost) : Prop := b.val ≤ a.val

theorem info_refl (a : Cost) : InfoLe a a := Nat.le_refl _

theorem info_trans {a b c : Cost} (hab : InfoLe a b) (hbc : InfoLe b c) : InfoLe a c :=
  Nat.le_trans hbc hab

theorem info_antisymm {a b : Cost} (hab : InfoLe a b) (hba : InfoLe b a) : a = b :=
  Fin.ext (Nat.le_antisymm hba hab)

theorem inf_le (a : Cost) : InfoLe infinity a := Nat.le_of_lt_succ a.isLt

theorem costAdd_val (a b : Cost) : (costAdd a b).val = min a.val b.val := by
  unfold costAdd
  split <;> omega

theorem costAdd_le_left (a b : Cost) : InfoLe a (costAdd a b) := by
  unfold InfoLe; rw [costAdd_val]; exact Nat.min_le_left _ _

theorem costAdd_le_right (a b : Cost) : InfoLe b (costAdd a b) := by
  unfold InfoLe; rw [costAdd_val]; exact Nat.min_le_right _ _

theorem costAdd_least {a b c : Cost} (ha : InfoLe a c) (hb : InfoLe b c) :
    InfoLe (costAdd a b) c := by
  unfold InfoLe at *
  rw [costAdd_val]
  exact Nat.le_min.mpr ⟨ha, hb⟩

theorem costMul_val (a b : Cost) :
    (costMul a b).val =
      if a.val = infinityVal ∨ b.val = infinityVal then infinityVal
      else min (a.val + b.val) infinityVal := by
  unfold costMul
  split
  · rfl
  · split <;> simp [infinity] <;> omega

theorem costMul_mono {a b c d : Cost} (hab : InfoLe a b) (hcd : InfoLe c d) :
    InfoLe (costMul a c) (costMul b d) := by
  unfold InfoLe at *
  rw [costMul_val, costMul_val]
  have ha : a.val ≤ infinityVal := Nat.le_of_lt_succ a.isLt
  have hb : b.val ≤ infinityVal := Nat.le_of_lt_succ b.isLt
  have hc : c.val ≤ infinityVal := Nat.le_of_lt_succ c.isLt
  have hd : d.val ≤ infinityVal := Nat.le_of_lt_succ d.isLt
  split <;> split <;> omega

/-- One binary product rule: `output` receives `left ⊗ right`. -/
structure ProductRule (n : Nat) where
  output : Fin n
  left : Fin n
  right : Fin n
  deriving DecidableEq, Repr

/-- A finite min-plus program over `n` scalar coordinates. -/
structure Program (n : Nat) where
  inputs : Fin n → Cost
  rules : List (ProductRule n)

abbrev State (n : Nat) := Fin n → Cost

def StateLe {n : Nat} (u v : State n) : Prop :=
  ∀ i : Fin n, InfoLe (u i) (v i)

/-- A state is a pre-fixed point (closed under inputs and all rules). -/
def IsClosed {n : Nat} (P : Program n) (v : State n) : Prop :=
  (∀ i : Fin n, InfoLe (P.inputs i) (v i)) ∧
  (∀ r ∈ P.rules, InfoLe (costMul (v r.left) (v r.right)) (v r.output))

/-- A state is the least closed state in the information order. This concerns the
bounded costs: an infinite value may be a derivable fact whose cost does not fit.
`IsLeastCost` is the statement without that exception. -/
def IsLeastClosed {n : Nat} (P : Program n) (v : State n) : Prop :=
  IsClosed P v ∧ ∀ w : State n, IsClosed P w → StateLe v w

/-- Read a list of costs as a total state, defaulting out-of-range indices to `infinity`. -/
def listState {n : Nat} (values : List Cost) (i : Fin n) : Cost :=
  values.getD i.val infinity

end Ergodis
