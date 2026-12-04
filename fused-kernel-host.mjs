// Host for an emitted fleet kernel. It owns the kernel's single memory, writes
// one query, runs it and reads the result block and witness. The host never
// interprets reductions; the kernel bytes carry them.
export const STATUS = Object.freeze(['complete', 'excluded', 'out-of-domain', 'workspace-budget']);

export async function instantiateKernel(bytes, manifest) {
 const memory = new WebAssembly.Memory({initial: manifest.memory_pages});
 const started = performance.now();
 const module = await WebAssembly.compile(bytes);
 const compiled = performance.now();
 const instance = await WebAssembly.instantiate(module, {env: {memory}});
 const instantiated = performance.now();
 const {query, result, witness} = manifest.layout;
 const dims = manifest.query_schema.capacities.dimension;
 const view = () => new DataView(memory.buffer);
 function run(capacities, target) {
  if (!Array.isArray(capacities) || capacities.length !== dims || capacities.some(c => !Number.isInteger(c) || c < 0 || c > 0xffffffff) || !Number.isInteger(target) || target < 0 || target > 0xffffffff) throw Error('Invalid unsigned kernel query');
  const v = view();
  capacities.forEach((c, r) => v.setUint32(query + 4 * r, c, true));
  v.setUint32(query + 32, target, true);
  const code = instance.exports.run();
  const status = STATUS[code];
  if (status === undefined) throw Error(`Unknown kernel status ${code}`);
  if (status === 'out-of-domain' || status === 'workspace-budget') return {status};
  const out = view();
  const rule = out.getUint32(result + 12, true);
  const answer = {status, scheduled: out.getUint32(result + 4, true), upper: out.getUint32(result + 8, true), rule: rule === 0xffffffff ? null : rule, trials: out.getBigUint64(result + 16, true).toString()};
  if (status === 'complete') {
   const count = instance.exports.witness();
   const w = view(), pairs = [];
   for (let k = count - 1; k >= 0; k--) pairs.push([w.getUint32(witness + 8 * k, true), w.getUint32(witness + 8 * k + 4, true)]);
   answer.witness = pairs;
  }
  return answer;
 }
 return {run, timings: {compile_ms: compiled - started, instantiate_ms: instantiated - compiled}};
}
