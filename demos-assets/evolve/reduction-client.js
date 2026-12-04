// Client for the private reduction WebAssembly module: Ergodis's own Rust
// (the reduction library, the core Datalog evaluator and the core derivation
// checker) compiled for the browser. The page only moves bytes and reads
// clocks; every proposal, check, evaluation, expansion and verification runs
// in the module.

export const OP = {
  load: 0, evaluate: 1, check: 2, discoverEntities: 3, admitEquivalent: 4,
  discoverSymmetry: 5, admitSymmetry: 6, evaluateReduced: 7, expand: 8, forge: 9,
};
export const KIND = {equivalent: 0, symmetric: 1, unreduced: 2};

const INPUTS = ['in_group', 'subgroup', 'role_of', 'user_role', 'grants'];

/** The access audit's prepared facts as the module's load input. */
export function encodeAccess(source) {
  const columns = INPUTS.map(name => source.facts[source.relations.findIndex(r => r.name === name)]);
  const words = 2 + columns.reduce((n, c) => n + 1 + c.length, 0);
  const out = new Uint32Array(words);
  out[0] = source.domain; out[1] = source.max_rows;
  let at = 2;
  for (const column of columns) { out[at++] = column.length / 2; out.set(column, at); at += column.length; }
  return new Uint8Array(out.buffer);
}

/** Instantiate the module from its bytes; `call(op, bytes)` returns the parsed
 * JSON result and the call's measured milliseconds, or throws its message. */
export async function openReduction(bytes) {
  const {instance} = await WebAssembly.instantiate(bytes, {});
  const x = instance.exports;
  const decoder = new TextDecoder();
  const call = (op, input = new Uint8Array(0)) => {
    const at = x.reduction_input(input.length);
    new Uint8Array(x.memory.buffer, at, input.length).set(input);
    const started = performance.now();
    const status = x.reduction_call(op, input.length);
    const ms = performance.now() - started;
    const text = decoder.decode(new Uint8Array(x.memory.buffer, x.reduction_output(), x.reduction_output_len()));
    if (status !== 0) throw Error(text);
    return {result: JSON.parse(text), ms};
  };
  return {call};
}

export const kindByte = kind => Uint8Array.of(KIND[kind]);
export function forgeInput(kind, representative, member) {
  const out = new Uint8Array(12);
  out[0] = KIND[kind];
  const view = new DataView(out.buffer);
  view.setUint32(4, representative, true); view.setUint32(8, member, true);
  return out;
}
