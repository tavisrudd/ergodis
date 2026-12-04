// Runs the public Datalog provider module through the generic module host.
// One provider instance evaluates one program at a time; the instance is
// replaced before its bounded handle table runs out. The worker can also
// generate a page's synthetic input and build the prepared source from it, so
// large inputs never pass through the page's main thread, and it hands
// certificates back as typed columns rather than JSON arrays.
import { ModuleProvider } from './module-host.js';
import { preparedRequest, SOURCE_OFFSET } from './datalog-source.js';
export { preparedRequest } from './datalog-source.js';

const PREPARE = 1, WORKSPACE = 2, EXECUTE = 3, RELEASE = 4;
// The host's largest I/O buffer: a derivation certificate may be up to the
// module's JSON certificate limit, just under this.
const CAPACITY = 32 << 20;
const DERIVATION = 'finite-boolean-derivation-certificate.v1';
const encoder = new TextEncoder(), decoder = new TextDecoder('utf-8', { fatal: true });

let module, provider, handlesUsed = 0, current;

async function loadModule() {
  if (module) return module;
  const base = new URL('./datalog-module/', import.meta.url);
  const manifestResponse = await fetch(new URL('manifest.json', base));
  if (!manifestResponse.ok) throw Error('The Datalog module is not built; run nix run .#wasm-build');
  const manifest = await manifestResponse.json();
  const bytes = await (await fetch(new URL(manifest.artifact, base))).arrayBuffer();
  module = { manifest, bytes };
  return module;
}

async function freshProvider() {
  if (provider && handlesUsed + 2 <= 32) return provider;
  provider?.close();
  const { manifest, bytes } = await loadModule();
  provider = await ModuleProvider.load(manifest, bytes, CAPACITY);
  handlesUsed = 0;
  return provider;
}

const selector = name => {
  const readout = provider.descriptor.execution_contract.readouts.find(row => row.name === name);
  if (!readout) throw Error(`The module has no ${name} readout`);
  return readout.id;
};

function refusal() {
  const input = new Uint8Array(4);
  new DataView(input.buffer).setUint32(0, selector('last-refusal'), true);
  const { status, output } = provider.call(EXECUTE, 0n, input, 4096);
  return status ? null : JSON.parse(decoder.decode(output)).refusal;
}

function call(operation, handle, body, capacity = CAPACITY) {
  const result = provider.call(operation, handle, body, capacity);
  if (result.status) {
    const detail = refusal();
    throw Object.assign(Error(`Module refused with status ${result.status}${detail ? `: ${JSON.stringify(detail.refusal)}` : ''}`), { detail });
  }
  return result.output;
}

function execute(handle, name, body = '') {
  const bytes = typeof body === 'string' ? encoder.encode(body) : body, input = new Uint8Array(4 + bytes.length);
  new DataView(input.buffer).setUint32(0, selector(name), true);
  input.set(bytes, 4);
  return call(EXECUTE, handle, input);
}


const handleOf = output => new DataView(output.buffer, output.byteOffset, 8).getBigUint64(0, true);

function release() {
  if (!current) return;
  provider.call(RELEASE, current.workspace, new Uint8Array(), 0);
  provider.call(RELEASE, current.plan, new Uint8Array(), 0);
  current = undefined;
}

const COLUMNS = ['rules', 'premises', 'tuples'];
const OPEN = 0x5b, CLOSE = 0x5d, COMMA = 0x2c, ZERO = 0x30;

function find(bytes, pattern, from = 0) {
  outer: for (let i = from; i + pattern.length <= bytes.length; i++) {
    for (let k = 0; k < pattern.length; k++) if (bytes[i + k] !== pattern[k]) continue outer;
    return i;
  }
  return -1;
}

/** The byte ranges of the certificate's integer columns, inside their brackets. */
function columnRanges(bytes) {
  return COLUMNS.map(name => {
    const key = encoder.encode(`"${name}":[`), at = find(bytes, key);
    if (at < 0) throw Error(`The certificate has no ${name} column`);
    const start = at + key.length, end = bytes.indexOf(CLOSE, start);
    return { name, start, end };
  });
}

function parseColumn(bytes, start, end) {
  let n = start === end ? 0 : 1;
  for (let i = start; i < end; i++) if (bytes[i] === COMMA) n++;
  const column = new Uint32Array(n);
  let value = 0, k = 0;
  for (let i = start; i < end; i++) {
    const c = bytes[i];
    if (c === COMMA) { column[k++] = value; value = 0; } else value = value * 10 + (c - ZERO);
  }
  if (n) column[k] = value;
  return column;
}

