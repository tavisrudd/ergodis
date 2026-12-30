import Ergodis.Oracle

/-!
# Costs at the limit

The largest cost a certificate can hold is 4294967294; 4294967295 is `infinityVal`.
Each program here has one rule that adds two input costs. The sums are one below
the limit value, exactly at it, and one above it. Only the first has an accepted
certificate. The other two have a derivable fact that the bounded equations report
as infinite, and every certificate for them is refused. The last section asserts
the axioms of the main theorems, so a build fails if one of them gains an axiom.
-/

namespace Ergodis.CostLimit

private def half : Cost := ⟨2147483647, by decide⟩

/-- Coordinate 2 costs `2147483647 + b`. -/
def sumProgram (b : Cost) : Program 3 :=
  ⟨fun i => if i.val = 0 then half else if i.val = 1 then b else infinity,
    [{ output := 2, left := 0, right := 1 }]⟩

/-- The sum is 4294967294, the largest cost allowed. -/
def belowLimit : Program 3 := sumProgram ⟨2147483647, by decide⟩

/-- The sum is 4294967295, which would read as infinite. -/
def atLimit : Program 3 := sumProgram ⟨2147483648, by decide⟩

/-- The sum is 4294967296. -/
def aboveLimit : Program 3 := sumProgram ⟨2147483649, by decide⟩

theorem belowLimit_leastCost :
    IsLeastCost belowLimit (listState [half, half, ⟨4294967294, by decide⟩]) := by
  ergodis

/-- error: ergodis rules-cert failed (exit 1): Error: failed to evaluate weighted-rule certificate: the cost of s(2) is above 4294967294, the largest cost allowed -/
#guard_msgs in
example : SupportedSolution atLimit := by ergodis

/-- error: ergodis rules-cert failed (exit 1): Error: failed to evaluate weighted-rule certificate: the cost of s(2) is above 4294967294, the largest cost allowed -/
#guard_msgs in
example : SupportedSolution aboveLimit := by ergodis

/-! ## The refused certificate

The bounded equations of `atLimit` and `aboveLimit` have a least closed state in
which coordinate 2 is infinite, and the certificate below passes every condition
except the scan. The coordinate nevertheless has a derivation. -/

/-- The state that hides the cost of coordinate 2. -/
def hiddenValues (b : Cost) : List Cost := [half, b, infinity]

example : checkSupport atLimit (hiddenValues ⟨2147483648, by decide⟩) [0, 0, 0] [0, 0, 0]
    = false := by decide
example : checkSupport aboveLimit (hiddenValues ⟨2147483649, by decide⟩) [0, 0, 0] [0, 0, 0]
    = false := by decide
example : noHiddenCost atLimit (listState (hiddenValues ⟨2147483648, by decide⟩))
    = false := by decide

/-- Coordinate 2 of `sumProgram b` is derivable at the exact sum. -/
theorem sum_derives (b : Cost) (finite : b.val ≠ infinityVal) :
    Derives (sumProgram b) 2 (2147483647 + b.val) :=
  .rule (P := sumProgram b) ⟨2, 0, 1⟩ (List.mem_singleton.mpr rfl)
    (.input (P := sumProgram b) 0 (by show half.val ≠ infinityVal; decide))
    (.input (P := sumProgram b) 1 finite)

/-- No least cost is stated for coordinate 2 when it is infinite: the misleading
reading "coordinate 2 has no derivation" is false. -/
theorem hidden_not_leastCost :
    ¬ IsLeastCost atLimit (listState (hiddenValues ⟨2147483648, by decide⟩)) :=
  fun h => (h 2).1 rfl _ (sum_derives ⟨2147483648, by decide⟩ (by decide))

/-! ## What is not refused -/

/-- Coordinate 2 has one derivation above the limit and one of cost 7, so its least
cost is 7. An absent input (coordinate 3) and a rule that uses it cause no refusal,
and coordinate 4 is truly underivable. -/
def affordable : Program 5 :=
  ⟨fun i => if i.val ≤ 1 then ⟨2147483648, by decide⟩
      else if i.val = 2 then ⟨7, by decide⟩ else infinity,
    [{ output := 2, left := 0, right := 1 }, { output := 4, left := 0, right := 3 }]⟩

theorem affordable_leastCost :
    IsLeastCost affordable
      (listState [⟨2147483648, by decide⟩, ⟨2147483648, by decide⟩, ⟨7, by decide⟩,
        infinity, infinity]) := by
  ergodis

theorem affordable_underivable : ∀ c, ¬ Derives affordable 4 c :=
  (affordable_leastCost 4).1 rfl

/-! ## Behind a hidden fact

Coordinate 3 can be derived only through coordinate 2, whose cost is hidden. -/

def behindHidden : Program 4 :=
  ⟨fun i => if i.val ≤ 1 then ⟨2147483648, by decide⟩ else infinity,
    [{ output := 3, left := 2, right := 0 }, { output := 2, left := 0, right := 1 }]⟩

example : checkSupport behindHidden
    [⟨2147483648, by decide⟩, ⟨2147483648, by decide⟩, infinity, infinity]
    [0, 0, 0, 0] [0, 0, 0, 0] = false := by decide

/-! ## Axioms -/

/-- info: 'Ergodis.checkSupport_sound' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms checkSupport_sound
/-- info: 'Ergodis.checkSupport_leastCost' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms checkSupport_leastCost
/-- info: 'Ergodis.checkSupport_refuses' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms checkSupport_refuses
/-- info: 'Ergodis.IsLeastClosed.hidden_of_scan' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms IsLeastClosed.hidden_of_scan
/-- info: 'Ergodis.CostLimit.belowLimit_leastCost' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms belowLimit_leastCost

end Ergodis.CostLimit
