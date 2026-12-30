import WeightedRules.Support

/-!
# Least costs over unbounded natural numbers

The bounded carrier uses its last value both for "no derivation" and for every
cost that does not fit. Least fixedness over that carrier therefore does not say
what an infinite value means. `Derives P i c` states derivability with exact costs
in the natural numbers, and `IsLeastCost P x` states what a reader expects of a
result: a finite value is the least cost of a derivation, and an infinite value
means that no derivation exists.

`IsLeastFixed.leastCost` proves this for every least fixed valuation that passes
one scan of the rules, `noHiddenCost`. It applies to the `.least` theorem of a
replay-checked, incremental or support-checked solution alike.
`IsLeastFixed.hidden_of_scan` proves that the scan refuses a least fixed valuation
only when some derivable coordinate really is infinite in it.
-/

namespace WeightedRules

variable {n : Nat}

/-- `Derives P i c`: coordinate `i` has a derivation of cost `c`. A finite input is
a derivation of its own cost. A rule adds the costs of its two factors, exactly
and without a limit. An infinite input is an absent fact. -/
inductive Derives (P : Program Cost n) : Fin n → Nat → Prop where
  | input (i : Fin n) (finite : P.inputs i ≠ infinity) : Derives P i (P.inputs i).val
  | rule (r : ProductRule n) (mem : r ∈ P.rules) {a b : Nat}
      (left : Derives P r.left a) (right : Derives P r.right b) :
      Derives P r.output (a + b)

/-- `x` gives the exact least costs of `P` over the unbounded natural numbers:
an infinite value means that the coordinate has no derivation of any cost, and a
finite value is the cost of some derivation and at most the cost of every other. -/
def IsLeastCost (P : Program Cost n) (x : State Cost n) : Prop :=
  ∀ i, (x i = infinity → ∀ c, ¬ Derives P i c) ∧
    (x i ≠ infinity → Derives P i (x i).val ∧ ∀ c, Derives P i c → (x i).val ≤ c)

/-- The scan for a lost cost: no rule has two finite factors and an infinite output. -/
def noHiddenCost (P : Program Cost n) (x : State Cost n) : Bool :=
  P.rules.all fun r => x r.left == infinity || x r.right == infinity || x r.output != infinity

private theorem infoLe_iff (a b : Cost) : InfoLe boundedMinPlus a b ↔ b.val ≤ a.val := by
  constructor
  · intro h
    have := congrArg Fin.val h
    change min a.val b.val = b.val at this
    omega
  · intro h
    apply Fin.ext
    change min a.val b.val = b.val
    omega

private theorem ne_infinity_iff (a : Cost) : a ≠ infinity ↔ a.val < 4294967295 := by
  have bound := a.isLt
  rw [ne_eq, Fin.ext_iff]
  change ¬ a.val = 4294967295 ↔ _
  omega

private theorem fixed_input {P : Program Cost n} {x : State Cost n}
    (h : step boundedMinPlus P x = x) (i : Fin n) : (x i).val ≤ (P.inputs i).val := by
  have le := le_add_left boundedMinPlus (P.inputs i) (contributions boundedMinPlus P.rules x i)
  exact (infoLe_iff _ _).mp (congrFun h i ▸ le)

private theorem fixed_rule {P : Program Cost n} {x : State Cost n}
    (h : step boundedMinPlus P x = x) {r : ProductRule n} (mem : r ∈ P.rules) :
    (x r.output).val ≤ (x r.left).val + (x r.right).val := by
  have le : InfoLe boundedMinPlus _ (step boundedMinPlus P x r.output) :=
    info_trans boundedMinPlus (contribution_le boundedMinPlus P.rules x mem)
      (le_add_right boundedMinPlus (P.inputs r.output) _)
  rw [h] at le
  have bound := (infoLe_iff _ _).mp le
  change _ ≤ min 4294967295 ((x r.left).val + (x r.right).val) at bound
  omega

/-- A fixed valuation is numerically at most the cost of every derivation. -/
theorem fixed_le_derives {P : Program Cost n} {x : State Cost n}
    (h : step boundedMinPlus P x = x) {i : Fin n} {c : Nat} (d : Derives P i c) :
    (x i).val ≤ c := by
  induction d with
  | input i _ => exact fixed_input h i
  | rule r mem _ _ hl hr => have := fixed_rule h mem; omega

/-- After a clean scan, every derivable coordinate of a fixed valuation is finite. -/
theorem finite_of_derives {P : Program Cost n} {x : State Cost n}
    (h : step boundedMinPlus P x = x) (scan : noHiddenCost P x = true)
    {i : Fin n} {c : Nat} (d : Derives P i c) : x i ≠ infinity := by
  induction d with
  | input i finite =>
    have := fixed_input h i
    rw [ne_infinity_iff] at finite ⊢
    omega
  | rule r mem _ _ hl hr =>
    have hrule := List.all_eq_true.mp scan r mem
    simpa [hl, hr] using hrule

