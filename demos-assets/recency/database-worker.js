// Recency prototype database: the npm corpus plus per-entry recency signals
// in DuckDB. Corpus validation, the independent closure check and shortest
// paths are the npm workbench's, used by import. Imported strings cross Arrow
// tables or bound parameters, never SQL text.
import * as duckdb from '/ergodis/sbom-vendor/duckdb.js';
import {validateCorpus, checkExposure, exposureDistances, shortestExposurePath} from '/ergodis/sbom-workbench-assets/model.js';

let connection, data, signals, last, plan;
const plain = table => table.toArray().map(row => JSON.parse(JSON.stringify(row.toJSON(), (_, v) => typeof v === 'bigint' ? Number(v) : v)));
const query = async sql => plain(await connection.query(sql));
const hex = bytes => Array.from(new Uint8Array(bytes), v => v.toString(16).padStart(2, '0')).join('');
const FLAGS = {deprecated: 1, dormant: 2, fresh: 4, young_package: 8, stale: 16};
// Stage reports carry no request id, so the shared client ignores them.
const stage = name => self.postMessage({stage: name});
const INT = x => Number.isInteger(x) && x >= -1 && x <= 0x7fffffff;

async function bounded(stream, maximum) {
  const reader = stream.getReader(), parts = []; let size = 0;
  while (true) { const {done, value} = await reader.read(); if (done) break; size += value.length; if (size > maximum) { await reader.cancel(); throw Error('Byte limit'); } parts.push(value); }
  return new Uint8Array(await new Blob(parts).arrayBuffer());
}

/** Fetch a gzip JSON file whose compressed bytes must match a published SHA-256. */
async function verified(url, hashUrl, maximum) {
  const response = await fetch(url); if (!response.ok) throw Error('Data is unavailable');
  const compressed = await bounded(response.body, maximum);
  const expected = (await (await fetch(hashUrl)).text()).trim(), actual = hex(await crypto.subtle.digest('SHA-256', compressed));
  if (actual !== expected) throw Error('Data integrity mismatch');
  const decoded = await bounded(new Blob([compressed]).stream().pipeThrough(new DecompressionStream('gzip')), 128 << 20);
  try { return {value: JSON.parse(new TextDecoder('utf-8', {fatal: true}).decode(decoded)), sha256: actual}; } catch { throw Error('Invalid JSON'); }
}

function validateSignals(s, corpusHash) {
  const n = data.components.length;
  if (s?.schema !== 'sbom-recency-signals.v1' || s.corpus_sha256 !== corpusHash || JSON.stringify(s.flag_bits) !== JSON.stringify(FLAGS)) throw Error('Recency signals do not match this corpus');
  for (const k of ['published', 'libyear_hundredths', 'behind', 'majors', 'flags']) if (!Array.isArray(s[k]) || s[k].length !== n || !s[k].every(INT)) throw Error('Invalid recency signal column');
  if (!Array.isArray(s.as_of) || s.as_of.length !== data.snapshots.length || !s.as_of.every(INT)) throw Error('Invalid snapshot dates');
  if (s.flags.some(f => f < 0 || f > 31)) throw Error('Invalid signal flags');
  return s;
}

