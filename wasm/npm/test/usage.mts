// Programs for the whole interface. Each `@ts-expect-error` line is a mistake the
// types must catch: compiling fails if one stops being an error.
import {
  assign, ErgodisInputError, ErgodisLimitError, ErgodisTypeError, ErgodisUnsupportedError,
  leastCosts, reachable, select, smt,
} from "ergodis";
import type {
  Assignment, AssignOptions, CostRow, Label, LeastCosts, NamedAssignment, NamedSelection, Reachable, Selection, SelectOption,
  SmtCheck,
} from "ergodis";
import { ErgodisWorker } from "ergodis/worker";

type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends <T>() => T extends B ? 1 : 2 ? true : false;
const exactly = <A, B>(_same: Equal<A, B>): void => {};

// Assign jobs: plain lists, typed arrays and readonly arrays.
const plan = assign([5, 4], [[[3, 0], [0, 3]], [[2, 0], [0, 2]], [[4, 0], [0, 4]]]);
exactly<typeof plan, Assignment>(true);
console.log(plan.assigned, plan.allAssigned, plan.choices, plan.totalLoads);
assign(Uint32Array.of(5, 4), [[[3, 0], [0, 3]]] as const);
assign(BigUint64Array.of(5n), [[Uint8Array.of(3)]]);

// Lists held in ordinary variables are checked when called, not here.
const capacities = [5, 4];
const loads = [[[3, 0], [0, 3]], [[2, 0]]];
assign(capacities, loads);
assign([5, 4], loads);
assign(capacities, [[[3, 0]]]);

// Assign jobs: names in, names out.
const named = assign(
  { gpu: 5, cpu: 4 },
  { build: { gpu: { gpu: 3 }, cpu: { cpu: 3 } }, train: { both: { gpu: 2, cpu: 2 } } },
);
const trained: "both" | null = named.choices.train;
const built: "gpu" | "cpu" | null = named.choices.build;
console.log(trained, built);
console.log(named.totalLoads.gpu satisfies number);
for (const [job, option] of Object.entries(named.choices)) console.log(job, option ?? "does not fit");

// Names known only at run time.
const hours: Record<string, number> = { build: 3, test: 2 };
const jobs = Object.fromEntries(Object.entries(hours).map(([job, h]) => [job, { gpu: { gpu: h } }]));
const dynamic = assign({ gpu: 5 }, jobs);
exactly<typeof dynamic.choices, { [x: string]: "gpu" | null }>(true);
const measured: Record<string, number> = { gpu: 3 };
assign({ gpu: 5 }, { build: { fast: measured } });

// Assign jobs: a helper for any names takes plain records, or casts to them.
type Jobs = Record<string, Record<string, Record<string, number>>>;
function plain(offered: Record<string, number>, wanted: Jobs): Record<string, string | null> {
  return assign(offered, wanted).choices;
}
function casting<C extends Record<string, number>>(offered: C, wanted: Jobs): number {
  return assign(offered as Record<string, number>, wanted).assigned;
}
console.log(plain({ gpu: 5 }, { build: { fast: { gpu: 3 } } }), casting({ gpu: 5 }, { build: { fast: { gpu: 3 } } }));

// Weights in the form of the capacities.
assign([5, 4], [[[2, 0], [0, 1]]], { positiveGrading: [1, 2] });
assign({ gpu: 5, cpu: 4 }, { build: { gpu: { gpu: 2 }, cpu: { cpu: 1 } } }, { positiveGrading: { cpu: 2, gpu: 1n } });

// Select: one budget, several alternatives, and names.
// `groups` has no annotation: an array of pairs would need one.
const groups = [
  [{ cost: 3, value: 5 }, { cost: 4, value: 6 }],
  [{ cost: 4, value: 7 }, { cost: 6, value: 9 }],
];
const best = select(8, groups);
exactly<typeof best, Selection<number>>(true);
for (const answer of select([5, 8], groups)) console.log(answer.budget, answer.value, answer.choices);
const choice = select(8, {
  site: { small: { cost: 3, value: 5 }, large: { cost: 4, value: 6 } },
  app: { small: { cost: 4, value: 7 } },
});
exactly<typeof choice.choices, { site: "small" | "large" | null; app: "small" | null }>(true);
interface Versions { site: { small: { cost: number; value: number } } }
const declared: Versions = { site: { small: { cost: 3, value: 5 } } };
console.log(select([5, 8], declared, { check: false })[0]?.choices.site);

