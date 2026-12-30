// Every error starts as a report: the data the solver writes for a failure.
// The package's own checks use the same form, so `failure` alone decides the
// class and the text of an error.

/** The solver gave no answer. */
export class ErgodisError extends Error {
  static { this.prototype.name = "ErgodisError"; }

  constructor(message, { diagnostics, omitted, output }) {
    super(message);
    const [{ code, place }] = diagnostics;
    this.diagnostics = diagnostics;
    this.omitted = omitted;
    this.output = output;
    this.code = code;
    this.path = place?.keys ?? null;
    this.line = place?.line ?? null;
    this.column = place?.column ?? null;
  }
}

/** A value has the wrong type. */
export class ErgodisTypeError extends ErgodisError {
  static { this.prototype.name = "ErgodisTypeError"; }
}

/** The input is malformed or contradicts itself. */
export class ErgodisInputError extends ErgodisError {
  static { this.prototype.name = "ErgodisInputError"; }
}

/** The input is valid, but this solver does not handle it. */
export class ErgodisUnsupportedError extends ErgodisError {
  static { this.prototype.name = "ErgodisUnsupportedError"; }
}

/** The run reached a limit, the caller's or one built into the solver. */
export class ErgodisLimitError extends ErgodisError {
  static { this.prototype.name = "ErgodisLimitError"; }

  constructor(message, data) {
    super(message, data);
    this.limit = this.code;
    this.value = data.value;
    this.best = null;
    this.atMost = null;
  }
}

export const CLASSES = {
  input: ErgodisInputError,
  type: ErgodisTypeError,
  unsupported: ErgodisUnsupportedError,
  limit: ErgodisLimitError,
  fault: ErgodisError,
};

/** How this package spells the options and results that a report names. */
const OPTIONS = { max_work: "maxWork", check: "check: false" };

/** Write each hidden character, which could reorder the text, by its code. */
const printable = (text) => text.replace(/(?! )[\p{C}\p{Z}]/gu, (character) =>
  `U+${character.codePointAt(0).toString(16).toUpperCase().padStart(4, "0")}`);

export const quoted = (name) => `"${name.replace(/["\\]/g, "\\$&")}"`;

/** Text from the caller inside a message, whose markers use braces. */
export const literal = (text) => text.replace(/[{}]/g, "$&$&");

/** The start of a text that is too long to quote. */
export function shorten(text) {
  const start = [...text.slice(0, 122)].slice(0, 60).join("");
  return start === text ? text : `${start}...`;
}

/** Names as `"gpu", "cpu" or "disk"`, a few of them when there are many. */
export function alternatives(names) {
  const shown = names.slice(0, names.length > 6 ? 5 : 6).map((name) => quoted(shorten(name)));
  if (names.length > 6) shown.push(`${names.length - 5} others`);
  const last = shown.pop();
  return last === undefined ? null : [shown.join(", "), last].filter(Boolean).join(" or ");
}

/** A path as an expression, such as `jobs["build"][0]`. */
export function expression(keys) {
  if (keys.length === 0) return "the document";
  const [first, ...rest] = keys;
  return first + rest.map((key) => `[${typeof key === "number" ? key : quoted(shorten(key))}]`).join("");
}

function placed(place, rename) {
  if (place === null) return null;
  if (place.path) return { type: "path", keys: rename(place.path) };
  const { source, line, column, end_line: endLine, end_column: endColumn } = place;
  if (source !== "script" && source !== "rules") throw new Error(`unknown source ${source}`);
  return { type: "span", source, line, column, endLine, endColumn };
}

