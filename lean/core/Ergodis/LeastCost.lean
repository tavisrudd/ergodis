import Ergodis.Contract

/-!
# Least costs over unbounded natural numbers

A `Cost` stops at `infinityVal`, which also stands for "no derivation". A least
closed state alone therefore cannot tell a fact that has no derivation from a
derivable fact whose every derivation costs `infinityVal` or more.

This module states what a reader expects, with no limit on costs. `Derives P i c`
says that coordinate `i` has a derivation of total cost `c`, where `c` is any
natural number. `IsLeastCost P v` says that a finite `v i` is the least cost of a
derivation of `i`, and that an infinite `v i` means `i` has no derivation at all.

One scan of the rules decides whether a least closed state has this meaning:
no rule may have two finite factors and an infinite output.
-/

namespace Ergodis

/-- `Derives P i c`: coordinate `i` has a derivation of cost `c`. A finite input is
a derivation of its own cost. A rule adds the costs of its two factors, exactly
and without a limit. An input equal to `infinityVal` is an absent fact. -/
inductive Derives {n : Nat} (P : Program n) : Fin n → Nat → Prop where
  | input (i : Fin n) (finite : (P.inputs i).val ≠ infinityVal) :
      Derives P i (P.inputs i).val
  | rule (r : ProductRule n) (mem : r ∈ P.rules) {a b : Nat}
      (left : Derives P r.left a) (right : Derives P r.right b) :
      Derives P r.output (a + b)

/-- `v` gives the exact least costs of `P` over the unbounded natural numbers:
an infinite value means that the coordinate has no derivation of any cost, and a
finite value is the cost of some derivation and at most the cost of every other. -/
def IsLeastCost {n : Nat} (P : Program n) (v : State n) : Prop :=
  ∀ i : Fin n,
    ((v i).val = infinityVal → ∀ c, ¬ Derives P i c) ∧
    ((v i).val ≠ infinityVal →
      Derives P i (v i).val ∧ ∀ c, Derives P i c → (v i).val ≤ c)

/-- The scan for a lost cost: no rule has two finite factors and an infinite output.
In a closed state such a rule has a sum of `infinityVal` or more. -/
def noHiddenCost {n : Nat} (P : Program n) (v : State n) : Bool :=
  P.rules.all fun r =>
    (v r.left).val == infinityVal || (v r.right).val == infinityVal ||
      (v r.output).val != infinityVal

private theorem val_le_infinity (a : Cost) : a.val ≤ infinityVal :=
  Nat.le_of_lt_succ a.isLt

/-- A closed state is numerically at most the cost of every derivation. -/
theorem IsClosed.le_derives {n : Nat} {P : Program n} {v : State n} (h : IsClosed P v)
    {i : Fin n} {c : Nat} (d : Derives P i c) : (v i).val ≤ c := by
  induction d with
  | input i _ => exact h.1 i
  | rule r mem _ _ hl hr =>
    have hrule := h.2 r mem
    unfold InfoLe at hrule
    rw [costMul_val] at hrule
    split at hrule <;> omega

/-- After a clean scan, every derivable coordinate of a closed state is finite. -/
theorem IsClosed.finite_of_derives {n : Nat} {P : Program n} {v : State n}
    (h : IsClosed P v) (scan : noHiddenCost P v = true)
    {i : Fin n} {c : Nat} (d : Derives P i c) : (v i).val ≠ infinityVal := by
  induction d with
  | input i finite =>
    have hi : (v i).val ≤ (P.inputs i).val := h.1 i
    have hb := val_le_infinity (P.inputs i)
    omega
  | rule r mem _ _ hl hr =>
    have hrule := List.all_eq_true.mp scan r mem
    simpa [hl, hr] using hrule

private theorem exists_least {p : Nat → Prop} :
    ∀ c, p c → ∃ m, p m ∧ ∀ d, p d → m ≤ d := by
  intro c
  induction c using Nat.strongRecOn with
  | ind c ih =>
    intro hc
    by_cases smaller : ∃ d, d < c ∧ p d
    · obtain ⟨d, hlt, hd⟩ := smaller
      exact ih d hlt hd
    · exact ⟨c, hc, fun d hd => Nat.le_of_not_lt fun hlt => smaller ⟨d, hlt, hd⟩⟩

