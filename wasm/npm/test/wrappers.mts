// Functions around the package that a user may have written. They only have to
// compile, with every supported compiler: a check that a generic function cannot
// pass is left to the call.
import { assign, leastCosts, reachable, select } from "ergodis";
import type {
  AssignOptions, CapacitiesFor, CostRow, GroupsFor, Integer, IntegerList, JobsFor, Label, LeastCosts, Reachable,
  RuleOptions, SelectOption, SelectOptions, WeightsFor,
} from "ergodis";
import { ErgodisWorker } from "ergodis/worker";

type Lists = readonly (readonly SelectOption[])[];

// One budget or several, of a type that the caller chooses.
export const forNumber = <N extends number>(budget: N, groups: SelectOption[][]) => select(budget, groups);
export const forBudget = <B extends Integer | IntegerList>(budget: B, groups: SelectOption[][]) => select(budget, groups);
export const forList = <B extends readonly number[]>(budgets: B, groups: Lists) => select(budgets, groups);
export const forEither = (budget: number | number[], groups: Lists) => select(budget, groups);
export const forGroups = <G extends GroupsFor<G>>(groups: G) => select(5, groups);
export const forAll = <B extends Integer | IntegerList, G extends GroupsFor<G>, Big extends boolean = false>(
  budget: B, groups: G, options?: SelectOptions<Big>,
) => select(budget, groups, options);
export const forValue = <V extends Integer | IntegerList>(value: V) => select(5, [[{ cost: 1, value }]]);
export const forPair = <V extends readonly [number, number]>(value: V) => select(5, { a: { b: { cost: 1, value } } });
export const forWorker = <B extends Integer | IntegerList>(solver: ErgodisWorker, budget: B, groups: Lists) =>
  solver.select(budget, groups);

// The options of `assign`, whole or in part.
export const withWeights = <const C extends CapacitiesFor<C>, const J extends JobsFor<C, J>>(
  capacities: C, jobs: J, weights: WeightsFor<C>,
) => assign(capacities, jobs, { positiveGrading: weights });
export const withLimit = <const C extends CapacitiesFor<C>, const J extends JobsFor<C, J>>(
  capacities: C, jobs: J, options: AssignOptions<C> = {},
) => assign(capacities, jobs, { ...options, maxWork: 5 });
export const withOptions = <const C extends CapacitiesFor<C>, const J extends JobsFor<C, J>>(
  capacities: C, jobs: J, options?: AssignOptions<C>,
) => assign(capacities, jobs, options);
export const inWorker = <const C extends CapacitiesFor<C>, const J extends JobsFor<C, J>>(
  solver: ErgodisWorker, capacities: C, jobs: J, options?: AssignOptions<C>,
) => solver.assign(capacities, jobs, { ...options, maxWork: 5 });

// Facts by label, by relation, or as one type.
export const byLabel = <L extends Label>(facts: Record<string, L[][]>): Reachable<L> => reachable("p(x) :- e(x).", facts);
export const byReadonly = <L extends Label>(facts: { readonly [name: string]: readonly (readonly L[])[] }): Reachable<L> =>
  reachable("p(x) :- e(x).", facts);
export const byRelation = <L extends Label>(name: string, rows: L[][]): Reachable<L> =>
  reachable("p(x) :- e(x).", { [name]: rows });
export const byField = <L extends Label>(e: L[][], options?: RuleOptions): Reachable<L> =>
  reachable("p(x) :- e(x).", { e }, options);
export const byPairs = <L extends Label>(e: [L, L][]): Reachable<L> => reachable("p(x) :- e(x, y).", { e });
export const byRows = <L extends Label>(e: L[]): Reachable<L> => reachable("p(x) :- e(x).", { e: e.map((label) => [label]) });
export const byFacts = <F extends Record<string, string[][]>>(facts: F) => reachable("p(x) :- e(x).", facts);
export const byCosts = <L extends Label>(facts: Record<string, CostRow<L>[]>): LeastCosts<L> =>
  leastCosts("p(x) :- e(x).", facts);
export const byCostRows = <L extends Label>(e: L[]): LeastCosts<L> =>
  leastCosts("p(x) :- e(x).", { e: e.map((label) => ({ tuple: [label], cost: 1 })) });
export const byCostFacts = <F extends Record<string, CostRow<string>[]>>(facts: F) => leastCosts("p(x) :- e(x).", facts);
export const inWorkerByFacts = <L extends Label>(solver: ErgodisWorker, facts: Record<string, L[][]>): Promise<Reachable<L>> =>
  solver.reachable("p(x) :- e(x).", facts);

// Facts that have one form or another.
declare const either: { e: string[][] } | { f: string[][] };
declare const eitherCosts: { e: CostRow<string>[] } | { f: CostRow<string>[] };
declare const given: boolean;
const perhaps = given ? { e: [["a"]] } : {};
export const forms = () => [
  reachable("p(x) :- e(x).", either), reachable("p(x) :- e(x).", perhaps), leastCosts("p(x) :- e(x).", eitherCosts),
];