// Select: fields other than cost and value are ignored, in both forms.
select(5, [[{ cost: 1, value: 2, note: "cheap" }]]);
select(5, { tent: { take: { cost: 1, value: 2, note: "cheap" } } });

// Select: a generic helper over named groups.
function bestOf<Groups extends Record<string, Record<string, { cost: number; value: number }>>>(
  budget: number,
  offered: Groups,
): (keyof Groups[keyof Groups] & string) | null {
  return Object.values(select(budget, offered).choices)[0] ?? null;
}
console.log(bestOf(3, { app: { small: { cost: 1, value: 1 } } }));
function selectNamed<Groups extends Record<string, Record<string, SelectOption>>>(
  offered: Groups,
): NamedSelection<Groups> {
  return select(8, offered);
}
function selectListed<Groups extends readonly (readonly SelectOption[])[]>(offered: Groups): Selection[] {
  return select([4, 8], offered);
}
console.log(selectNamed({ app: { small: { cost: 1, value: 1 } } }).choices.app, selectListed([]).length);

// Select: bigint values, including when a variable decides.
exactly<typeof bigs.value, bigint>(true);
const bigs = select(1, [[{ cost: 1, value: 9007199254740993n }]], { bigint: true });
declare const wide: boolean;
const either = select(1, [[{ cost: 1, value: [2, 3] }]], { bigint: wide });
exactly<typeof either.value, number | bigint>(true);

// SMT: handle every answer.
function explain(check: SmtCheck): string {
  switch (check.answer) {
    case "sat":
      exactly<typeof check.model, Record<string, number | boolean>>(true);
      return `x = ${check.model["x"]}`;
    case "unsat":
      return "contradiction";
    case "unknown":
      return `not decided: ${check.reason}`;
    default:
      return check satisfies never;
  }
}
const result = smt("(declare-const x Int) (assert (= (* 2 x) 14)) (check-sat)");
const first = result.checks[0]!;
console.log(result.answers, explain(first));

// Rules: least costs, then plain reachability, from lists without annotations.
const roads = [{ tuple: ["home", "mall"], cost: 4 }, { tuple: ["home", "park"], cost: 1 }];
const found = leastCosts("dist(y) :- dist(x), road(x, y).", {
  road: roads, dist: [{ tuple: ["home"], cost: 0 }],
});
const rows = found.relation("dist");
exactly<typeof rows, { tuple: string[]; cost: number }[]>(true);
const edges = [[0, 1], [1, 2]];
const closure = reachable("path(x, y) :- edge(x, y).", { edge: edges });
for (const [from, to] of closure.relation("path")) console.log(from, to);

// Rules: text and number labels, either of them, and helpers for both.
const texts = reachable("p(x) :- e(x).", { e: [["a"], ["b"]] }, { support: true });
exactly<typeof texts, Reachable<string>>(true);
exactly<typeof closure, Reachable<number>>(true);
exactly<typeof found, LeastCosts<string>>(true);
const labelled: Record<string, Label[][]> = { e: [["a"]] };
const eitherLabel = reachable("p(x) :- e(x).", labelled);
exactly<typeof eitherLabel, Reachable<Label>>(true);
function derive<L extends Label>(facts: Record<string, L[][]>): Reachable<L> {
  return reachable("p(x) :- e(x).", facts);
}
function cheapest<L extends Label>(facts: Record<string, CostRow<L>[]>): LeastCosts<L> {
  return leastCosts("p(x) :- e(x).", facts);
}
void [derive({ e: [["a"]] }).labels, cheapest({ e: [{ tuple: [1], cost: 1 }] }).labels];
async function deriveInWorker<L extends Label>(
  solver: ErgodisWorker,
  facts: Record<string, L[][]>,
): Promise<Reachable<L>> {
  return solver.reachable("p(x) :- e(x).", facts);
}
void deriveInWorker;

