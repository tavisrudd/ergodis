/** An integer; pass a bigint beyond 2^53 - 1. */
export type Integer = number | bigint;

/**
 * Integers with positions. A Set, generator, string or sparse array is
 * refused, and so is an array of fractions such as a Float64Array.
 */
export type IntegerList =
  | readonly Integer[] | Int8Array | Uint8Array | Uint8ClampedArray | Int16Array | Uint16Array
  | Int32Array | Uint32Array | BigInt64Array | BigUint64Array;

// --- Errors ---------------------------------------------------------------
// Types are checked first, over the whole input. If any is wrong, only those
// mistakes are reported.

/** The solver gave no answer. Thrown itself only for a fault in the solver. */
export class ErgodisError extends Error {
  protected constructor();
  /** What is wrong, most important first; never empty. */
  readonly diagnostics: readonly [Diagnostic, ...Diagnostic[]];
  /**
   * How many further mistakes were found and not listed, those with the same
   * cause as a listed one included.
   */
  readonly omitted: number;
  /** What an SMT-LIB script printed before it stopped, otherwise empty. */
  readonly output: string;
  /** The first diagnostic's code, such as "unknown-symbol". */
  readonly code: string;
  /** Where in an argument, such as `["jobs", "build", "fast"]`. */
  readonly path: readonly (string | number)[] | null;
  /** The line in a script or rule text, from 1. */
  readonly line: number | null;
  /** The column in characters, from 1. */
  readonly column: number | null;
}

/**
 * A value has the wrong type; nothing is converted silently. Where an integer
 * belongs, true, 1.5, NaN, "3", null and an unsafe integer are all refused.
 * Not an instance of TypeError, because a class has one parent.
 */
export class ErgodisTypeError extends ErgodisError {
  private readonly kind: "type";
}

/** The input is malformed or contradicts itself. */
export class ErgodisInputError extends ErgodisError {
  private readonly kind: "input";
}

/** The input is valid, but this solver does not handle it. */
export class ErgodisUnsupportedError extends ErgodisError {
  private readonly kind: "unsupported";
}

/** The run reached a limit, yours or one built into the solver. */
export class ErgodisLimitError extends ErgodisError {
  private readonly kind: "limit";
  /** The limit's name, the same as `code`, such as "max-work". */
  readonly limit: string;
  /** The limit, or null when no single number states it. */
  readonly value: number | null;
  /**
   * When `assign` stopped at `maxWork`, or because it needed more memory than
   * there is ("memory"), the best plan found so far, in the form `assign`
   * returns; another plan may assign more jobs. Null for every other limit.
   */
  readonly best: BestAssignment | null;
  /**
   * With `best`, a number of jobs that is proved to be enough: no plan assigns
   * more. It can be larger than the most that some plan assigns.
   */
  readonly atMost: number | null;
}

/** A place in an argument: its name, then the names or positions inside it. */
export interface Path {
  readonly type: "path";
  readonly keys: readonly (string | number)[];
}

/** A place in text; the end is one past the last marked character. */
export interface Span {
  readonly type: "span";
  readonly source: "script" | "rules";
  readonly line: number;
  readonly column: number;
  readonly endLine: number;
  readonly endColumn: number;
}

/** One mistake or limit. */
export interface Diagnostic {
  /** A stable name, listed with an explanation in the documentation. */
  readonly code: string;
  /** One line that names the place in the caller's terms. */
  readonly message: string;
  /** Null when the whole problem is at fault, such as a work limit. */
  readonly place: Path | Span | null;
  /** What to write beside the marked text. */
  readonly label: string | null;
  readonly found: string | null;
  readonly expected: string | null;
  /** Other places that explain this one, such as an earlier declaration. */
  readonly related: readonly { readonly place: Path | Span; readonly message: string }[];
  readonly help: {
    readonly text: string;
    /** Whether this fixes the mistake. False marks a guess, worded as a question. */
    readonly certain: boolean;
    /** Text to put in the marked span, when that is the whole fix. */
    readonly replacement: string | null;
  } | null;
}

// --- Assigning jobs -------------------------------------------------------

/** Internal, for `positiveGrading`. A list for listed capacities, names for named ones. */
export type WeightsFor<Capacities> =
  Capacities extends IntegerList ? IntegerList : { readonly [Name in keyof Capacities]: Integer };