/** Return the public form of one diagnostic of a report, and its text. */
function diagnostic(given, rename) {
  const { code, label, found, expected, option, repeats } = given;
  const spelling = OPTIONS[option] ?? option;
  const spell = (text) => (option ? text.replaceAll("{option}", spelling) : text);
  const place = placed(given.place, rename);
  const related = given.related.map((other) => ({ ...other, place: placed(other.place, rename) }));
  let message = spell(given.message);
  if (place?.type === "path") {
    const places = [place, ...related.map((other) => other.place)].map((at) =>
      (at.keys ? expression(at.keys) : `line ${at.line}, column ${at.column}`));
    message = message.replace(/\{(\d+)\}|\{\{|\}\}/g, (marker, index) =>
      (index === undefined ? marker[0] : places[index] ?? marker));
  }
  message = printable(message);
  const help = given.help && { ...given.help, text: spell(given.help.text) };
  const data = { code, message, place, label, found, expected, related, help };
  if (given.text !== undefined) {
    // With an option, every brace but the marker's is doubled.
    const text = option
      ? given.text.replace(/\{option\}|\{\{|\}\}/g, (marker) => (marker[2] ? spelling : marker[0]))
      : given.text;
    return { data, text: text.replace(/^error(\[.*?\]):/, "$1") };
  }
  const notes = [["found", found], ["expected", expected],
    [help?.certain ? "help" : "guess", help?.text]];
  const lines = notes.filter(([, text]) => text != null)
    .map(([name, text]) => `\n  = ${name}: ${printable(text)}`);
  if (repeats?.count === 1) lines.push(`\n  and 1 more ${repeats.unit} has the same mistake`);
  if (repeats?.count > 1) {
    lines.push(`\n  and ${repeats.count} more ${repeats.units} have the same mistake`);
  }
  return { data, text: `[${code}] ${message}${lines.join("")}` };
}

/** Return the error of a report. `rename` puts the caller's names in a path. */
export function failure({ kind, diagnostics, omitted, value, output }, rename = (path) => path) {
  const shown = diagnostics.map((given) => diagnostic(given, rename));
  const parts = shown.map(({ text }) => text);
  if (omitted > 0) parts.push(`and ${omitted} more mistake${omitted === 1 ? "" : "s"}`);
  const repeated = diagnostics.reduce((sum, { repeats }) => sum + (repeats?.count ?? 0), 0);
  return new CLASSES[kind](parts.join("\n\n"), {
    diagnostics: shown.map(({ data }) => data), omitted: omitted + repeated, value, output,
  });
}

/** One diagnostic in the report's form. */
export const mistake = (code, message, details) => ({
  code, message, place: null, label: null, found: null, expected: null, related: [], help: null,
  ...details,
});

/** Return the error of a report with one diagnostic. */
export const problem = (kind, code, message, details, output = "") =>
  failure({ kind, diagnostics: [mistake(code, message, details)], omitted: 0, value: null, output });

export const help = (text) => ({ help: { text, certain: true, replacement: null } });
export const guess = (text) => ({ help: { text, certain: false, replacement: null } });
export const didYouMean = (name) => (name === undefined ? {} : guess(`did you mean ${quoted(name)}?`));

/**
 * Return the one candidate clearly nearest to `name`, as the solver does for a
 * script: at most one edit for each three letters, where swapping two
 * neighbours is one edit, and no other candidate as near.
 */
export function nearest(name, candidates) {
  const letters = [...name.slice(0, 130)];
  if (letters.length > 64) return undefined;
  const allowed = Math.floor(letters.length / 3);
  const near = candidates.filter((candidate) =>
    Math.abs([...candidate.slice(0, 130)].length - letters.length) <= allowed);
  if (near.length > 4096) return undefined;
  let best, least = allowed + 1, tied = false;
  for (const candidate of near) {
    const edits = distance(letters, [...candidate]);
    if (edits < least) [best, least, tied] = [candidate, edits, false];
    else if (edits === least) tied = true;
  }
  return tied ? undefined : best;
}

function distance(left, right) {
  const rows = [Array.from({ length: right.length + 1 }, (_, j) => j)];
  for (let i = 1; i <= left.length; i++) {
    rows.push([i]);
    for (let j = 1; j <= right.length; j++) {
      const change = left[i - 1] === right[j - 1] ? 0 : 1;
      const swapped = i > 1 && j > 1 && left[i - 1] === right[j - 2] && left[i - 2] === right[j - 1];
      rows[i].push(Math.min(rows[i - 1][j] + 1, rows[i][j - 1] + 1, rows[i - 1][j - 1] + change,
        swapped ? rows[i - 2][j - 2] + 1 : Infinity));
    }
  }
  return rows[left.length][right.length];
}
