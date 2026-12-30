// Each operation returns its request text and a function that reads the reply
// text into a result. The direct functions and the Worker client share them.

import {
  alternatives, didYouMean, ErgodisError, failure, help, nearest, problem, quoted, shorten,
} from "./errors.js";
import { Reader } from "./inputs.js";

/**
 * Return what `convert` makes of the answer in a reply, or throw its error. A
 * limit's error can come with the best plan found so far, which `convert`
 * reads into the error's `best`, and the most jobs any plan can assign.
 */
function answerOf(reply, convert, rename) {
  try {
    const { answer, error, best } = JSON.parse(reply);
    if (error) {
      const stopped = failure(error, rename);
      if (best !== undefined) [stopped.best, stopped.atMost] = [convert(best), best.at_most];
      throw stopped;
    }
    return convert(answer);
  } catch (error) {
    if (error instanceof ErgodisError) throw error;
    throw problem("fault", "unexpected-reply", "the solver gave a reply that this package cannot read", {
      found: `${error.message}, in ${shorten(String(reply))}`,
      ...help("this is a defect in Ergodis, not in your input; please report it with the input at " +
        "https://github.com/tavisrudd/ergodis/issues"),
    });
  }
}

/** Return an integer's digits as a bigint, or as a number if that is exact. */
function exact(value, bigint, what, output) {
  if (bigint) return BigInt(value);
  if (Number.isSafeInteger(Number(value))) return Number(value);
  throw problem("input", "bigint-needed",
    `${what} is ${value}, which a JavaScript number cannot hold exactly`,
    help("pass { bigint: true }"), output);
}

// --- Names. The solver works with positions. ---

const withNames = (keys, values) => Object.fromEntries(keys.map((key, index) => [key, values[index]]));

const chosen = (names, choices) => (!names ? choices
  : withNames(names.outer, choices.map((choice, index) =>
    (choice === null ? null : names.inner[index][choice]))));

/** Return a function that puts the caller's names in a path of the solver. */
const renamer = (names) => (path) => path.map((key, depth) => {
  // The weights of `positiveGrading` follow the capacities.
  if (path[0] === "positive_grading") return depth === 0 ? "positiveGrading" : names?.resources[key] ?? key;
  if (!names || typeof key === "string" || path[0] === "budget") return key;
  if (path[0] === "capacities") return names.resources[key];
  return [null, names.outer, names.inner[path[1]], names.resources][depth]?.[key] ?? key;
});

// --- The operations ---

export function assign(capacities, jobs, options) {
  const reader = new Reader();
  const { maxWork = null, positiveGrading } =
    reader.settings("assign", options, { maxWork: "integer", positiveGrading: "weights" });
  const { document, names } = reader.assignment(capacities, jobs, positiveGrading);
  reader.finish();
  const read = (reply) => answerOf(reply, (answer) => ({
    assigned: answer.assigned,
    allAssigned: answer.all_assigned,
    choices: chosen(names, answer.choices),
    totalLoads: names ? withNames(names.resources, answer.total_loads) : answer.total_loads,
    work: answer.work,
  }), renamer(names));
  return { request: `{"assign":{"problem":${document},"max_work":${maxWork}}}`, read };
}

export function select(budget, groups, options) {
  const reader = new Reader();
  const { document, several, names } = reader.selection(budget, groups);
  const { check = true, bigint } = reader.settings("select", options, { check: "boolean", bigint: "boolean" });
  reader.finish();
  const selection = (answer) => {
    const values = answer.values.map((value) => exact(value, bigint, "a total value"));
    return {
      budget: answer.budget,
      cost: answer.cost,
      value: values[0],
      values,
      choices: chosen(names, answer.choices),
      certificateChecked: answer.certificate_checked,
    };
  };
  const read = (reply) => answerOf(reply, (answers) => {
    const selections = answers.map(selection);
    return several ? selections : selections[0];
  }, renamer(names));
  return { request: `{"select":{"problem":${document},"check":${check}}}`, read };
}

export function smt(script, options) {
  const reader = new Reader();
  const source = reader.script(script);
  const { bigint } = reader.settings("smt", options, { bigint: "boolean" });
  reader.finish();
  const read = (reply) => answerOf(reply, ({ output, checks }) => {
    const modelled = (model, index) => Object.entries(model).map(([name, value]) =>
      [name, typeof value === "boolean" ? value
        : exact(value, bigint, `the value of \`${name}\` in checks[${index}]`, output)]);
    return {
      output,
      checks: checks.map(({ answer, model, reason }, index) => {
        switch (answer) {
          case "sat": return { answer, model: Object.fromEntries(modelled(model, index)) };
          case "unsat": return { answer };
          case "unknown": return { answer, reason };
          default: throw new Error(`unknown answer ${answer}`);
        }
      }),
      answers: checks.map(({ answer }) => answer),
    };
  });
  return { request: `{"smt":{"script":${source}}}`, read };
}

/** The facts of each relation, with the documents that prove them. */
class Facts {
  #relations;

  constructor(relations, { labels, program, certificate }) {
    this.#relations = new Map(relations);
    this.labels = Object.freeze(labels);
    this.program = program;
    this.certificate = certificate;
  }

  relation(name) {
    const reader = new Reader();
    reader.text("name", name);
    reader.finish();
    const rows = this.#relations.get(name);
    if (rows) return structuredClone(rows);
    const names = [...this.#relations.keys()];
    throw problem("input", "unknown-relation", `the result has no relation ${quoted(shorten(name))}`,
      { expected: alternatives(names), ...didYouMean(nearest(name, names)) });
  }
}

/** Every fact that follows from the rules. */
export class Reachable extends Facts {}

/** The least cost of every fact that follows from the rules. */
export class LeastCosts extends Facts {}

function ruleOperation(call, kind, Result, [rules, facts, options]) {
  const reader = new Reader();
  const costs = Result === LeastCosts;
  const document = `{"rules":${reader.text("rules", rules)},"facts":${reader.facts(facts, costs)}}`;
  const { support = false } = reader.settings(call, options, { support: "boolean" });
  reader.finish();
  const read = (reply) => answerOf(reply, (answer) => {
    // Every integer label was an exact number in the facts, or a small one in a rule.
    const labels = (tuple) => (answer.integer_labels ? tuple.map(Number) : tuple);
    const row = costs ? ({ tuple, cost }) => ({ tuple: labels(tuple), cost }) : labels;
    const relations = Object.entries(answer.relations).map(([name, rows]) => [name, rows.map(row)]);
    return new Result(relations, { ...answer, labels: labels(answer.labels) });
  });
  return { request: `{"${kind}":{"problem":${document},"support":${support}}}`, read };
}

export const reachable = (...input) => ruleOperation("reachable", "reachable", Reachable, input);
export const leastCosts = (...input) => ruleOperation("leastCosts", "least_costs", LeastCosts, input);