export interface AssignOptions<Capacities = IntegerList> {
  /**
   * Stop with an `ErgodisLimitError` after this much work: a count of search
   * steps and comparisons. The count repeats exactly for the same input and
   * grows with time, but the time for each unit differs between problems. A
   * stop can pass the limit by one block of work.
   */
  readonly maxWork?: Integer | undefined;
  /**
   * A weight for each capacity, in the form of the capacities, such that weight
   * times load adds up to the same positive total for every option that fits,
   * and at least one option must fit. The search can then be faster, and the
   * number of jobs assigned is unchanged.
   */
  readonly positiveGrading?: WeightsFor<Capacities> | undefined;
}

/** The largest possible set of jobs that fits. */
export interface Assignment {
  /** The number of jobs assigned; no assignment has more. */
  assigned: number;
  /** Whether every job is assigned. */
  allAssigned: boolean;
  /** Each job's chosen option by index, or null. Compare with null: 0 is an option. */
  choices: (number | null)[];
  /** The load placed on each capacity. */
  totalLoads: number[];
  /**
   * The work done, in the unit of `maxWork`: a count of search steps and
   * comparisons. It is the same for the same input, but the time for each
   * unit differs between problems.
   */
  work: number;
}

/**
 * `Loads` when it can have one load for each capacity. Lists written in place
 * have known lengths; any other list passes and is checked when called.
 */
type LoadList<Capacities, Loads> =
  Capacities extends { readonly length: infer Expected extends number }
    ? Loads extends { readonly length: infer Found extends number }
      ? number extends Expected | Found ? Loads
        : Found extends Expected ? Loads
        : `expected ${Expected} loads, found ${Found}`
      : Loads
    : Loads;

/** Checks every option of every job with `LoadList`. */
type JobList<Capacities, Jobs> = {
  readonly [Job in keyof Jobs]: {
    readonly [Option in keyof Jobs[Job]]: LoadList<Capacities, Jobs[Job][Option]>;
  };
};

/** What an object with names lacks, and a list, a Map, a Set, a function or a Date has. */
interface Plain {
  readonly [Symbol.iterator]?: never;
  readonly [Symbol.hasInstance]?: never;
  readonly [Symbol.toPrimitive]?: never;
}

/** Internal. An object with names. A class instance without methods passes, and is refused when called. */
export type PlainObject = object & Plain;

/**
 * Checks that every load is an integer on a named capacity. It leaves out symbols, so that
 * a list or a Date among the jobs fails on `Plain` and not on the type `never`.
 */
type NamedJobs<Capacities, Jobs> = PlainObject & {
  readonly [Job in keyof Jobs]: PlainObject & {
    readonly [Option in keyof Jobs[Job] as Exclude<Option, symbol>]: PlainObject & {
      // A name known only at run time is checked when called. Not `Integer`, so that
      // an error at a load names `number`.
      readonly [Name in keyof Jobs[Job][Option] as Exclude<Name, symbol>]:
        string extends Name | keyof Capacities ? number | bigint
          : Name extends keyof Capacities ? number | bigint
          : { readonly mistake: `${Name & string} is not a capacity` };
    };
  };
};

type Lists = readonly (readonly IntegerList[])[];

/** Internal, for the type of `assign`. A list of integers, or integers by name. */
export type CapacitiesFor<Capacities> =
  IntegerList | PlainObject & { readonly [Name in keyof Capacities]: Integer };

/** Internal, for the type of `assign`. What `jobs` must be: lists for listed capacities, names for named ones. */
export type JobsFor<Capacities, Jobs> =
  Capacities extends IntegerList
    ? [Jobs] extends [Lists] ? JobList<Capacities, Jobs>
      : "write a list of jobs, each a list of options, each a list of loads"
    : [Jobs] extends [PlainObject] ? NamedJobs<Capacities, Jobs>
    : "named capacities need jobs with names";

/** Internal, for the type of `assign`. The result in the form of the input. */
export type AssignmentFor<Capacities, Jobs> =
  Capacities extends IntegerList ? Assignment : NamedAssignment<Capacities, Jobs>;

/** The chosen name in each entry, or null. */
export type Choices<Named> = {
  [Name in keyof Named]: (keyof Named[Name] & string) | null;
};

/**
 * An `Assignment` that uses the caller's names. They keep the order of the
 * input, where JavaScript puts names like "7" first, in increasing order.
 */
export interface NamedAssignment<Capacities, Jobs> {
  assigned: number;
  allAssigned: boolean;
  choices: Choices<Jobs>;
  totalLoads: { [Name in keyof Capacities]: number };
  work: number;
}

/**
 * The plan in an error, whose form the types cannot know: `choices` and
 * `totalLoads` can be read by index or by name.
 */
export type BestAssignment =
  | Assignment & {
    choices: { readonly [name: string]: number | null };
    totalLoads: { readonly [name: string]: number };
  }
  | NamedAssignment<Record<string, number>, Record<string, Record<string, unknown>>>;