async function load() {
  const started = performance.now();
  stage('Downloading and verifying the dependency graphs');
  const corpus = await verified('/ergodis/sbom-workbench-assets/corpus.json.gz', '/ergodis/sbom-workbench-assets/corpus.sha256', 32 << 20);
  stage('Checking the graphs');
  data = validateCorpus(corpus.value);
  stage('Downloading and verifying the publish dates');
  const recency = await verified('/ergodis/demos-assets/recency/signals.json.gz', '/ergodis/demos-assets/recency/signals.sha256', 8 << 20);
  signals = validateSignals(recency.value, corpus.sha256);
  stage('Starting DuckDB');
  const db = new duckdb.AsyncDuckDB(new duckdb.ConsoleLogger(duckdb.LogLevel.ERROR), new Worker('/ergodis/sbom-vendor/duckdb-browser-eh.worker.js'));
  await db.instantiate('/ergodis/sbom-vendor/duckdb-eh.wasm'); connection = await db.connect();
  await connection.query('SET autoload_known_extensions=false; SET autoinstall_known_extensions=false;');
  stage('Loading the tables into DuckDB');
  const fields = {snapshots: ['id', 'repository', 'release', 'root'], components: ['id', 'snapshot', 'name', 'version'], edges: ['dependent', 'dependency', 'snapshot'], findings: ['component', 'advisory', 'snapshot']};
  for (const [name, keys] of Object.entries(fields)) await connection.insertArrowTable(duckdb.tableFromJSON(data[name].map(row => Object.fromEntries(keys.map(k => [k, row[k]])))), {name, create: true});
  const rows = data.components.map((c, i) => ({component: i, published: signals.published[i], libyear_hundredths: signals.libyear_hundredths[i], behind: signals.behind[i], majors: signals.majors[i], flags: signals.flags[i]}));
  await connection.insertArrowTable(duckdb.tableFromJSON(rows), {name: 'signals', create: true});
  stage('Relating each signal to known advisories');
  // Live check of the measured pattern: how often each signal coincides with a known advisory.
  const rates = await query(`WITH entries AS (
      SELECT s.flags::INTEGER AS flags, EXISTS (SELECT 1 FROM findings f WHERE f.component = s.component) AS advisory
      FROM signals s WHERE s.published >= 0)
    SELECT 'all' AS signal, count(*) AS entries, avg(advisory::INT) AS advisory_rate FROM entries
    UNION ALL ${Object.entries(FLAGS).map(([k, bit]) => `SELECT '${k}', count(*), avg(advisory::INT) FROM entries WHERE flags & ${bit} <> 0`).join(' UNION ALL ')}`);
  stage('Comparing older and newer versions of each package');
  const within = withinPackage();
  return {within, totals: {snapshots: data.snapshots.length, repositories: new Set(data.snapshots.map(s => s.repository)).size, components: data.components.length, edges: data.edges.length,
                   dated: signals.published.filter(t => t >= 0).length},
          thresholds: signals.thresholds, rates, load_ms: performance.now() - started};
}

const version = v => v.split(/[-+]/)[0].split('.').map(Number);
const compare = (a, b) => { for (let i = 0; i < 3; i++) if (a[i] !== b[i]) return a[i] - b[i]; return 0; };

/** For each package pinned at several versions: does the oldest or the newest match advisories more often? */
function withinPackage() {
  const advisory = new Uint8Array(data.components.length), counts = new Map();
  for (const f of data.findings) advisory[f.component] = 1;
  for (const c of data.components) {
    if (!c.purl) continue;
    const versions = counts.get(c.name) ?? new Map(), entry = versions.get(c.version) ?? [0, 0];
    entry[0]++; entry[1] += advisory[c.id]; versions.set(c.version, entry); counts.set(c.name, versions);
  }
  const result = {packages: 0, older: 0, newer: 0, equal: 0};
  for (const versions of counts.values()) {
    if (versions.size < 2) continue;
    const ordered = [...versions.keys()].sort((a, b) => compare(version(a), version(b)));
    const [o, n] = [versions.get(ordered[0]), versions.get(ordered.at(-1))], older = o[1] / o[0], newer = n[1] / n[0];
    result.packages++; result[older > newer ? 'older' : newer > older ? 'newer' : 'equal']++;
  }
  return result;
}