private theorem contribution_source (rules : List (ProductRule n)) (x : State Cost n)
    (i : Fin n) (finite : contributions boundedMinPlus rules x i ≠ infinity) :
    ∃ r ∈ rules, r.output = i ∧
      contributions boundedMinPlus rules x i = costMul (x r.left) (x r.right) := by
  induction rules with
  | nil => exact absurd rfl finite
  | cons r rs ih =>
    simp only [contributions] at finite ⊢
    change costAdd _ _ ≠ infinity at finite
    change ∃ s ∈ r :: rs, s.output = i ∧ costAdd _ _ = _
    generalize ht : (if r.output = i then boundedMinPlus.mul (x r.left) (x r.right)
      else boundedMinPlus.zero) = first at finite ⊢
    by_cases le : first.val ≤ (contributions boundedMinPlus rs x i).val
    · have eq : costAdd first (contributions boundedMinPlus rs x i) = first :=
        Fin.ext (min_eq_left le)
      rw [eq] at finite ⊢
      by_cases hr : r.output = i
      · rw [if_pos hr] at ht
        exact ⟨r, by simp, hr, ht.symm⟩
      · rw [if_neg hr] at ht
        exact absurd ht.symm finite
    · have eq : costAdd first (contributions boundedMinPlus rs x i) =
          contributions boundedMinPlus rs x i := Fin.ext (min_eq_right (by omega))
      rw [eq] at finite ⊢
      obtain ⟨s, mem, out, value⟩ := ih finite
      exact ⟨s, by simp [mem], out, value⟩

/-- Every finite value of an iterate is the cost of a derivation. -/
theorem iterate_derives (P : Program Cost n) (k : Nat) (i : Fin n)
    (finite : iterate boundedMinPlus P k i ≠ infinity) :
    Derives P i (iterate boundedMinPlus P k i).val := by
  induction k generalizing i with
  | zero => exact absurd rfl finite
  | succ k ih =>
    change costAdd (P.inputs i) (contributions boundedMinPlus P.rules _ i) ≠ infinity at finite
    change Derives P i (costAdd (P.inputs i) (contributions boundedMinPlus P.rules _ i)).val
    by_cases le : (P.inputs i).val ≤
        (contributions boundedMinPlus P.rules (iterate boundedMinPlus P k) i).val
    · have eq : costAdd (P.inputs i) (contributions boundedMinPlus P.rules
          (iterate boundedMinPlus P k) i) = P.inputs i := Fin.ext (min_eq_left le)
      rw [eq] at finite ⊢
      exact .input i finite
    · have eq : costAdd (P.inputs i) (contributions boundedMinPlus P.rules
          (iterate boundedMinPlus P k) i) = contributions boundedMinPlus P.rules
          (iterate boundedMinPlus P k) i := Fin.ext (min_eq_right (by omega))
      rw [eq] at finite ⊢
      obtain ⟨r, mem, out, value⟩ := contribution_source P.rules _ i finite
      rw [value, ne_infinity_iff] at finite
      change min 4294967295 (_ + _) < _ at finite
      have sum : (costMul (iterate boundedMinPlus P k r.left)
          (iterate boundedMinPlus P k r.right)).val =
          (iterate boundedMinPlus P k r.left).val + (iterate boundedMinPlus P k r.right).val :=
        min_eq_right (by omega)
      rw [value, sum, ← out]
      exact .rule r mem (ih _ ((ne_infinity_iff _).mpr (by omega)))
        (ih _ ((ne_infinity_iff _).mpr (by omega)))

/-- A finite value of a least fixed valuation is the cost of a derivation. This
needs no scan: only an infinite value can be misleading. -/
theorem IsLeastFixed.derives {P : Program Cost n} {x : State Cost n}
    (h : IsLeastFixed P x) (i : Fin n) (finite : x i ≠ infinity) : Derives P i (x i).val := by
  have eq : x = iterate boundedMinPlus P n := funext fun j =>
    info_antisymm boundedMinPlus (h.2 _ (boundedMinPlus_iterate_fixed P) j)
      (iterate_le_fixed boundedMinPlus P x h.1 n j)
  rw [eq] at finite ⊢
  exact iterate_derives P n i finite

/-- A least fixed valuation that passes the scan gives the exact least costs over
the unbounded natural numbers: a finite value is the least cost of a derivation,
and an infinite value means that no derivation exists, at any cost. -/
theorem IsLeastFixed.leastCost {P : Program Cost n} {x : State Cost n}
    (h : IsLeastFixed P x) (scan : noHiddenCost P x = true) : IsLeastCost P x :=
  fun i => ⟨fun inf _ d => finite_of_derives h.1 scan d inf,
    fun finite => ⟨h.derives i finite, fun _ d => fixed_le_derives h.1 d⟩⟩

/-- The scan refuses only when it must: if a least fixed valuation fails it, some
coordinate is infinite in that valuation although it has a derivation. -/
theorem IsLeastFixed.hidden_of_scan {P : Program Cost n} {x : State Cost n}
    (h : IsLeastFixed P x) (scan : noHiddenCost P x = false) :
    ∃ i c, x i = infinity ∧ Derives P i c := by
  obtain ⟨r, mem, bad⟩ := List.all_eq_false.mp scan
  simp only [Bool.or_eq_true, beq_iff_eq, bne_iff_ne, not_or, ne_eq, Decidable.not_not] at bad
  exact ⟨r.output, _, bad.2, .rule r mem (h.derives _ bad.1.1) (h.derives _ bad.1.2)⟩

end WeightedRules