/**
 * A derivation certificate as a small object whose `rules`, `premises` and
 * `tuples` are Uint32Array columns, read straight from the module's JSON.
 */
function readCertificate(bytes) {
  const ranges = columnRanges(bytes), parts = [];
  let at = 0;
  for (const { start, end } of ranges) { parts.push(decoder.decode(bytes.subarray(at, start))); at = end; }
  parts.push(decoder.decode(bytes.subarray(at)));
  const certificate = JSON.parse(parts.join(''));
  for (const { name, start, end } of ranges) certificate[name] = parseColumn(bytes, start, end);
  return certificate;
}

/** The JSON bytes of `bytes` with its integer columns replaced by `columns`. */
function writeCertificate(bytes, columns) {
  const ranges = columnRanges(bytes);
  let size = bytes.length;
  for (const { name, start, end } of ranges) { size -= end - start; size += columns[name].length * 11; }
  const out = new Uint8Array(size), digits = new Uint8Array(10);
  let at = 0, from = 0;
  for (const { name, start, end } of ranges) {
    out.set(bytes.subarray(from, start), at); at += start - from; from = end;
    const column = columns[name];
    for (let i = 0; i < column.length; i++) {
      if (i) out[at++] = COMMA;
      let value = column[i], n = 0;
      do { digits[n++] = ZERO + value % 10; value = Math.floor(value / 10); } while (value);
      while (n) out[at++] = digits[--n];
    }
  }
  out.set(bytes.subarray(from), at); at += bytes.length - from;
  return out.subarray(0, at);
}

/**
 * The certificate without derivation `index`. Later premise references are
 * renumbered, so the copy is well formed; it is wrong only in leaving that
 * tuple out. The omitted derivation must not be a premise.
 */
function omit(certificate, bodies, arities, index) {
  const { rules, premises, tuples, fact_count: facts } = certificate;
  if (!(index >= 0 && index < rules.length)) throw Error('No such derivation');
  const removed = facts + 1 + index;
  let p = 0, t = 0, p0 = 0, t0 = 0, stride0 = 0, arity0 = 0;
  for (let i = 0; i < rules.length; i++) {
    const stride = Math.max(2, bodies[rules[i]]), arity = arities[rules[i]];
    if (i === index) { p0 = p; t0 = t; stride0 = stride; arity0 = arity; }
    p += stride; t += arity;
  }
  const out = {
    rules: new Uint32Array(rules.length - 1),
    premises: new Uint32Array(premises.length - stride0),
    tuples: new Uint32Array(tuples.length - arity0),
  };
  out.rules.set(rules.subarray(0, index)); out.rules.set(rules.subarray(index + 1), index);
  out.tuples.set(tuples.subarray(0, t0)); out.tuples.set(tuples.subarray(t0 + arity0), t0);
  for (let i = 0, k = 0; i < premises.length; i++) {
    if (i >= p0 && i < p0 + stride0) continue;
    const ref = premises[i];
    if (ref === removed) throw Error('The omitted derivation is a premise');
    out.premises[k++] = ref > removed ? ref - 1 : ref;
  }
  return out;
}

const cached = new Map();
async function model(url) {
  if (!cached.has(url)) cached.set(url, await import(new URL(url, import.meta.url)));
  return cached.get(url);
}
let dataset;

/**
 * Generate a page's input with `fn(...args, progress)` from the model module
 * at `url` and keep it for later prepared sources. Resolves to the dataset
 * itself, or with `reply: false` to nothing.
 */
async function generate({ module: url, fn, args = [], reply = true }, progress) {
  const started = performance.now();
  dataset = undefined;
  dataset = (await model(url))[fn](...args, fraction => progress({ stage: 'generate', fraction }));
  return { dataset: reply ? dataset : undefined, generateMs: performance.now() - started };
}