/-- The least derivation cost, cut off at `infinityVal`. -/
private theorem exists_cappedCost {n : Nat} (P : Program n) (i : Fin n) :
    ∃ x : Cost, (x.val ≠ infinityVal → Derives P i x.val) ∧
      ∀ c, Derives P i c → x.val ≤ c := by
  by_cases derivable : ∃ c, Derives P i c
  · obtain ⟨c, hc⟩ := derivable
    obtain ⟨m, hm, least⟩ := exists_least c hc
    by_cases small : m < infinityVal
    · exact ⟨⟨m, Nat.lt_succ_of_lt small⟩, fun _ => hm, least⟩
    · exact ⟨infinity, fun h => absurd rfl h,
        fun d hd => Nat.le_trans (Nat.le_of_not_lt small) (least d hd)⟩
  · exact ⟨infinity, fun h => absurd rfl h, fun c hc => absurd ⟨c, hc⟩ derivable⟩

/-- A finite value of a least closed state is the cost of a derivation. This needs
no scan: only an infinite value can be misleading. -/
theorem IsLeastClosed.derives {n : Nat} {P : Program n} {v : State n}
    (h : IsLeastClosed P v) (i : Fin n) (finite : (v i).val ≠ infinityVal) :
    Derives P i (v i).val := by
  have spec := fun j => Classical.choose_spec (exists_cappedCost P j)
  let w : State n := fun j => Classical.choose (exists_cappedCost P j)
  have closed : IsClosed P w := by
    constructor
    · intro j
      show (w j).val ≤ (P.inputs j).val
      by_cases absent : (P.inputs j).val = infinityVal
      · rw [absent]; exact val_le_infinity _
      · exact (spec j).2 _ (.input j absent)
    · intro r mem
      show (w r.output).val ≤ (costMul (w r.left) (w r.right)).val
      have bound := val_le_infinity (w r.output)
      rw [costMul_val]
      split
      · exact bound
      · rename_i both
        have sum := (spec r.output).2 _ (.rule r mem
          ((spec r.left).1 fun e => both (.inl e))
          ((spec r.right).1 fun e => both (.inr e)))
        exact Nat.le_min.mpr ⟨sum, bound⟩
  have below : (w i).val ≤ (v i).val := h.2 w closed i
  have derived : Derives P i (w i).val :=
    (spec i).1 (by have := val_le_infinity (v i); show (w i).val ≠ infinityVal; omega)
  have above := h.1.le_derives derived
  rwa [Nat.le_antisymm above below]

/-- A least closed state that passes the scan gives the exact least costs over the
unbounded natural numbers. In particular, infinite means that no derivation exists. -/
theorem IsLeastClosed.leastCost {n : Nat} {P : Program n} {v : State n}
    (h : IsLeastClosed P v) (scan : noHiddenCost P v = true) : IsLeastCost P v :=
  fun i => ⟨fun inf _ d => h.1.finite_of_derives scan d inf,
    fun finite => ⟨h.derives i finite, fun _ d => h.1.le_derives d⟩⟩

/-- The scan refuses only when it must: if a least closed state fails it, some
coordinate is infinite in that state although it has a derivation. -/
theorem IsLeastClosed.hidden_of_scan {n : Nat} {P : Program n} {v : State n}
    (h : IsLeastClosed P v) (scan : noHiddenCost P v = false) :
    ∃ i c, (v i).val = infinityVal ∧ Derives P i c := by
  obtain ⟨r, mem, bad⟩ := List.all_eq_false.mp scan
  simp only [Bool.or_eq_true, beq_iff_eq, bne_iff_ne, not_or, ne_eq, Decidable.not_not] at bad
  exact ⟨r.output, _, bad.2,
    .rule r mem (h.derives _ bad.1.1) (h.derives _ bad.1.2)⟩

end Ergodis
