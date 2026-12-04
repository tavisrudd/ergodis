// The cheapest escalation route from a phished laptop to each system, as a
// recursive minimum over estimated attacker hours:
//   cost(y) = min over x of cost(x) + step(x, y),  cost(laptop) = 0.
// The graph has cycles (hosts that reach each other), so cutting one step
// must raise costs that the cycle would otherwise keep alive.

export const INFINITY = 4294967295;

export const SYSTEMS = [
  'Phished laptop', 'Email account', 'Team chat', 'VPN', 'Internal wiki', 'CI runner', 'Build cache',
  'Staging host', 'Monitoring', 'Bastion host', 'Deploy key', 'Backup server', 'Admin console', 'Production database',
];
export const START = 0, TARGET = SYSTEMS.length - 1;
const at = name => SYSTEMS.indexOf(name);

// [from, to, hours, how]
export const STEPS = [
  ['Phished laptop', 'Email account', 1, 'session cookie in the browser'],
  ['Phished laptop', 'VPN', 2, 'saved VPN profile'],
  ['Email account', 'Team chat', 1, 'single sign-on'],
  ['Email account', 'Internal wiki', 1, 'single sign-on'],
  ['Team chat', 'Internal wiki', 1, 'links in channels'],
  ['VPN', 'Internal wiki', 1, 'internal network'],
  ['Internal wiki', 'Deploy key', 3, 'key pasted into a runbook'],
  ['VPN', 'CI runner', 4, 'unauthenticated runner API'],
  ['CI runner', 'Build cache', 1, 'cache credentials in the job'],
  ['Build cache', 'CI runner', 2, 'poisoned cache entry'],
  ['CI runner', 'Staging host', 2, 'deploy job'],
  ['Staging host', 'CI runner', 3, 'runner token on the host'],
  ['Staging host', 'Monitoring', 2, 'shared agent password'],
  ['Monitoring', 'Staging host', 3, 'remote command plugin'],
  ['Monitoring', 'Bastion host', 2, 'agent on the bastion'],
  ['Monitoring', 'Backup server', 4, 'agent on the backup server'],
  ['VPN', 'Bastion host', 10, 'password spraying'],
  ['Bastion host', 'Deploy key', 1, 'key in the deploy user home'],
  ['Deploy key', 'Bastion host', 1, 'key accepted on the bastion'],
  ['Bastion host', 'Production database', 2, 'database port open to the bastion'],
  ['Backup server', 'Production database', 3, 'replication credentials'],
  ['CI runner', 'Admin console', 6, 'stored console session'],
  ['Admin console', 'Production database', 1, 'query console'],
].map(([from, to, hours, how]) => ({ from: at(from), to: at(to), hours, how }));
/** The step a visitor can cut: rotating the key in the wiki runbook. */
export const CUT = STEPS.findIndex(s => SYSTEMS[s.from] === 'Internal wiki' && SYSTEMS[s.to] === 'Deploy key');

const variable = name => ({ variable: name });

/** The weighted rule program, with the given step weights (INFINITY = cut). */
export function source(weights = STEPS.map(s => s.hours)) {
  return {
    schema: 'finite-min-plus-rules.v1',
    semiring: 'bounded-min-plus-u32',
    stability: 0,
    domain: SYSTEMS.length,
    relations: [{ name: 'step', arity: 2, input: true }, { name: 'cost', arity: 1, input: false }],
    facts: [
      ...STEPS.map((s, i) => ({ relation: 'step', tuple: [s.from, s.to], cost: weights[i] })),
      { relation: 'cost', tuple: [START], cost: 0 },
    ],
    rules: [{ head: { relation: 'cost', terms: [variable('y')] }, body: [{ relation: 'cost', terms: [variable('x')] }, { relation: 'step', terms: [variable('x'), variable('y')] }] }],
    symmetries: [],
  };
}

/** The `cost` values from a certificate: step slots come first, then cost, then the unit. */
export function costs(certificate) {
  const n = SYSTEMS.length;
  if (certificate.values.length !== n * n + n + 1) throw Error('Unexpected certificate layout');
  return certificate.values.slice(n * n, n * n + n);
}

/** Independent replay: Dijkstra over the same steps. */
export function dijkstra(weights) {
  const n = SYSTEMS.length, dist = new Array(n).fill(INFINITY), done = new Array(n).fill(false);
  dist[START] = 0;
  for (;;) {
    let u = -1;
    for (let v = 0; v < n; v++) if (!done[v] && dist[v] < INFINITY && (u < 0 || dist[v] < dist[u])) u = v;
    if (u < 0) return dist;
    done[u] = true;
    STEPS.forEach((s, i) => { if (s.from === u && weights[i] < INFINITY && dist[u] + weights[i] < dist[s.to]) dist[s.to] = dist[u] + weights[i]; });
  }
}

/** A cheapest route to `target` read from the costs: each step is tight. */
export function cheapestRoute(cost, weights, target, { steps = STEPS, start = START, nodes = SYSTEMS.length } = {}) {
  const path = [target];
  for (let guard = 0; path[0] !== start; guard++) {
    if (guard > nodes) throw Error('No route');
    const y = path[0];
    const i = steps.findIndex((s, k) => s.to === y && weights[k] < INFINITY && cost[s.from] + weights[k] === cost[y]);
    if (i < 0) throw Error(`No tight step into ${SYSTEMS[y]}`);
    path.unshift(steps[i].from);
  }
  return path;
}

/** The page's package Worker: one RecursiveSession, and Evolve proposals. */
export class AccessWorker {
  #worker; #next = 0; #pending = new Map();
  constructor() {
    this.#worker = new Worker(new URL('./access-worker.js', import.meta.url), { type: 'module' });
    this.#worker.onmessage = ({ data }) => {
      const request = this.#pending.get(data.id);
      if (!request) return;
      if (data.progress) { request.progress?.(data.progress); return; }
      this.#pending.delete(data.id);
      if (data.error) request.reject(Error(data.error)); else request.resolve(data.result);
    };
    this.#worker.onerror = event => this.close(Error(event.message || 'Package worker failed'));
  }
  #send(message, progress) {
    const id = ++this.#next;
    return new Promise((resolve, reject) => {
      this.#pending.set(id, { resolve, reject, progress });
      this.#worker.postMessage({ id, ...message });
    });
  }
  create(program, maxUpdates = 1000) { return this.#send({ op: 'create', source: JSON.stringify(program), maxUpdates }); }
  replace(request) { return this.#send({ op: 'replace', request: JSON.stringify(request) }); }
  /** Evolve's next candidates from scored points (`proposeEvolutionJson`). */
  propose(request) { return this.#send({ op: 'propose', request: JSON.stringify(request) }); }
  hardening(progress) { return this.#send({ op: 'hardening-run' }, progress); }
  checkHardening() { return this.#send({ op: 'hardening-check' }); }
  tamperHardening() { return this.#send({ op: 'hardening-tamper' }); }
  close(error = Error('Closed')) {
    this.#worker.terminate();
    for (const request of this.#pending.values()) request.reject(error);
    this.#pending.clear();
  }
}
