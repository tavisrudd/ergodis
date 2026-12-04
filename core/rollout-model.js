// The rollout of a fix for some teams' packages in the blast-radius registry.
// Each team builds a framework, the libraries built on it and the services it
// deploys from source. The certified affected set decides which of them must
// be rebuilt; each affected package is rebuilt after every affected package of
// its team's that it depends on, directly or through other packages, and each
// affected service is redeployed after its rebuild. Every task takes one
// round; a rebuild uses a build runner and a redeploy a deploy slot. The
// precedence schedule surface in WASM plans every runner and slot budget on a
// grid, and this module replays each plan it returns and recomputes the lower
// bound it reports.
import { LAYERS } from './blast-model.js';

/** The first team's framework rank among frameworks by direct dependents, and each team's library and service counts; each further team builds on the next framework by rank. */
export const TEAM = { frameworkRank: 40, libraries: 6, services: 18 };
/** Team and per-team service counts the page offers, and the defaults. */
export const TEAM_STEPS = [1, 2, 3];
export const DEFAULT_TEAMS = 1;
export const SERVICE_STEPS = [2, 4, 6, 8, 10, 12, 14, 16, 18];
export const DEFAULT_SERVICES = 6;
/** Build runners and deploy slots per round, from one to these maxima. */
export const MAXIMA = [4, 4];
/** Finished-task sets the search may keep; past it each budget keeps its list schedule and lower bound. */
export const STATE_CAPACITY = 1 << 19;
/** The most tasks the exact search takes; a larger rollout gets list schedules and lower bounds only. */
export const SEARCH_TASKS = 63;

const SERVICE_LAYER = LAYERS.length - 1;

/** Forward adjacency in compressed rows: the dependencies of `p` are `edges[2k + 1]` for k in `offset[p] .. offset[p + 1]`. */
export function forward(total, edges) {
  const offset = new Uint32Array(total + 1);
  for (let i = 0; i < edges.length; i += 2) offset[edges[i] + 1]++;
  for (let p = 0; p < total; p++) offset[p + 1] += offset[p];
  return offset;
}

/**
 * A team's packages: the framework of the given rank, its most depended-on
 * dependents among libraries, and the services that depend on those, in id
 * order. Ties keep id order.
 */
export function team(registry, reverse, rank = TEAM.frameworkRank) {
  const fanIn = id => reverse.offset[id + 1] - reverse.offset[id];
  const inLayer = (id, layer) => id >= registry.starts[layer] && id < registry.starts[layer] + registry.counts[layer];
  const dependentsOf = id => Array.from(reverse.list.subarray(reverse.offset[id], reverse.offset[id + 1]));
  const frameworks = [];
  for (let id = registry.starts[2]; id < registry.starts[2] + registry.counts[2]; id++) frameworks.push(id);
  const framework = frameworks.sort((a, b) => fanIn(b) - fanIn(a))[rank - 1];
  const libraries = dependentsOf(framework).filter(id => inLayer(id, 3)).sort((a, b) => fanIn(b) - fanIn(a) || a - b).slice(0, TEAM.libraries);
  const services = [...new Set(libraries.flatMap(dependentsOf))].filter(id => inLayer(id, SERVICE_LAYER)).sort((a, b) => a - b).slice(0, TEAM.services);
  return { framework, libraries, services };
}

/** The first `count` teams, each on the next framework by rank. */
export const teams = (registry, reverse, count) => Array.from({ length: count }, (_, k) => team(registry, reverse, TEAM.frameworkRank + k));

/**
 * The rollout tasks for the first `serviceCount` services of each team, given
 * `affected(id)` from the certified set, one team after another. Each task
 * lists its predecessors as task indices.
 */
export function rollouts(registry, offset, teamList, serviceCount, affected) {
  const all = { owned: [], tasks: [], safe: [] };
  for (const members of teamList) {
    const { owned, tasks, safe } = rollout(registry, offset, members, serviceCount, affected);
    const base = all.tasks.length;
    all.owned.push(...owned);
    all.safe.push(...safe);
    all.tasks.push(...tasks.map(t => ({ ...t, predecessors: t.predecessors.map(p => p + base) })));
  }
  return all;
}

/**
 * The rollout tasks for the first `serviceCount` services of one team.
 * Rebuilds come first, in the team's order, then redeploys.
 */