const flaggedBy = mask => {
  const counts = new Uint32Array(data.snapshots.length);
  data.components.forEach((c, i) => { if (signals.flags[i] & mask) counts[c.snapshot]++; });
  return counts;
};
const packageSet = id => new Set(data.components.filter(c => c.snapshot === id && c.purl).map(c => c.purl));
function changesBetween(a, b) { let n = 0; for (const p of a) if (!b.has(p)) n++; for (const p of b) if (!a.has(p)) n++; return n; }
const loadsOf = (changes, before, after) => [Math.max(1, Math.ceil(changes / 50)), Number(version(after.release.replace(/^v/, ''))[0] > version(before.release.replace(/^v/, ''))[0])];

/**
 * Each project starts at its earliest recorded version and may move to one
 * later recorded release that at least halves its flagged entries. Costs are
 * package-version changes, in units of 50, and whether a major version is crossed.
 */
function portfolio(mask) {
  const flagged = flaggedBy(mask), groups = new Map(), sets = new Map();
  for (const s of data.snapshots) groups.set(s.repository, [...(groups.get(s.repository) ?? []), s]);
  const set = id => { if (!sets.has(id)) sets.set(id, packageSet(id)); return sets.get(id); };
  const jobs = [], stuck = [];
  for (const list of groups.values()) {
    list.sort((a, b) => compare(version(a.release.replace(/^v/, '')), version(b.release.replace(/^v/, ''))));
    const base = list[0];
    if (!flagged[base.id]) continue;
    const options = [];
    for (const target of list.slice(1)) {
      if (2 * flagged[target.id] > flagged[base.id]) continue;
      const changes = changesBetween(set(base.id), set(target.id));
      options.push({target: target.id, changes, loads: loadsOf(changes, base, target), before: flagged[base.id], after: flagged[target.id]});
    }
    if (options.length) jobs.push({baseline: base.id, options}); else stuck.push(base.id);
  }
  const maxima = [512, Math.max(1, jobs.length)];
  for (const job of jobs) job.options = job.options.filter(o => o.loads[0] <= maxima[0]);
  plan = {mask, jobs: jobs.filter(j => j.options.length), stuck: stuck.length, maxima};
  return {...plan, input: {dimensions: 2, maxima, families: plan.jobs.map(j => j.options.map(o => o.loads))}};
}

/** Replays a returned plan against the source graphs: targets, flagged counts, costs and budget. */
function replay(answer, capacity) {
  if (!plan || answer.choices.length !== plan.jobs.length) throw Error('Plan shape');
  const flagged = flaggedBy(plan.mask), used = [0, 0], selected = [];
  answer.choices.forEach((choice, i) => {
    if (choice === 0xffffffff) return;
    const job = plan.jobs[i], option = job.options[choice]; if (!option) throw Error('Invalid upgrade option');
    const before = data.snapshots[job.baseline], after = data.snapshots[option.target];
    if (before.repository !== after.repository || compare(version(after.release.replace(/^v/, '')), version(before.release.replace(/^v/, ''))) <= 0) throw Error('Upgrade is not a later release of the same project');
    if (2 * flagged[after.id] > flagged[before.id]) throw Error('Upgrade does not halve the flagged entries');
    const changes = changesBetween(packageSet(before.id), packageSet(after.id)), loads = loadsOf(changes, before, after);
    if (changes !== option.changes || loads.some((v, r) => v !== option.loads[r])) throw Error('Upgrade costs disagree with the source graphs');
    used[0] += loads[0]; used[1] += loads[1];
    selected.push({repository: before.repository, from: before.release, to: after.release, changes, major: loads[1], before: flagged[before.id], after: flagged[after.id]});
  });
  if (selected.length !== answer.scheduled || used.some((v, r) => v > capacity[r])) throw Error('Plan exceeds the budget');
  return {used, selected};
}

const seedsOf = bit => Uint32Array.from(signals.flags.flatMap((f, i) => f & bit ? [i] : []));
function edgeArray() {
  const edges = new Uint32Array(data.edges.length * 2);
  data.edges.forEach((e, i) => { edges[2 * i] = e.dependent; edges[2 * i + 1] = e.dependency; });
  return edges;
}