/**
 * Assign as many jobs as fit, each by at most one of its options.
 *
 * Lists: `assign([5, 4], [[[3, 0], [0, 3]]])`, one load for each capacity.
 * Names: `assign({ gpu: 5 }, { build: { fast: { gpu: 3 } } })`, where a
 * resource an option leaves out has load 0.
 *
 * One signature rather than two overloads, because TypeScript explains only the last
 * overload when none fits, which hides the real mistake.
 */
export function assign<
  const Capacities extends CapacitiesFor<Capacities>,
  const Jobs extends JobsFor<Capacities, Jobs>,
>(
  capacities: Capacities,
  jobs: Jobs,
  options?: AssignOptions<Capacities>,
): AssignmentFor<Capacities, Jobs>;

// --- Selecting within a budget --------------------------------------------

/** A cost and its value. Other fields are ignored. */
export interface SelectOption {
  readonly cost: Integer;
  /** One value, or up to four with the most important first. */
  readonly value: Integer | IntegerList & UpToFour;
}

/**
 * A list with nothing at position 4. The positions make the type of a list written in
 * place count its items; any other list passes and is checked when called.
 */
interface UpToFour {
  readonly 0?: Integer;
  readonly 4?: undefined;
}

/** Options by group and name. */
export type NamedGroups<Groups> = {
  readonly [Group in keyof Groups]: PlainObject & {
    readonly [Option in keyof Groups[Group]]: SelectOption;
  };
};

/** `bigint` when the `bigint` option is true, otherwise `number`. */
export type Exact<Big extends boolean> = Big extends true ? bigint : number;

export interface SelectOptions<Big extends boolean = false> {
  /** Prove each answer and check the proof; true by default. */
  readonly check?: boolean | undefined;
  /** Return values as bigints. Without it, one beyond 2^53 - 1 throws. */
  readonly bigint?: Big | undefined;
}

/**
 * The best selection within one budget. `Groups` is the type of the groups
 * passed: listed groups give each choice by index, named ones by name.
 */
export interface Selection<Total extends Integer = number, Groups = readonly unknown[]> {
  budget: number;
  /** The smallest cost that reaches the value. */
  cost: number;
  /** The greatest total value; the first when options have several. */
  value: Total;
  /** Every total, most important first. */
  values: Total[];
  /** Each group's chosen option by index or by name, or null. */
  choices: Groups extends readonly unknown[] ? (number | null)[] : Choices<Groups>;
  /** Whether a separate checker confirmed a proof that this is optimal. */
  certificateChecked: boolean;
}

/** A `Selection` that uses the caller's names. */
export type NamedSelection<Groups, Total extends Integer = number> = Selection<Total, Groups>;

/**
 * What `groups` may be: a list of groups, each a list of options, or groups
 * by name, each with options by name. Part of the type of `select`; stable.
 */
export type GroupsFor<Groups> =
  | readonly (readonly SelectOption[])[]
  // Not iterable, so that a list of named groups is refused.
  | PlainObject & NamedGroups<Groups>;

/**
 * The result of `select`: one selection for one budget, a list for several.
 * Part of the type of `select`; stable.
 */
export type SelectionFor<Budget, Groups, Total extends Integer> =
  Budget extends IntegerList ? Selection<Total, Groups>[] : Selection<Total, Groups>;

/**
 * Choose at most one `{ cost, value }` option per group for the greatest
 * value. Several budgets are alternatives, answered in order from one
 * preparation.
 *
 * Lists: `select(8, [[{ cost: 3, value: 5 }]])`, with choices by index.
 * Names: `select(8, { site: { small: { cost: 3, value: 5 } } })`, with
 * choices by name.
 *
 * One signature rather than overloads, so that an error points at the
 * mistaken group or field rather than at the budget.
 */
export function select<
  Budget extends Integer | IntegerList,
  Groups extends GroupsFor<Groups>,
  Big extends boolean = false,
>(
  budget: Budget,
  groups: Groups,
  options?: SelectOptions<Big>,
): SelectionFor<Budget, Groups, Exact<Big>>;

// --- SMT-LIB --------------------------------------------------------------

export interface SmtOptions<Big extends boolean = false> {
  /** Return model integers as bigints. Without it, one beyond 2^53 - 1 throws. */
  readonly bigint?: Big | undefined;
}

/** The assertions can all hold. */
export interface Sat<Value extends Integer = number> {
  answer: "sat";
  /**
   * A value for each constant that makes them hold. Functions have no entry.
   * Constants of a declared sort have numbers that are equal exactly when the
   * constants are.
   */
  model: Record<string, Value | boolean>;
}