/** Prepare and evaluate a prepared source, a source built from the dataset, or a JSON request string. */
async function evaluate(source) {
  let started = performance.now();
  const firstLoad = !provider;
  if (provider) release();
  await freshProvider();
  const moduleMs = performance.now() - started;
  started = performance.now();
  if (source?.build) {
    if (!dataset) throw Error('Nothing has been generated');
    source = (await model(source.build.module))[source.build.fn](dataset, ...(source.build.args ?? []));
  }
  const buildMs = performance.now() - started;
  started = performance.now();
  const wire = typeof source === 'string';
  const rules = wire ? JSON.parse(source).program.rules : source.rules;
  const input = wire ? encoder.encode(source) : preparedRequest(source);
  const encodeMs = performance.now() - started;
  started = performance.now();
  const plan = handleOf(call(PREPARE, 0n, input, 8));
  const workspace = handleOf(call(WORKSPACE, plan, new Uint8Array(), 8));
  handlesUsed += 2;
  current = { source: wire ? null : input.slice(SOURCE_OFFSET), plan, workspace, bodies: rules.map(rule => rule.body.length), arities: rules.map(rule => rule.head.terms.length) };
  const prepareMs = performance.now() - started;
  started = performance.now();
  const summary = JSON.parse(decoder.decode(execute(workspace, 'evaluate-summary')));
  const evaluateMs = performance.now() - started;
  started = performance.now();
  const bytes = execute(workspace, 'derivation-certificate');
  const certificate = readCertificate(bytes);
  const certificateMs = performance.now() - started;
  current.bytes = bytes;
  current.certificate = certificate;
  const copy = { ...certificate, rules: certificate.rules.slice(), premises: certificate.premises.slice(), tuples: certificate.tuples.slice() };
  return {
    value: { summary, certificate: copy, certificateBytes: bytes.length, sourceForm: wire ? 'wire' : 'prepared', sourceBytes: input.length, firstLoad, moduleMs, buildMs, encodeMs, prepareMs, loadMs: encodeMs + prepareMs, evaluateMs, certificateMs },
    transfer: COLUMNS.map(name => copy[name].buffer),
  };
}

function envelope(prefix, body, suffix) {
  const head = encoder.encode(prefix), tail = encoder.encode(suffix), out = new Uint8Array(head.length + body.length + tail.length);
  out.set(head); out.set(body, head.length); out.set(tail, head.length + body.length);
  return out;
}

/**
 * Check the last certificate, or with `omitted` a copy that leaves out that
 * derivation, then replay the verification record unless `replay` is false.
 */
function check({ omitted, replay = true } = {}) {
  if (!current) throw Error('Nothing has been evaluated');
  let started = performance.now();
  const bytes = omitted === undefined ? current.bytes : writeCertificate(current.bytes, omit(current.certificate, current.bodies, current.arities, omitted));
  const forgeMs = performance.now() - started;
  started = performance.now();
  let record;
  try {
    record = JSON.parse(decoder.decode(execute(current.plan, 'check-certificate', envelope(`{"format":"${DERIVATION}","certificate":`, bytes, '}'))));
  } catch (error) {
    if (!error.detail) throw error;
    return { accepted: false, refusal: error.detail.refusal, checkMs: performance.now() - started, forgeMs };
  }
  const checkMs = performance.now() - started;
  if (!replay) return { accepted: true, record, checkMs, forgeMs };
  const replayStarted = performance.now();
  const replayed = JSON.parse(decoder.decode(execute(current.plan, 'replay-record', envelope(`{"format":"${DERIVATION}","record":${JSON.stringify(record)},"certificate":`, bytes, '}'))));
  return { accepted: true, record, confirmed: replayed.confirmed === true, checkMs, replayMs: performance.now() - replayStarted, forgeMs };
}

async function checkedRepair(source, policy) {
  release();
  await freshProvider();
  const plan = handleOf(call(PREPARE, 0n, preparedRequest(source), 8));
  handlesUsed++;
  try {
    return JSON.parse(decoder.decode(execute(plan, 'checked-repair', JSON.stringify(policy))));
  } finally { call(RELEASE, plan, new Uint8Array(), 0); }
}

self.onmessage = async ({ data }) => {
  const progress = value => self.postMessage({ id: data.id, progress: value });
  try {
    let result, transfer = [];
    if (data.op === 'generate') result = await generate(data.request, progress);
    else if (data.op === 'evaluate') ({ value: result, transfer } = await evaluate(data.source ?? data.request));
    else if (data.op === 'check') result = check(data.request ?? {});
    else if (data.op === 'evidence') {
      if (!current?.source || !current.bytes) throw Error('No prepared evidence is held');
      result = { source: current.source.slice(), model: current.bytes.slice() };
      transfer = [result.source.buffer, result.model.buffer];
    }
    else if (data.op === 'checked-repair') result = await checkedRepair(data.source, data.policy);
    else throw Error(`Unknown operation ${data.op}`);
    self.postMessage({ id: data.id, result }, transfer);
  } catch (error) { self.postMessage({ id: data.id, error: String(error.message ?? error) }); }
};
