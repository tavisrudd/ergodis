import WeightedRules.SupportExample

/-!
# Costs at the limit

The largest cost a certificate can hold is 4294967294. Each program here doubles
one input cost or adds two, so that the exact sum is one below 4294967295, equal
to it, or one above. The bounded checkers accept all three, since their theorem is
about the bounded equations; `noHiddenCost` separates the first from the others,
and the external entry points refuse the others. The last section asserts the
axioms of the terminals.
-/

namespace WeightedRules

/-- Coordinate 2 costs `2147483647 + b`. -/
private def sumProgram (b : Cost) : Program Cost 3 :=
  ⟨fun i => if i = 0 then ⟨2147483647, by decide⟩ else if i = 1 then b else infinity,
    [⟨2, 0, 1⟩]⟩

private def sumValues (b c : Cost) : List Cost := [⟨2147483647, by decide⟩, b, c]

/-- One below the limit the result is exact. -/
theorem below_limit_leastCost :
    IsLeastCost (sumProgram ⟨2147483647, by decide⟩)
      (listState (sumValues ⟨2147483647, by decide⟩ ⟨4294967294, by decide⟩)) :=
  (checkSupportCertificate_sound _ _ [0, 0, 1] [0, 0, 1] (by decide +kernel)).leastCost
    (by decide +kernel)

/-- At the limit and one above it the bounded check passes and the scan fails. -/
theorem at_and_above_limit_refused :
    (checkSupportCertificate (sumProgram ⟨2147483648, by decide⟩)
        (sumValues ⟨2147483648, by decide⟩ infinity) [] [] = true ∧
      noHiddenCost (sumProgram ⟨2147483648, by decide⟩)
        (listState (sumValues ⟨2147483648, by decide⟩ infinity)) = false) ∧
    (checkSupportCertificate (sumProgram ⟨2147483649, by decide⟩)
        (sumValues ⟨2147483649, by decide⟩ infinity) [] [] = true ∧
      noHiddenCost (sumProgram ⟨2147483649, by decide⟩)
        (listState (sumValues ⟨2147483649, by decide⟩ infinity)) = false) := by
  decide +kernel

/-- The external distances are exact least costs over the natural numbers. -/
theorem supportedDistance_leastCost :
    IsLeastCost distanceProgram (listState supportedDistance.values) :=
  supportedDistance.least.leastCost (by decide +kernel)

/-! ## Refusal at the external entry points -/

private def doubled (a : Cost) : Program Cost 2 :=
  ⟨fun i => if i = 0 then a else infinity, [⟨1, 0, 0⟩]⟩

private def hidden : Program Cost 2 := doubled ⟨2147483648, by decide⟩

/-- error: Ergodis certificate hides a derivable fact: its cost is above 4294967294, the largest cost allowed -/
#guard_msgs in
example : CheckedSolution hidden :=
  ergodis_solution hidden from "hidden" via "WeightedRules/fixtures/rejection-oracle"

/-- error: Ergodis certificate hides a derivable fact: its cost is above 4294967294, the largest cost allowed -/
#guard_msgs in
example : SupportedSolution hidden :=
  ergodis_support_solution hidden from "hidden" via "WeightedRules/fixtures/rejection-oracle"

private def absent : CheckedSolution (doubled infinity) := iteratedCheckedSolution _

/-- error: Ergodis certificate hides a derivable fact: its cost is above 4294967294, the largest cost allowed -/
#guard_msgs in
example : CheckedImprovement absent hidden :=
  ergodis_improvement absent to hidden from "hidden" replay 1
    via "WeightedRules/fixtures/rejection-oracle"

/-- The hidden fact is derivable, and the bounded least solution calls it infinite. -/
theorem hidden_exists : ∃ i c, listState (n := 2) [⟨2147483648, by decide⟩, infinity] i = infinity ∧
    Derives hidden i c :=
  (checkSupportCertificate_sound hidden _ [] [] (by decide +kernel)).hidden_of_scan
    (by decide +kernel)

/-! ## Axioms -/

/-- info: 'WeightedRules.IsLeastFixed.leastCost' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms WeightedRules.IsLeastFixed.leastCost
/-- info: 'WeightedRules.IsLeastFixed.hidden_of_scan' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms WeightedRules.IsLeastFixed.hidden_of_scan
/-- info: 'WeightedRules.supportedDistance_leastCost' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms WeightedRules.supportedDistance_leastCost
/-- info: 'WeightedRules.below_limit_leastCost' depends on axioms: [propext, Classical.choice, Quot.sound] -/
#guard_msgs in
#print axioms WeightedRules.below_limit_leastCost

end WeightedRules