/** The assertions contradict each other. */
export interface Unsat {
  answer: "unsat";
}

/**
 * Why a check stopped undecided. There is no "timeout", because the
 * WebAssembly solver has no clock, and no "not-recorded", which only a check
 * that runs two searches gives.
 *
 * - "memory": the clauses and proofs the search learned would have passed
 *   their limit of 1 GiB. Narrow the problem with bounds or with smaller
 *   checks between `push` and `pop`.
 * - "integer-range": the search needed to split an integer beyond the 64-bit
 *   range, from -2^63 to 2^63 - 1. Assert bounds within that range on the
 *   integer constants, if the problem allows them.
 * - "capacity": a fixed capacity of the search stopped it: the number of
 *   branches or simplex pivots, the room for learned clauses or in the simplex
 *   tableau, the size of an exact fraction, or the number of splits of a value
 *   whose parts go beyond 64 bits. Please report the script.
 */
export type UnknownReason = "memory" | "integer-range" | "capacity";

/** The solver stopped without deciding. This is not "unsat". */
export interface Unknown {
  answer: "unknown";
  reason: UnknownReason;
}

export type SmtCheck<Value extends Integer = number> = Sat<Value> | Unsat | Unknown;

/** What an SMT-LIB script printed and answered. */
export interface SmtResult<Value extends Integer = number> {
  /** The text the script printed. */
  output: string;
  /** Each `check-sat` in order. */
  checks: SmtCheck<Value>[];
  /** The answer of each check. */
  answers: SmtCheck["answer"][];
}

/** Run an SMT-LIB 2 script over integers, Booleans and uninterpreted functions. */
export function smt<Big extends boolean = false>(
  script: string,
  options?: SmtOptions<Big>,
): SmtResult<Exact<Big>>;

// --- Rules ----------------------------------------------------------------

/** All strings or all numbers within one call. Write labels beyond 2^53 - 1 as text. */
export type Label = string | number;

/** A tuple and its cost, both as input and as a result. */
export interface CostRow<L extends Label = Label> {
  readonly tuple: readonly L[];
  readonly cost: Integer;
}

/**
 * Internal, for the types of `reachable` and `leastCosts`. The labels of one tuple, at most
 * three. The positions make a row written in place give each label to `L` by itself, so that
 * text beside a number is an error. Any other list passes and is checked when called.
 */
export type Row<L> = readonly (L & Label)[] & { readonly 0?: L; readonly 1?: L; readonly 2?: L };

/**
 * Internal, for the types of `reachable` and `leastCosts`. The first form takes the type of
 * a declared interface, and the second one of several types of facts.
 */
export type FactsFor<Relation extends string, Fact> =
  | PlainObject & { readonly [Name in Relation]: readonly Fact[] }
  | { readonly [relation: string]: readonly Fact[] };

/** Internal, for the type of `leastCosts`. */
export interface RowWithCost<L> {
  readonly tuple: Row<L>;
  readonly cost: Integer;
}

export interface RuleOptions {
  /** Return the certificate that names a rule for each derived value. */
  readonly support?: boolean | undefined;
}

/** Every fact the rules derive, with a checked certificate. */
export class Reachable<L extends Label = Label> {
  private constructor();
  /** The rule document the solver answered. */
  readonly program: Readonly<Record<string, unknown>>;
  /** The certificate document. */
  readonly certificate: Readonly<Record<string, unknown>>;
  /** What each label number in `program` and `certificate` stands for. */
  readonly labels: readonly L[];
  /** One relation's tuples. */
  relation(name: string): L[][];
}

/** The least cost of every fact the rules derive, with a checked certificate. */
export class LeastCosts<L extends Label = Label> {
  private constructor();
  readonly program: Readonly<Record<string, unknown>>;
  readonly certificate: Readonly<Record<string, unknown>>;
  readonly labels: readonly L[];
  /** One relation's tuples with their least costs; others cannot be derived. */
  relation(name: string): { tuple: L[]; cost: number }[];
}

/**
 * Derive every fact that follows from `rules`, such as `p(y) :- p(x), e(x, y).`
 *
 * One signature rather than overloads for text and numbers, so that an error points
 * at the mistaken option or row rather than at a correct label.
 */
export function reachable<L = string, Relation extends string = string>(
  rules: string,
  facts: FactsFor<Relation, Row<L>>,
  options?: RuleOptions,
): Reachable<L & Label>;

/** Derive the least cost of every fact; a rule adds the costs of its body. */
export function leastCosts<L = string, Relation extends string = string>(
  rules: string,
  facts: FactsFor<Relation, RowWithCost<L>>,
  options?: RuleOptions,
): LeastCosts<L & Label>;

export {};