// Rules: facts with a declared interface, and rows whose length is known.
interface Edges { edge: [string, string][]; start: string[][] }
const declaredEdges: Edges = { edge: [["home", "mall"]], start: [["home"]] };
const fromInterface = reachable("at(y) :- start(x), edge(x, y).", declaredEdges);
exactly<typeof fromInterface, Reachable<string>>(true);
interface Roads { readonly road: readonly CostRow<number>[] }
const declaredRoads: Roads = { road: [{ tuple: [0, 1], cost: 4 }] };
const costsFromInterface = leastCosts("dist(y) :- road(x, y).", declaredRoads);
exactly<typeof costsFromInterface, LeastCosts<number>>(true);
void [fromInterface.relation("at"), costsFromInterface.relation("dist")];
void [reachable<string>("p(x) :- e(x).", { e: [["a"]] }), reachable("p() :- e().", { e: [[]] })];

// Lists held in variables are checked when called, not here.
const weights = [1, 2];
const values = [2, 3];
const budgets: number[] = [5, 8];
assign([5, 4], [[[2, 0], [0, 1]]], { positiveGrading: weights });
assign(capacities, [[[2, 0], [0, 1]]], { positiveGrading: [1, 2] });
const options: AssignOptions = { positiveGrading: weights };
assign([5, 4], [[[2, 0], [0, 1]]], options);
const limits: AssignOptions<{ gpu: number }> = { maxWork: 1000 };
assign({ gpu: 5 }, { build: { fast: { gpu: 3 } } }, limits);
select(budgets, [[{ cost: 1, value: values }, { cost: 2, value: [1, 2] }]]);
select([5, 8], [[{ cost: 1, value: [1, 2, 3, 4] }, { cost: 2, value: Int32Array.of(1, 2, 3, 4) }]]);

// The best plan of a stopped search: by name, by index, or as the type of the call.
export function bestPlan(error: ErgodisLimitError): void {
  if (!error.best) return;
  const count: number = error.best.assigned;
  const byName: string | number | null | undefined = error.best.choices["build"];
  const dotted: string | number | null | undefined = error.best.choices.build;
  const byIndex: string | number | null | undefined = error.best.choices[0];
  const load: number | undefined = error.best.totalLoads.gpu;
  const list = error.best as Assignment;
  const names = error.best as NamedAssignment<{ gpu: number }, { build: { fast: { gpu: number } } }>;
  const most: number | null = error.atMost;
  console.log(count, most, byName, dotted, byIndex, load, list.choices.length, names.choices.build);
}

// Errors: one class to catch them all, four to tell them apart.
export function report(error: unknown): void {
  if (error instanceof ErgodisInputError) {
    for (const { code, message, place, help } of error.diagnostics) {
      console.log(code, message, place?.type === "span" ? place.line : place?.keys);
      if (help?.certain) console.log(help.text);
    }
  } else if (error instanceof ErgodisTypeError) {
    console.log(error.code, error.path);
  } else if (error instanceof ErgodisUnsupportedError) {
    console.log(error.line, error.column);
  } else if (error instanceof ErgodisLimitError) {
    console.log(error.limit, error.value);
  } else {
    throw error;
  }
}

// In a Web Worker.
export async function inWorker(): Promise<"small" | null> {
  const solver = new ErgodisWorker();
  try {
    const listed = await solver.select([4, 8], [[{ cost: 4, value: 7 }]]);
    exactly<typeof listed, Selection<number>[]>(true);
    return (await solver.select(8, { app: { small: { cost: 4, value: 7 } } })).choices.app;
  } catch (error) {
    if (error instanceof ErgodisLimitError) console.log(error.limit, error.value);
    throw error;
  } finally {
    solver.terminate();
  }
}

/** Never called, because a rule needs facts for its relations. */
export function withoutFacts(): void {
  const none = reachable("p(x) :- e(x).", {});
  exactly<typeof none, Reachable<string>>(true);
}

