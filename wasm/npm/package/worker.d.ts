import type {
  AssignmentFor, AssignOptions, CapacitiesFor, Exact, FactsFor, GroupsFor, Integer, IntegerList, JobsFor,
  Label, LeastCosts, Reachable, Row, RowWithCost, RuleOptions, SelectionFor, SelectOptions, SmtOptions, SmtResult,
} from "./index.js";

export {
  ErgodisError, ErgodisInputError, ErgodisLimitError, ErgodisTypeError,
  ErgodisUnsupportedError,
} from "./index.js";

/**
 * The solver in a Web Worker in a browser, or in a worker thread in Node: the
 * same functions, each returning a promise. In Node the thread keeps the
 * process running only while a call waits for its answer.
 */
export class ErgodisWorker {
  constructor();
  assign<
    const Capacities extends CapacitiesFor<Capacities>,
    const Jobs extends JobsFor<Capacities, Jobs>,
  >(
    capacities: Capacities,
    jobs: Jobs,
    options?: AssignOptions<Capacities>,
  ): Promise<AssignmentFor<Capacities, Jobs>>;
  select<
    Budget extends Integer | IntegerList,
    Groups extends GroupsFor<Groups>,
    Big extends boolean = false,
  >(
    budget: Budget,
    groups: Groups,
    options?: SelectOptions<Big>,
  ): Promise<SelectionFor<Budget, Groups, Exact<Big>>>;
  smt<Big extends boolean = false>(
    script: string,
    options?: SmtOptions<Big>,
  ): Promise<SmtResult<Exact<Big>>>;
  reachable<L = string, Relation extends string = string>(
    rules: string,
    facts: FactsFor<Relation, Row<L>>,
    options?: RuleOptions,
  ): Promise<Reachable<L & Label>>;
  leastCosts<L = string, Relation extends string = string>(
    rules: string,
    facts: FactsFor<Relation, RowWithCost<L>>,
    options?: RuleOptions,
  ): Promise<LeastCosts<L & Label>>;
  /** Stop the Worker at once; unfinished calls reject with `ErgodisError`. */
  terminate(): void;
}