function check(bit, certificate) {
  const edges = edgeArray(), seeds = seedsOf(bit);
  const carrying = checkExposure(data.components.length, edges, seeds, certificate), distance = exposureDistances(data.components.length, edges, seeds);
  for (let i = 0; i < distance.length; i++) if ((distance[i] >= 0) !== !!carrying[i]) throw Error('Distance traversal disagrees with the checked set');
  const children = Array.from({length: data.components.length}, () => []);
  for (const e of data.edges) children[e.dependent].push(e.dependency);
  last = {bit, edges, seeds, carrying, distance, children};
  const flagged = new Uint32Array(data.snapshots.length), sizes = new Uint32Array(data.snapshots.length);
  for (const i of seeds) flagged[data.components[i].snapshot]++;
  for (const c of data.components) sizes[c.snapshot]++;
  const inventory = data.snapshots.map(s => ({id: s.id, repository: s.repository, release: s.release, as_of: signals.as_of[s.id], flagged: flagged[s.id],
    components: sizes[s.id], carrying: !!carrying[s.root], direct: children[s.root].length,
    direct_carrying: children[s.root].filter(d => carrying[d]).length}));
  return {seeds: seeds.length, carrying: carrying.reduce((a, b) => a + b, 0), inventory};
}

/** Direct dependencies of one project version, with the flagged entries each carries. */
function carriers(bit, snapshot) {
  if (!last || last.bit !== bit) throw Error('No matching checked analysis');
  const root = data.snapshots[snapshot]?.root; if (root === undefined) throw Error('Unknown project version');
  const flagged = new Set(last.seeds.filter(i => data.components[i].snapshot === snapshot));
  const rows = last.children[root].map(d => {
    const seen = new Set([d]), stack = [d];
    while (stack.length) for (const n of last.children[stack.pop()]) if (!seen.has(n)) { seen.add(n); stack.push(n); }
    let count = 0; for (const n of seen) if (flagged.has(n)) count++;
    if ((count > 0) !== !!last.carrying[d]) throw Error('Closure count disagrees with the checked set');
    const c = data.components[d];
    return {component: d, name: c.name, version: c.version, flagged: count, reach: seen.size, distance: last.distance[d], flags: signals.flags[d], libyear_hundredths: signals.libyear_hundredths[d]};
  });
  rows.sort((a, b) => b.flagged - a.flagged || a.name.localeCompare(b.name));
  return {flagged: flagged.size, rows};
}

function chain(bit, start) {
  if (!last || last.bit !== bit) throw Error('No matching checked analysis');
  const nodes = shortestExposurePath(last.edges, last.distance, start);
  if (!last.seeds.includes(nodes.at(-1)) || nodes.some(n => !last.carrying[n])) throw Error('Chain leaves the checked set');
  return nodes.map(n => ({name: data.components[n].name, version: data.components[n].version, flags: signals.flags[n], libyear_hundredths: signals.libyear_hundredths[n], published: signals.published[n], behind: signals.behind[n]}));
}

self.onmessage = async ({data: message}) => {
  try {
    let result, transfer = [];
    if (message.op === 'load') result = await load();
    else if (!connection) throw Error('Load the data first');
    else if (message.op === 'source') {
      const edges = edgeArray(), seeds = seedsOf(message.bit);
      result = {total: data.components.length, edges, seeds}; transfer = [edges.buffer, seeds.buffer];
    }
    else if (message.op === 'check') result = check(message.bit, message.certificate);
    else if (message.op === 'carriers') result = carriers(message.bit, message.snapshot);
    else if (message.op === 'chain') result = chain(message.bit, message.start);
    else if (message.op === 'portfolio') result = portfolio(message.mask);
    else if (message.op === 'replay') result = replay(message.answer, message.capacity);
    else throw Error('Unknown operation');
    self.postMessage({id: message.id, result}, transfer);
  } catch (error) { self.postMessage({id: message.id, error: String(error.message ?? error)}); }
};
