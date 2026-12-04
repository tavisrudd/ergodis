// Client for the public Datalog provider module, which runs in a disposable
// module Worker (datalog-worker.js). Shared by every page that evaluates a
// Datalog program, checks its derivation certificate with the independent
// checker and replays the verification record.

/** Disposable module Worker holding one Datalog provider instance. */
export class DatalogClient {
  #worker; #next = 0; #pending = new Map();
  constructor() {
    this.#worker = new Worker(new URL('./datalog-worker.js', import.meta.url), { type: 'module' });
    this.#worker.onmessage = ({ data }) => {
      const request = this.#pending.get(data.id);
      if (!request) return;
      if (data.progress) { request.progress?.(data.progress); return; }
      this.#pending.delete(data.id);
      if (data.error) request.reject(Error(data.error)); else request.resolve(data.result);
    };
    this.#worker.onerror = event => this.close(Error(event.message || 'Datalog worker failed'));
  }
  #send(message, transfer = [], progress) {
    const id = ++this.#next;
    return new Promise((resolve, reject) => {
      this.#pending.set(id, { resolve, reject, progress });
      this.#worker.postMessage({ id, ...message }, transfer);
    });
  }
  /**
   * Generate a page's input in the worker: `fn(...args, progress)` from the
   * model module at `module` (resolved against this file). The worker keeps
   * the result for `evaluate({ build })`, and resolves to `{ dataset,
   * generateMs }`, or without the dataset when `reply` is false.
   */
  generate({ module, fn, args = [], reply = true }, progress) {
    return this.#send({ op: 'generate', request: { module, fn, args, reply } }, [], progress);
  }
  /**
   * Prepare and evaluate one program; resolves to timings, summary and the
   * certificate, whose `rules`, `premises` and `tuples` are Uint32Array
   * columns. The request is one of:
   * - `{ max_rows, program }`, which reaches the module as a prepared source
   *   unless `form` is `'wire'`, which sends the JSON program. A prepared
   *   source numbers facts relation by relation in declaration order, each
   *   relation's tuples ascending, so `program.facts` must already be in that
   *   order (see `canonicalFacts`) for certificate premises to index it; the
   *   worker refuses any other order;
   * - a prepared source `{ max_rows, domain, relations, rules, facts }` whose
   *   `facts` are one flat Uint32Array per relation, which is transferred;
   * - `{ build: { module, fn, args } }`: the worker calls
   *   `fn(dataset, ...args)` on the last generated dataset for the source.
   */
  evaluate(request, { form = 'prepared' } = {}) {
    if (request.build) return this.#send({ op: 'evaluate', source: request });
    if (form === 'wire') return this.#send({ op: 'evaluate', request: JSON.stringify(request) });
    const source = request.program ? preparedSource(request) : request;
    return this.#send({ op: 'evaluate', source }, source.facts.map(column => column.buffer));
  }
  /**
   * Check the last certificate with the independent checker and replay its
   * record, or with `omitted` check a copy that leaves out that derivation.
   * With `replay: false` the record is not replayed.
   */
  check({ omitted, replay = true } = {}) { return this.#send({ op: 'check', request: { omitted, replay } }); }
  /** Retain canonical source and certificate bytes for independent offline checks. */
  evidence() { return this.#send({ op: 'evidence' }); }
  /** Produce and independently check a bounded unit-cost deletion repair. */
  checkedRepair(source, policy) {
    return this.#send({ op: 'checked-repair', source, policy });
  }
  close(error = Error('Closed')) {
    this.#worker.terminate();
    for (const request of this.#pending.values()) request.reject(error);
    this.#pending.clear();
  }
}

const compareTuples = (a, b) => {
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return a[i] - b[i];
  return 0;
};

/**
 * A copy of `program` whose facts are in the order a prepared source numbers
 * them: relation by relation in declaration order, each relation's tuples
 * ascending and distinct. Certificate premises then index `program.facts`
 * whichever form the program reaches the module in.
 */
export function canonicalFacts(program) {
  const order = new Map(program.relations.map((relation, index) => [relation.name, index]));
  const facts = program.facts.slice().sort((a, b) => order.get(a.relation) - order.get(b.relation) || compareTuples(a.tuple, b.tuple));
  return { ...program, facts: facts.filter((fact, i) => i === 0 || fact.relation !== facts[i - 1].relation || compareTuples(fact.tuple, facts[i - 1].tuple) !== 0) };
}

/**
 * The prepared source of a request: the program's declarations and rules,
 * and each relation's fact tuples as one flat column, in `program.facts`
 * order. The worker writes the canonical encoding from it.
 */
function preparedSource({ max_rows, program }) {
  const index = new Map(program.relations.map((relation, i) => [relation.name, i]));
  const counts = new Uint32Array(program.relations.length);
  for (const fact of program.facts) {
    const r = index.get(fact.relation);
    if (fact.cost !== 1) throw Error('A prepared source holds only present facts');
    if (r === undefined || fact.tuple.length !== program.relations[r].arity) throw Error(`Fact ${fact.relation}(${fact.tuple}) does not match a declared relation`);
    counts[r]++;
  }
  const facts = program.relations.map((relation, i) => new Uint32Array(counts[i] * relation.arity));
  const at = new Uint32Array(program.relations.length);
  for (const fact of program.facts) {
    const r = index.get(fact.relation);
    facts[r].set(fact.tuple, at[r]);
    at[r] += fact.tuple.length;
  }
  return { max_rows, domain: program.domain, relations: program.relations, rules: program.rules, facts };
}

const SOURCE_FORMS = {
  'finite-boolean-prepared-rules.v1': 'Prepared binary encoding',
  'finite-boolean-datalog-rules.v1': 'JSON program',
};

/**
 * HTML naming the form a verification record says the checker re-admitted
 * the source in, and the bytes the module received.
 */
export function sourceForm(record, bytes) {
  const size = bytes < 1024 ? `${bytes} bytes` : `${Math.round(bytes / 1024).toLocaleString('en-US')} KiB`;
  return `${SOURCE_FORMS[record.source_schema] ?? 'Source'}, ${size} · <code>${record.source_schema}</code>`;
}

/**
 * Walk a derivation certificate of `program`. Each derivation names its rule,
 * one premise per body atom (never fewer than two slots) and its head tuple.
 * A premise reference is `0` for an unused slot, `1..fact_count` for program
 * fact `reference - 1`, and `fact_count + 1 + j` for derivation `j`.
 */
export function derivations(program, certificate) {
  const { rules, premises, tuples, fact_count: facts } = certificate;
  const list = [];
  let p = 0, t = 0;
  for (let i = 0; i < rules.length; i++) {
    const rule = program.rules[rules[i]];
    if (!rule) throw Error('Unexpected certificate rule');
    const stride = Math.max(2, rule.body.length), arity = rule.head.terms.length;
    list.push({ rule: rules[i], relation: rule.head.relation, premises: premises.slice(p, p + rule.body.length), tuple: tuples.slice(t, t + arity), p, t });
    p += stride; t += arity;
  }
  if (p !== premises.length || t !== tuples.length) throw Error('Unexpected certificate shape');
  return { facts, list };
}

/** Hexadecimal text for a source, certificate or digest identity. */
export const hex = id => typeof id === 'string' ? id : Array.from(id, b => b.toString(16).padStart(2, '0')).join('');