export function rollout(registry, offset, members, serviceCount, affected) {
  const owned = [members.framework, ...members.libraries, ...members.services.slice(0, serviceCount)];
  const rebuilt = owned.filter(affected), index = new Map(rebuilt.map((id, i) => [id, i]));
  const tasks = rebuilt.map(id => ({ kind: 'rebuild', id, predecessors: [] }));
  // Every package on a dependency path to an affected package is affected,
  // so the search follows affected packages only.
  const seen = new Uint32Array(registry.total);
  rebuilt.forEach((start, i) => {
    const mark = i + 1, stack = [start];
    seen[start] = mark;
    while (stack.length) {
      const p = stack.pop();
      for (let k = offset[p]; k < offset[p + 1]; k++) {
        const q = registry.edges[2 * k + 1];
        if (seen[q] === mark || !affected(q)) continue;
        seen[q] = mark;
        stack.push(q);
        if (index.has(q)) tasks[i].predecessors.push(index.get(q));
      }
    }
    tasks[i].predecessors.sort((a, b) => a - b);
  });
  rebuilt.forEach((id, i) => { if (id >= registry.starts[SERVICE_LAYER]) tasks.push({ kind: 'deploy', id, predecessors: [i] }); });
  return { owned, tasks, safe: owned.filter(id => !affected(id)) };
}

/** The surface request for the WASM kernel. */
export const surfaceInput = tasks => ({
  predecessors: tasks.map(t => t.predecessors),
  loads: tasks.map(t => t.kind === 'rebuild' ? [1, 0] : [0, 1]),
  maxima: MAXIMA,
  state_capacity: STATE_CAPACITY,
});

/** Every budget on the grid, runners fastest: the order the kernel numbers cells in. */
export function budgets() {
  const cells = [];
  for (let slots = 1; slots <= MAXIMA[1]; slots++) for (let runners = 1; runners <= MAXIMA[0]; runners++) cells.push([runners, slots]);
  return cells;
}

/** The direct predecessors of each task: its predecessors that no other predecessor follows. */
export function direct(tasks) {
  const closure = tasks.map(t => new Set(t.predecessors));
  return tasks.map(t => t.predecessors.filter(p => !t.predecessors.some(q => q !== p && closure[q].has(p))));
}

/**
 * Independent replay of a plan: every task runs exactly once, after all its
 * predecessors, and no round uses more runners or deploy slots than the
 * budget. Returns the problem found, or null when the plan is valid.
 */
export function replay(tasks, [runners, slots], rounds) {
  const finished = new Int32Array(tasks.length).fill(-1);
  for (let r = 0; r < rounds.length; r++) {
    let builds = 0, deploys = 0;
    if (!rounds[r].length) return `round ${r + 1} is empty`;
    for (const t of rounds[r]) {
      if (!(t >= 0 && t < tasks.length)) return `round ${r + 1} names an unknown task`;
      if (finished[t] >= 0) return `a task runs twice`;
      for (const p of tasks[t].predecessors) if (finished[p] < 0 || finished[p] >= r) return `a task runs before one it depends on`;
      finished[t] = r;
      if (tasks[t].kind === 'rebuild') builds++; else deploys++;
    }
    if (builds > runners || deploys > slots) return `round ${r + 1} is over budget`;
  }
  return finished.includes(-1) ? 'a task never runs' : null;
}

const plural = (n, word) => `${n} ${word}${n === 1 ? '' : 's'}`;

/**
 * The lower bound on the rounds under a budget that the kernel reports, with
 * its reason. A task with `a` tasks on a chain before it cannot run in the
 * first `a` rounds, and one with `b - 1` tasks on a chain after it leaves
 * `b - 1` rounds after its own, so the tasks of one kind with at least those
 * share the rounds between: `a + b - 1` plus their count spread over the
 * budget. The longest chain is a bound too.
 */