/** Never called. */
export function mistakes(): void {
  // @ts-expect-error options are lists of loads, not machine numbers
  assign([1, 1], [[0, 1], [0, 1]]);
  // @ts-expect-error named jobs need named capacities
  assign([5], { build: { gpu: { gpu: 3 } } });
  // @ts-expect-error named capacities need named weights
  assign({ gpu: 5 }, { build: { gpu: { gpu: 3 } } }, { positiveGrading: [1] });
  // @ts-expect-error every capacity needs a weight
  assign({ gpu: 5, cpu: 4 }, { build: { gpu: { gpu: 3 } } }, { positiveGrading: { gpu: 1 } });
  // @ts-expect-error a Boolean is not an integer
  assign([true], [[[1]]]);
  // @ts-expect-error null is not an integer
  assign([null], [[[1]]]);
  // @ts-expect-error text is not an integer
  assign(["5"], [[[1]]]);
  // @ts-expect-error text is not a list
  assign("54", [[[1, 0]]]);
  // @ts-expect-error a Set has no positions
  assign(new Set([5, 4]), [[[1, 0]]]);
  // @ts-expect-error a Float64Array is for fractions
  assign(new Float64Array([5]), [[[1]]]);
  // @ts-expect-error a Map is not an object with names
  assign(new Map([["gpu", 5]]), { build: { fast: { gpu: 3 } } });
  // @ts-expect-error a misspelt option
  assign([5], [[[1]]], { maxTransition: 1 });
  // @ts-expect-error check is true or false
  select(5, groups, { check: "no" });
  // @ts-expect-error one load, but two capacities
  assign([5, 4], [[[3, 0]], [[2]]]);
  // @ts-expect-error three loads, but two capacities
  assign([5, 4], [[[3, 0, 1]]]);
  // @ts-expect-error no such resource
  assign({ gpu: 5 }, { build: { gpu: { gpuu: 3 } } });
  // @ts-expect-error no such resource beside a correct one
  assign({ gpu: 5, cpu: 4 }, { build: { gpu: { gpu: 3, cpuu: 1 } } });
  // @ts-expect-error undefined is not a load
  assign({ gpu: 5 }, { build: { gpu: { gpu: undefined } } });
  // @ts-expect-error renamed, because it never meant "proved"
  plan.complete;
  // @ts-expect-error the solver has no clock
  assign([1], [[[1]]], { timeout: 1 });
  // @ts-expect-error each group is a list of options
  select(5, [{ cost: 3, value: 5 }, { cost: 4, value: 6 }]);
  // @ts-expect-error an option has a cost
  select(5, [[{ csot: 3, value: 5 }]]);
  // @ts-expect-error an option has a value
  select(5, [[{ cost: 3, vaule: 5 }]]);
  // @ts-expect-error named groups have named options
  select(5, { app: [{ cost: 3, value: 5 }] });
  // @ts-expect-error listed groups have listed options
  select(5, [{ small: { cost: 3, value: 5 } }]);
  // @ts-expect-error several budgets give several selections
  select([5, 8], groups).value;
  // @ts-expect-error a group may have no choice
  plan.choices.map((index) => index + 1);
  // @ts-expect-error no such option
  if (choice.choices.site === "medium") return;
  // @ts-expect-error no such answer
  if (result.answers[0] === "usnat") return;
  // @ts-expect-error only a "sat" check has a model
  first.model;
  // @ts-expect-error only an "unknown" check has a reason
  if (first.answer === "sat") first.reason;
  // @ts-expect-error a tuple is a list
  reachable("p(x) :- e(x).", { e: ["home"] });
  // @ts-expect-error labels are all strings or all numbers
  reachable("p(x) :- e(x).", { e: [["home"], [1]] });
  // @ts-expect-error reachable takes no costs
  reachable("p(x) :- e(x).", { e: [{ tuple: ["home"], cost: 1 }] });
  // @ts-expect-error every fact needs a cost
  leastCosts("p(x) :- e(x).", { e: [["home"]] });
  // @ts-expect-error an input error has no limit
  (error: ErgodisInputError) => error.limit;
}
