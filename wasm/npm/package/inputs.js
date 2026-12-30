// The one place that checks the caller's values and turns them into request
// text. It checks types and names; the solver checks numbers, lengths and
// rules. No value is changed or converted silently.

import {
  alternatives, didYouMean, expression, failure, guess, help, literal, mistake, nearest, quoted, shorten,
} from "./errors.js";

/** Most mistakes one error lists; it counts the rest. */
const MAX_SHOWN = 5;
const UNITS = { capacity: "capacities" };
const LARGEST = Number.MAX_SAFE_INTEGER;
/** Integers whose range ends below `LARGEST`, so that a number beyond it is only too large. */
const BOUNDED = new Set(["capacity", "load", "weight", "budget", "cost"]);
/** A name of an SMT-LIB file. No script without a bracket has a command. */
const FILE_NAME = /^[^();"|\n]+\.smt2?$/i;

const kindOf = (value) => Object.prototype.toString.call(value).slice(8, -1);

const isObject = (value) => typeof value === "object" && value !== null;

/** Whether a value has a length, positions and no fractions by type. */
const isList = (value) => Array.isArray(value) ||
  (ArrayBuffer.isView(value) && !/^(DataView|Float\d+Array)$/.test(kindOf(value)));

/** Whether a value is a plain object, whose keys are names. */
function isNamed(value) {
  if (!isObject(value) || isList(value) || kindOf(value) !== "Object") return false;
  const prototype = Object.getPrototypeOf(value);
  return prototype === null || Object.getPrototypeOf(prototype) === null;
}

/** A value as a message names it. */
function described(value) {
  if (typeof value === "string") return `the text ${shorten(JSON.stringify(value))}`;
  if (typeof value === "bigint") return shorten(`${value}n`);
  if (typeof value === "function" || typeof value === "symbol") return `a ${typeof value}`;
  if (!isObject(value)) return String(value);
  if (Array.isArray(value)) return "a list";
  const kind = kindOf(value);
  return kind === "Object" ? "an object" : `${/^[AEIO]/.test(kind) ? "an" : "a"} ${kind}`;
}

/** The place in `script` of its part on one line from `start` to `end`. */
function span(script, start, end) {
  // A line of a script ends at a line feed, a carriage return or both.
  const lines = script.slice(0, start).split(/\r\n|\r|\n/);
  const [line, column] = [lines.length, [...lines.at(-1)].length + 1];
  return { source: "script", line, column, end_line: line, end_column: column + [...script.slice(start, end)].length };
}

/** Reads the arguments of one call and collects every mistake in them. */
export class Reader {
  #path = [];
  #reports = {
    type: { kind: "type", diagnostics: [], omitted: 0, value: null, output: "" },
    input: { kind: "input", diagnostics: [], omitted: 0, value: null, output: "" },
  };

  /** Add a mistake at the current place. `unit` is what several such places are. */
  #add(kind, code, message, { unit = "place", ...details } = {}) {
    const report = this.#reports[kind];
    const place = this.#path.length === 0 ? null : { path: [...this.#path] };
    const found = mistake(code, message, { place, ...details });
    const same = place && report.diagnostics.find((other) =>
      other.code === code && other.message === message && other.repeats.unit === unit);
    if (same) same.repeats.count += 1;
    else if (report.diagnostics.length === MAX_SHOWN) report.omitted += 1;
    else report.diagnostics.push({ ...found, repeats: { count: 0, unit, units: UNITS[unit] ?? `${unit}s` } });
  }

  /** Throw the mistakes found: the wrong types, or otherwise the rest. */
  finish() {
    for (const report of Object.values(this.#reports)) {
      if (report.diagnostics.length > 0) throw failure(report);
    }
  }

  at(key, read) {
    this.#path.push(key);
    const result = read();
    this.#path.pop();
    return result;
  }

  /** Return the text of an integer, refusing a number that may be rounded. */
  integer(value, unit, { form = "an integer", code = "not-an-integer", ...details } = {}) {
    if (typeof value === "bigint" || Number.isSafeInteger(value)) return String(value);
    if (Number.isInteger(value) && BOUNDED.has(unit)) return String(BigInt(value));
    if (Number.isInteger(value)) {
      const [side, sign] = value < 0 ? ["below", "-"] : ["above", ""];
      this.#rounded(value, unit, `numbers ${side} ${sign}${LARGEST} must be bigints, ` +
        `such as ${sign}${BigInt(LARGEST) + 2n}n`);
    } else {
      const found = typeof value === "boolean" ? "a Boolean" : null;
      this.#add("type", code, `{0} must be ${form}, not ${literal(described(value))}`,
        { unit, found, ...(value == null ? details : {}) });
    }
    return "0";
  }

  #rounded(value, unit, advice) {
    this.#add("type", "inexact-number", `{0} is ${BigInt(value)}, which JavaScript may have rounded`,
      { unit, ...help(advice) });
  }

  integers(value, what, unit, advice) {
    return `[${this.list(value, what, (item) => this.integer(item, unit), advice)}]`;
  }

  oneOrMany(value, unit) {
    const form = "an integer or a list of integers";
    if (isList(value) || kindOf(value) === "Set" || typeof value?.next === "function") {
      return this.integers(value, "integers", unit);
    }
    if (typeof value === "string" || isObject(value)) {
      this.#add("type", "not-a-list", `{0} must be ${form}, not ${literal(described(value))}`);
      return "0";
    }
    return this.integer(value, unit, { form });
  }

  /** Return what `read` makes of each item of a list of `what`. */
  list(value, what, read, { nesting, unordered } = {}) {
    if (!isList(value)) {
      this.#notAList(value, what, nesting, unordered);
      return [];
    }
    return Array.from(value, (item, index) => this.at(index, () => {
      if (index in value) return read(item);
      this.#add("type", "missing-item", "{0} is missing", { found: "a gap in the array" });
      return "0";
    }));
  }

  #notAList(value, what, nesting, unordered = "wrap it in Array.from(...)") {
    if (this.#path.length === 1 && this.#otherNames(value)) return;
    const add = (message, advice) =>
      this.#add("type", "not-a-list", message, advice && help(advice));
    if (kindOf(value) === "Set") {
      add("{0} must be a list, but a set has no order", unordered);
    } else if (isObject(value) && typeof value.next === "function") {
      const kind = kindOf(value) === "Generator" ? "a generator" : "an iterator";
      add(`{0} must be a list of ${what}, but ${kind} can be read only once`, "wrap it in Array.from(...)");
    } else {
      add(`{0} must be a list of ${what}, not ${literal(described(value))}`, nesting);
    }
  }

  /**
   * Return the names of an object of `what` and what `read` makes of each value.
   * `advice` is what an error adds.
   */
  named(value, what, read, advice) {
    if (!isNamed(value)) {
      if (isList(value) && this.#path.length > 1) {
        this.#add("type", "mixed-forms", `{0} is a list, but ${this.#path[0]} has names`, advice);
      } else if (!this.#otherNames(value)) {
        this.#add("type", "not-an-object", `{0} must be ${what}, not ${literal(described(value))}`, advice);
      }
      return { keys: [], items: [] };
    }
    const keys = Object.keys(value);
    return { keys, items: keys.map((key) => this.at(key, () => read(value[key]))) };
  }

  /** Refuse a Map or an object of a class where names belong. */
  #otherNames(value) {
    const kind = kindOf(value);
    if (kind !== "Map" && (kind !== "Object" || isList(value))) return false;
    const shown = kind === "Map" ? "a Map" : "an object of a class";
    const advice = kind === "Map" ? "Object.fromEntries(value)" : "{ ...value }";
    this.#add("type", "not-an-object",
      `{0} is ${shown}, but names must be the keys of a plain object`,
      help(`pass ${advice.replace("value", () => expression(this.#path))}`));
    return true;
  }

  /** Read a list of lists of options, or options by name when `named`. */
  #options(named, value, what, read, nesting, inner) {
    const outer = named
      ? this.named(value, `an object of ${what}`, inner, help(NAMED_JOBS))
      : { items: this.list(value, `${what} or named ${what}`, (item) =>
        this.list(item, "options", read, { nesting })) };
    const rows = named ? outer.items.map(({ items }) => items) : outer.items;
    return {
      text: `[${rows.map((row) => `[${row}]`)}]`,
      // Copies, so a later change of the argument cannot change the answer.
      names: named ? { outer: outer.keys, inner: outer.items.map(({ keys }) => keys) } : null,
    };
  }

  /** `grading`, when given, is the option `positiveGrading`. */
  assignment(capacities, jobs, grading) {
    // With names in one argument, a wrong type of the other is its mistake alone.
    const named = isNamed(capacities) || isNamed(jobs);
    const mixed = named && [["jobs", jobs, "capacities", 'the jobs too, for example {"build": {"fast": {"gpu": 3}}}'],
      ["capacities", capacities, "jobs", 'the capacities too, for example {"gpu": 5}']]
      .find(([, value]) => isList(value));
    if (mixed) {
      const [list, , other, advice] = mixed;
      this.at(list, () => this.#add("type", "mixed-forms", `{0} is a list, but ${other} has names`,
        help(`name ${advice}`)));
      return {};
    }
    const capacity = (value) => this.integer(value, "capacity");
    const resources = this.at("capacities", () => (named
      ? this.named(capacities, "an object of integers", capacity, help('such as {"gpu": 5}'))
      : { items: this.list(capacities, "integers or named integers", capacity,
        { unordered: "pass a list, so that each load belongs to a known capacity" }) }));
    const load = (value) => this.integer(value, "load", named
      ? help("leave out a capacity the option does not use") : {});
    const vector = (option) => `[${this.list(option, "loads", load, { nesting: LOADS })}]`;
    const namedVector = (option) => {
      const { keys, items } = this.named(option, "an object of loads", load, help(NAMED_JOBS));
      const loads = new Map(resources.keys.map((name) => [name, "0"]));
      keys.forEach((name, index) => {
        if (loads.has(name)) loads.set(name, items[index]);
        else this.#unknownResource(name, resources.keys);
      });
      return `[${[...loads.values()]}]`;
    };
    const { text, names } = this.at("jobs", () => this.#options(named, jobs, "jobs", vector, LOADS,
      (job) => this.named(job, "an object of options", namedVector, help(NAMED_JOBS))));
    const weights = grading === undefined ? ""
      : `,"positive_grading":${this.at("positiveGrading", () => this.#weights(grading, named, capacities, resources.keys))}`;
    return {
      document: `{"capacities":[${resources.items}],"jobs":${text}${weights}}`,
      names: names && { ...names, resources: resources.keys },
    };
  }

  /**
   * Read one weight for each capacity, in its order. `named` is the form of the call,
   * and named capacities need a weight for each name. Capacities of neither form have
   * their own mistake, so the weights are then only read.
   */
  #weights(value, named, capacities, resources) {
    const advice = help('name the weights too, for example {"gpu": 1}');
    if (!named) {
      if (!isNamed(value)) return this.integers(value, "integers", "weight");
      if (isList(capacities)) {
        this.#add("type", "mixed-forms", "{0} has names, but capacities is a list",
          help("give a list with one weight for each capacity, in the same order"));
      }
      return "[]";
    }
    if (isList(value)) {
      if (isNamed(capacities)) this.#add("type", "mixed-forms", "{0} is a list, but capacities has names", advice);
      return "[]";
    }
    const weight = (item) => this.integer(item, "weight");
    const { keys, items } = this.named(value, "an object of integers", weight, advice);
    if (!isNamed(capacities)) return "[]";
    const weights = new Map(keys.map((name, index) => [name, items[index]]));
    const unknown = keys.filter((name) => !resources.includes(name));
    for (const name of unknown) {
      this.#add("input", "unknown-resource",
        `{0} has a weight for ${literal(quoted(shorten(name)))}, which is not a capacity`,
        { expected: alternatives(resources), ...didYouMean(nearest(name, resources)) });
    }
    // The guess for an unknown name already explains the weight it leaves out.
    const guessed = new Set(unknown.map((name) => nearest(name, resources)));
    const missing = resources.filter((name) => !weights.has(name));
    if (missing.some((name) => !guessed.has(name))) {
      this.#add("input", "weight-count", `{0} has no weight for ${literal(alternatives(missing))}`,
        { expected: "one weight for each capacity" });
    }
    return `[${resources.map((name) => weights.get(name) ?? "0")}]`;
  }

  #unknownResource(name, names) {
    this.#add("input", "unknown-resource",
      `{0} uses ${literal(quoted(shorten(name)))}, which is not a capacity`,
      { unit: "option", expected: alternatives(names), ...didYouMean(nearest(name, names)) });
  }

  selection(budget, groups) {
    const budgets = this.at("budget", () => this.oneOrMany(budget, "budget"));
    const option = (value) => this.#record(value, "option", {
      cost: (cost) => this.integer(cost, "cost"),
      value: (one) => this.oneOrMany(one, "value"),
    }, "an option names its numbers, such as { cost: 3, value: 5 }");
    const namedGroup = (group) => {
      // An item by itself in place of its options.
      const item = isNamed(group) && ["cost", "value"].every((name) => name in group && !isNamed(group[name]));
      if (item) {
        this.#add("type", "not-an-object",
          "{0} must be an object of options, not a {{ cost, value }} object", help(ONE_OPTION));
        return { keys: [], items: [] };
      }
      const alone = isList(group) && !Array.from(group).every(isObject);
      return this.named(group, "an object of options", option, help(alone ? ONE_OPTION : NAMED_OPTIONS));
    };
    const { text, names } = this.at("groups", () =>
      this.#options(isNamed(groups), groups, "groups", option, GROUPS, namedGroup));
    return { document: `{"budget":${budgets},"groups":${text}}`, several: isList(budget), names };
  }

  /** Read an object whose fields, the keys of `fields`, are all required. */
  #record(value, unit, fields, advice) {
    const names = Object.keys(fields);
    const form = `a { ${names.join(", ")} } object`;
    if (!isObject(value) || isList(value)) {
      this.#add("type", "pair-shape", `{0} must be ${literal(form)}, not ${literal(described(value))}`,
        { unit, ...help(advice) });
      return "null";
    }
    const absent = names.filter((name) => !(name in value));
    for (const name of absent) {
      const other = Object.keys(value).find((key) => !names.includes(key) && nearest(key, absent) === name);
      this.#add("input", "missing-field", `{0} has no ${quoted(name)}`, { unit, expected: form,
        ...(other !== undefined && guess(`did you mean ${quoted(name)} where it has ${quoted(other)}?`)) });
    }
    const present = names.filter((name) => name in value);
    return `{${present.map((name) => `"${name}":${this.at(name, () => fields[name](value[name]))}`)}}`;
  }

  facts(facts, costs) {
    const tuple = (value) => {
      if (isList(value)) return `[${this.list(value, "labels", (label) => this.#label(label))}]`;
      const single = typeof value === "string" || Number.isSafeInteger(value);
      this.#add("type", "not-a-tuple", `{0} must be a tuple of labels, not ${literal(described(value))}`, {
        unit: "tuple",
        ...(single ? help(`write [${JSON.stringify(value)}] for one label`)
          : { expected: 'a list of labels, such as ["home", "mall"]' }),
      });
      return "[]";
    };
    const row = costs
      // The solver says that a row without a cost has the form of `reachable`.
      ? (value) => (isList(value) ? tuple(value) : this.#record(value, "tuple", {
        tuple, cost: (cost) => this.integer(cost, "cost"),
      }, "give each tuple a cost, such as { tuple: [\"home\"], cost: 0 }"))
      // It also says that a row with a cost has the form of `leastCosts`.
      : (value) => (isObject(value) && !isList(value) && "cost" in value ? '{"cost":0}' : tuple(value));
    const { keys, items } = this.at("facts", () =>
      this.named(facts, "an object", (rows) =>
        this.list(rows, "tuples", row, { nesting: costs ? COSTS : TUPLES }),
      { expected: `an object of relations, such as ${costs ? ROAD_COSTS : ROAD_TUPLES}` }));
    return `{${keys.map((name, index) => `${JSON.stringify(name)}:[${items[index]}]`)}}`;
  }

  #label(value) {
    if (typeof value === "string") return JSON.stringify(value);
    if (Number.isSafeInteger(value)) return String(value);
    if (Number.isInteger(value)) {
      this.#rounded(value, "label", "write labels beyond the exact numbers as text");
    } else {
      const [form, advice] = typeof value === "bigint"
        ? ["a number", help("write large labels as text")] : ["an integer", {}];
      this.#add("type", "not-a-label", `{0} must be text or ${form}, not ${literal(described(value))}`,
        { unit: "label", ...advice });
    }
    return "0";
  }

  /** Return the JSON text of an argument that is text. */
  text(name, value) {
    if (typeof value === "string") return JSON.stringify(value);
    this.at(name, () => this.#add("type", "not-a-string", `{0} must be text, not ${literal(described(value))}`));
    return '""';
  }

  /** Read a script, where half a character has a line and a column. */
  script(value) {
    if (typeof value === "string" && value.startsWith("\uFEFF")) {
      this.#add("input", "unexpected-character", "script starts with a byte order mark", {
        place: span(value, 0, 1),
        ...help('leave it out: script.replace("\\uFEFF", "")'),
      });
    } else if (typeof value === "string" && FILE_NAME.test(value.trim())) {
      const name = shorten(JSON.stringify(value.trim()));
      const start = value.search(/\S/);
      this.#add("input", "command-shape", "script is the name of a file, not its text", {
        place: span(value, start, start + value.trim().length), found: name,
        ...help('read the file first, in Node with readFileSync(path, "utf8")'),
      });
    }
    const index = typeof value === "string" ? value.search(/\p{Surrogate}/u) : -1;
    if (index >= 0) {
      const place = span(value, index, index + 1);
      const { line, column } = place;
      this.#add("input", "not-text",
        `script contains half of a surrogate pair at line ${line}, column ${column}`,
        { place });
    }
    return this.text("script", value);
  }

  /** Read the options of a call, each `"boolean"` or `"integer"`. */
  settings(call, options, known) {
    if (options === undefined) return {};
    if (!isNamed(options)) {
      this.at("options", () => this.#otherNames(options) || this.#add("type", "not-an-object",
        `{0} must be an object, not ${literal(described(options))}`));
      return {};
    }
    const names = Object.keys(known);
    for (const name of Object.keys(options).filter((key) => !names.includes(key))) {
      this.#add("type", "unknown-option", `${call} has no option ${quoted(shorten(name))}`,
        didYouMean(nearest(name, names)));
    }
    const given = names.filter((name) => Object.hasOwn(options, name) && options[name] !== undefined);
    return Object.fromEntries(given.map((name) => [name, this.at(name, () => {
      const value = options[name];
      if (known[name] === "integer") return this.#count(value);
      if (known[name] === "weights") return value; // The call reads it with its arguments.
      if (typeof value !== "boolean") {
        this.#add("type", "option-type", `{0} must be true or false, not ${literal(described(value))}`);
      }
      return value;
    })]));
  }

  /** Read a limit. One above 64 bits is never reached, as 2^64 - 1 is not. */
  #count(value) {
    const count = BigInt(this.integer(value, "option", { code: "option-type" }));
    if (count < 0n) this.#add("input", "option-range", `{0} is ${count}, but it must be 0 or more`);
    return count < 2n ** 64n ? count : 2n ** 64n - 1n;
  }
}

const LOADS = "a job is a list of options, and an option a list of loads, such as [[3, 0], [0, 2]]";
const GROUPS = "for items to take or leave, put each in a list of its own: " +
  "[[{ cost: 3, value: 5 }], [{ cost: 4, value: 6 }]]";
const NAMED_JOBS =
  'a job has options, and an option has loads, for example {"build": {"fast": {"gpu": 3}}}';
const ONE_OPTION =
  'for an item to take or leave, give it one option: {"tent": {"take": { cost: 3, value: 5 }}}';
const NAMED_OPTIONS = "name the options too, for example " +
  '{"small": { cost: 3, value: 5 }, "large": { cost: 4, value: 6 }}';
const ROAD_TUPLES = '{ road: [["home", "mall"]] }';
const ROAD_COSTS = '{ road: [{ tuple: ["home", "mall"], cost: 4 }] }';
const TUPLES = `each relation has a list of tuples, such as ${ROAD_TUPLES}`;
const COSTS = `each relation has a list of tuples with costs, such as ${ROAD_COSTS}`;