export function lowerBound(tasks, [runners, slots]) {
  const n = tasks.length, after = tasks.map(() => []);
  tasks.forEach((t, i) => t.predecessors.forEach(p => after[p].push(i)));
  const waiting = tasks.map(t => t.predecessors.length), order = [];
  for (let i = 0; i < n; i++) if (!waiting[i]) order.push(i);
  for (let k = 0; k < order.length; k++) for (const s of after[order[k]]) if (--waiting[s] === 0) order.push(s);
  const head = new Int32Array(n), tail = new Int32Array(n).fill(1);
  for (const i of order) for (const p of tasks[i].predecessors) head[i] = Math.max(head[i], head[p] + 1);
  for (const i of order.reverse()) for (const s of after[i]) tail[i] = Math.max(tail[i], tail[s] + 1);
  let best = [0, 'there is nothing to roll out'];
  for (let i = 0; i < n; i++) if (head[i] + tail[i] > best[0]) best = [head[i] + tail[i], 'the longest chain of tasks that must run one after another'];
  const deepest = Math.max(0, ...head), longest = Math.max(0, ...tail);
  for (const [kind, capacity, task, resource] of [['rebuild', runners, 'rebuild', 'runner'], ['deploy', slots, 'redeploy', 'deploy slot']]) {
    for (let a = 0; a <= deepest; a++) for (let b = 1; b <= longest; b++) {
      let count = 0;
      for (let i = 0; i < n; i++) if (tasks[i].kind === kind && head[i] >= a && tail[i] >= b) count++;
      const value = a + b - 1 + Math.ceil(count / capacity);
      if (count && value > best[0]) best = [value, `${plural(count, task)} on ${plural(capacity, resource)}${a ? `, none of which can run before round ${a + 1}` : ''}${b > 1 ? `${a ? ',' : ''} and each followed by at least ${plural(b - 1, 'more round')}` : ''}`];
    }
  }
  return best;
}

/** Plans every budget in a disposable module Worker; a newer request stops an older one. */
export class RolloutClient {
  #worker; #pending;
  #start() {
    this.#worker = new Worker(new URL('./rollout-worker.js', import.meta.url), { type: 'module' });
    this.#worker.onmessage = ({ data }) => {
      const pending = this.#pending;
      if (!pending) return;
      if (data.progress) { pending.progress?.(data.progress); return; }
      this.#pending = undefined;
      if (data.error) pending.reject(Error(data.error)); else pending.resolve(data.result);
    };
    this.#worker.onerror = event => this.#fail(Error(event.message || 'Rollout worker failed'));
  }
  #fail(error) {
    this.#worker?.terminate();
    this.#worker = undefined;
    const pending = this.#pending;
    this.#pending = undefined;
    pending?.reject(error);
  }
  plan(input, capacities, progress) {
    if (this.#pending) this.#fail(new DOMException('Replaced', 'AbortError'));
    if (!this.#worker) this.#start();
    return new Promise((resolve, reject) => {
      this.#pending = { resolve, reject, progress };
      this.#worker.postMessage({ input: JSON.stringify(input), capacities });
    });
  }
  close() { this.#fail(new DOMException('Closed', 'AbortError')); }
}

/** Deterministic ready-task list scheduling, with task ID as the priority. */
export function readySchedule(tasks, [runners, slots]) {
  if(runners<1||slots<1)throw Error('Positive resource capacities required');
  const done=new Uint8Array(tasks.length),rounds=[];let finished=0;
  while(finished<tasks.length){const batch=[];let builds=0,deploys=0;
    for(let i=0;i<tasks.length;i++)if(!done[i]&&tasks[i].predecessors.every(p=>done[p])){
      if(tasks[i].kind==='rebuild'?builds<runners:deploys<slots){batch.push(i);if(tasks[i].kind==='rebuild')builds++;else deploys++;}
    }
    if(!batch.length)throw Error('Dependency cycle or invalid resource capacity');
    for(const i of batch)done[i]=1;finished+=batch.length;rounds.push(batch);
  }
  return rounds;
}

/** One longest precedence chain, independent of the resource schedule. */
export function longestChain(tasks) {
  const after=tasks.map(()=>[]),waiting=tasks.map(t=>t.predecessors.length),queue=[],depth=new Uint32Array(tasks.length),parent=new Int32Array(tasks.length).fill(-1);
  tasks.forEach((t,i)=>t.predecessors.forEach(p=>after[p].push(i)));
  for(let i=0;i<tasks.length;i++)if(!waiting[i])queue.push(i);
  for(let k=0;k<queue.length;k++){const i=queue[k];for(const next of after[i]){if(depth[next]<depth[i]+1){depth[next]=depth[i]+1;parent[next]=i;}if(--waiting[next]===0)queue.push(next);}}
  if(queue.length!==tasks.length)throw Error('Dependency cycle');
  if(!tasks.length)return [];let end=0;for(let i=1;i<tasks.length;i++)if(depth[i]>depth[end])end=i;
  const chain=[];for(let i=end;i>=0;i=parent[i])chain.push(i);return chain.reverse();
}
