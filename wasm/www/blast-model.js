// A synthetic package ecosystem for the blast-radius page. Layers run from a
// few core libraries that almost everything uses to a long tail of
// applications nothing depends on. Every package depends only on packages in
// lower layers or on more popular packages of its own layer, chosen with a
// strong preference for popular ones, as in a real registry. The generator is
// deterministic, so every visitor sees the same graph at a given size.
//
// Names are not stored: a package's name is a bijection of its layer and
// position, so `packageName` and `packageId` are inverse functions and a
// million packages cost no string memory.
export const LAYERS = [
  { name: 'Core libraries', one: 'Core library', share: 0, degree: [0, 0] },
  { name: 'Foundations', one: 'Foundation', share: 360, degree: [1, 2] },
  { name: 'Frameworks', one: 'Framework', share: 900, degree: [2, 3] },
  { name: 'Libraries and plugins', one: 'Library or plugin', share: 1500, degree: [2, 4] },
  { name: 'Applications', one: 'Application', share: 1200, degree: [3, 5] },
];
/** The page's registry size, and the sizes of the scaling ladder. */
export const PACKAGES = 250_000;
export const LADDER = [1_000, 4_000, 16_000, 64_000, 250_000, 340_000];

const STEMS = ['ansi', 'args', 'ast', 'async', 'auth', 'base', 'bits', 'blob', 'buffer', 'bundle', 'cache', 'chart', 'chunk', 'cipher', 'class', 'clock', 'codec', 'color', 'config', 'cookie', 'cron', 'csv', 'date', 'debug', 'deep', 'diff', 'dom', 'dotenv', 'emit', 'env', 'event', 'fetch', 'fiber', 'file', 'flag', 'form', 'glob', 'graph', 'grid', 'gzip', 'hash', 'html', 'http', 'icon', 'image', 'ini', 'intl', 'json', 'jwt', 'lex', 'lint', 'locale', 'lock', 'log', 'mail', 'map', 'markdown', 'math', 'merge', 'mime', 'mock', 'mutex', 'net', 'number', 'oauth', 'parse', 'path', 'pipe', 'pool', 'promise', 'proxy', 'query', 'queue', 'random', 'range', 'regex', 'retry', 'route', 'schema', 'semver', 'shell', 'signal', 'slug', 'socket', 'sort', 'split', 'sql', 'stack', 'state', 'store', 'stream', 'string', 'style', 'svg', 'table', 'tar', 'task', 'template', 'term', 'test', 'text', 'thread', 'time', 'token', 'trace', 'tree', 'type', 'unicode', 'url', 'uuid', 'valid', 'vector', 'watch', 'worker', 'xml', 'yaml', 'zip'];
// Disjoint from STEMS, so a name parses back without ambiguity.
const ADJECTIVES = ['tiny', 'fast', 'micro', 'lite', 'safe', 'quick', 'smart', 'nano', 'hyper', 'simple', 'flex', 'pure', 'swift', 'easy', 'super', 'mini', 'open', 'strict', 'lazy', 'sharp', 'clean', 'neat', 'bright', 'solid', 'plain', 'calm', 'bold'];
// Disjoint between layers, so the last word of a name names its layer.
const SUFFIXES = [
  ['core', 'std', 'base', 'lib', 'kit'],
  ['utils', 'tools', 'helpers', 'parser', 'common', 'shim'],
  ['framework', 'engine', 'server', 'client', 'runtime', 'toolkit'],
  ['plugin', 'adapter', 'loader', 'bridge', 'hooks', 'cli', 'middleware', 'extra'],
  ['app', 'dashboard', 'service', 'bot', 'portal', 'site', 'console', 'tracker'],
];
const STEM = new Map(STEMS.map((s, i) => [s, i])), ADJECTIVE = new Map(ADJECTIVES.map((s, i) => [s, i]));
const SUFFIX = new Map(SUFFIXES.flatMap((list, layer) => list.map((s, i) => [s, [layer, i]])));
// Name space of a layer: core names are `stem-suffix`; the others are
// `[adjective-]stem[-stem]-suffix`.
const SPACE = SUFFIXES.map((list, layer) => layer ? (ADJECTIVES.length + 1) * STEMS.length * (STEMS.length + 1) * list.length : STEMS.length * list.length);
const gcd = (a, b) => b ? gcd(b, a % b) : a;
// A multiplier coprime with each space, so position → slot is injective.
const STRIDE = SPACE.map(space => { let m = Math.floor(space * 0.618034) | 1; while (gcd(m, space) !== 1) m += 2; return m; });
const INVERSE = SPACE.map((space, layer) => { // modular inverse by extended Euclid
  let [r0, r1, s0, s1] = [STRIDE[layer], space, 1, 0];
  while (r1) { const q = Math.floor(r0 / r1); [r0, r1] = [r1, r0 - q * r1]; [s0, s1] = [s1, s0 - q * s1]; }
  return ((s0 % space) + space) % space;
});
const mulmod = (a, b, m) => Number((BigInt(a) * BigInt(b)) % BigInt(m));

/** Layer sizes for a registry of `total` packages: the core grows slowly, the rest in fixed proportion. */
export function layerCounts(total) {
  const core = Math.min(SPACE[0], Math.max(8, Math.round(40 * (total / 4000) ** 0.4)));
  const rest = total - core, shares = LAYERS.slice(1).reduce((s, l) => s + l.share, 0);
  const counts = [core, ...LAYERS.slice(1).map(l => Math.floor(rest * l.share / shares))];
  counts[4] += total - counts.reduce((a, b) => a + b, 0);
  return counts;
}

/** The registry's shape: layer sizes, first ids and size. */
export function shape(total) {
  const counts = layerCounts(total), starts = [];
  counts.reduce((at, n) => (starts.push(at), at + n), 0);
  return { total, counts, starts };
}

export const layerOf = (reg, id) => { let l = 0; while (l + 1 < reg.starts.length && id >= reg.starts[l + 1]) l++; return l; };

/** The name of package `id`. */
export function packageName(reg, id) {
  const layer = layerOf(reg, id), position = id - reg.starts[layer];
  let slot = mulmod(position, STRIDE[layer], SPACE[layer]);
  const suffixes = SUFFIXES[layer];
  const suffix = suffixes[slot % suffixes.length]; slot = Math.floor(slot / suffixes.length);
  if (!layer) return `${STEMS[slot]}-${suffix}`;
  const stem2 = slot % (STEMS.length + 1); slot = Math.floor(slot / (STEMS.length + 1));
  const stem = STEMS[slot % STEMS.length]; slot = Math.floor(slot / STEMS.length);
  return [slot ? ADJECTIVES[slot - 1] : '', stem, stem2 ? STEMS[stem2 - 1] : '', suffix].filter(Boolean).join('-');
}

/** The id of the package named `name`, or undefined. */
export function packageId(reg, name) {
  const words = String(name).trim().toLowerCase().split('-');
  const last = SUFFIX.get(words.pop());
  if (!last) return undefined;
  const [layer, s] = last, suffixes = SUFFIXES[layer].length;
  let slot;
  if (!layer) {
    if (words.length !== 1 || !STEM.has(words[0])) return undefined;
    slot = STEM.get(words[0]) * suffixes + s;
  } else {
    const adjective = ADJECTIVE.has(words[0]) ? ADJECTIVE.get(words.shift()) + 1 : 0;
    if (!words.length || words.length > 2 || words.some(w => !STEM.has(w))) return undefined;
    const stem2 = words.length === 2 ? STEM.get(words[1]) + 1 : 0;
    slot = ((adjective * STEMS.length + STEM.get(words[0])) * (STEMS.length + 1) + stem2) * suffixes + s;
  }
  const position = mulmod(slot, INVERSE[layer], SPACE[layer]);
  return position < reg.counts[layer] ? reg.starts[layer] + position : undefined;
}

function rng(seed) {
  let state = seed >>> 0;
  return () => {
    state ^= state << 13; state >>>= 0;
    state ^= state >>> 17;
    state ^= state << 5; state >>>= 0;
    return state / 4294967296;
  };
}

/**
 * Dependency edges of a registry of `total` packages, as one flat column of
 * `[dependent, dependency]` pairs in ascending order, the order in which a
 * prepared source numbers the facts: a certificate's fact premise `k` names
 * pair `k - 1`. `progress(fraction)` is called now and then.
 */
export function ecosystem(total = PACKAGES, progress = () => {}) {
  const reg = shape(total), { counts, starts } = reg;
  const random = rng(0x5eed2026);
  // Popularity falls with position inside a layer, so a few packages in each
  // layer collect most of its dependents.
  const cumulative = counts.map(n => {
    const table = new Float64Array(n);
    let sum = 0;
    for (let i = 0; i < n; i++) table[i] = (sum += 1 / (i + 1) ** 0.95);
    return table;
  });
  // A package in `layer`, among its first `limit` positions.
  const choose = (layer, limit = counts[layer]) => {
    const table = cumulative[layer], target = random() * table[limit - 1];
    let low = 0, high = limit - 1;
    while (low < high) { const mid = (low + high) >> 1; if (table[mid] < target) low = mid + 1; else high = mid; }
    return starts[layer] + low;
  };
  let edges = new Uint32Array(total * 10), at = 0;
  const chosen = new Uint32Array(8);
  for (let layer = 0; layer < counts.length; layer++) {
    const [lowDegree, highDegree] = LAYERS[layer].degree;
    for (let position = 0; position < counts[layer]; position++) {
      const id = starts[layer] + position;
      if ((id & 0xffff) === 0) progress(id / total);
      const degree = lowDegree + Math.floor(random() * (highDegree - lowDegree + 1));
      let size = 0;
      for (let tries = 0; size < degree && tries < 64; tries++) {
        // Mostly the layer just below, sometimes further down, and, except for
        // applications, sometimes a more popular package of the same layer.
        const roll = random();
        let pick;
        if (roll < 0.22 && position > 0 && layer < LAYERS.length - 1) pick = choose(layer, position);
        else {
          const below = layer === 1 || roll < 0.65 ? 1 : roll < 0.9 ? 2 : Math.min(layer, 3);
          pick = choose(Math.max(0, layer - below));
        }
        let seen = false;
        for (let k = 0; k < size; k++) if (chosen[k] === pick) seen = true;
        if (!seen) chosen[size++] = pick;
      }
      chosen.subarray(0, size).sort();
      if (at + 2 * size > edges.length) { const grown = new Uint32Array(edges.length * 2); grown.set(edges); edges = grown; }
      for (let k = 0; k < size; k++) { edges[at++] = id; edges[at++] = chosen[k]; }
    }
  }
  progress(1);
  return { ...reg, edges: edges.slice(0, at) };
}

/**
 * Reverse adjacency in compressed rows: the dependents of package `p` are
 * `list[offset[p]] .. list[offset[p + 1]]`.
 */
export function dependents(total, edges) {
  const offset = new Uint32Array(total + 1), list = new Uint32Array(edges.length / 2);
  for (let i = 1; i < edges.length; i += 2) offset[edges[i] + 1]++;
  for (let p = 0; p < total; p++) offset[p + 1] += offset[p];
  const fill = offset.slice(0, total);
  for (let i = 0; i < edges.length; i += 2) list[fill[edges[i + 1]]++] = edges[i];
  return { offset, list };
}

/**
 * The prepared source for one vulnerable package: the dependency facts in
 * ascending order, the single `vulnerable` fact, and the two rules
 *   affected(P) :- vulnerable(P).
 *   affected(P) :- depends(P, Q), affected(Q).
 * Every package can be affected, so the row bound is the package count. The
 * dependency column is copied, so the caller keeps its own.
 */
export function preparedSource(total, edges, vulnerable, copy = true) {
  return {
    max_rows: total,
    domain: total,
    relations: [
      { name: 'depends', arity: 2, input: true },
      { name: 'vulnerable', arity: 1, input: true },
      { name: 'affected', arity: 1, input: false },
    ],
    rules: [
      { head: atom('affected', 'P'), body: [atom('vulnerable', 'P')] },
      { head: atom('affected', 'P'), body: [atom('depends', 'P', 'Q'), atom('affected', 'Q')] },
    ],
    facts: [copy ? edges.slice() : edges, Uint32Array.of(vulnerable), new Uint32Array(0)],
  };
}

/** The prepared source built in the worker from a generated registry. */
export const workerSource = (registry, vulnerable) => preparedSource(registry.total, registry.edges, vulnerable, false);

/** The core library with the most direct dependents. */
export function mostDependedOn(registry) {
  const fanIn = new Uint32Array(registry.counts[0]);
  for (let i = 1; i < registry.edges.length; i += 2) if (registry.edges[i] < fanIn.length) fanIn[registry.edges[i]]++;
  return fanIn.indexOf(Math.max(...fanIn));
}

/** The prepared source with the most depended-on core library vulnerable. */
export const ladderSource = registry => workerSource(registry, mostDependedOn(registry));
const variable = name => ({ variable: name });
const atom = (relation, ...names) => ({ relation, terms: names.map(variable) });

/** Independent replay: breadth-first search over the reversed edges, with distances. */
export function reach(total, reverse, vulnerable) {
  const distance = new Int32Array(total).fill(-1), queue = new Uint32Array(total);
  distance[vulnerable] = 0;
  queue[0] = vulnerable;
  let tail = 1;
  for (let head = 0; head < tail; head++) {
    const p = queue[head], d = distance[p] + 1;
    for (let k = reverse.offset[p]; k < reverse.offset[p + 1]; k++) {
      const next = reverse.list[k];
      if (distance[next] < 0) { distance[next] = d; queue[tail++] = next; }
    }
  }
  return distance;
}

/**
 * Read a derivation certificate of the program above. Derivation `i` derives
 * `affected(tuples[i])`; a premise reference is a 1-based fact index up to
 * `fact_count`, and `fact_count + 1 + j` for derivation `j`. Both rules have
 * at most two body atoms, so every derivation has two premise slots.
 */
export function readCertificate(total, certificate) {
  const { rules, premises, tuples, fact_count: facts } = certificate;
  if (rules.length !== tuples.length || premises.length !== 2 * rules.length) throw Error('Unexpected certificate shape');
  const derivation = new Int32Array(total).fill(-1);
  for (let i = 0; i < tuples.length; i++) derivation[tuples[i]] = i;
  return { facts, rules, premises, tuples, derivation };
}

/**
 * The chain the certificate records for an affected package, from it to the
 * vulnerable package, each step checked against the dependency edges.
 */
export function chain(read, edges, vulnerable, pkg) {
  const steps = [pkg];
  let i = read.derivation[pkg];
  if (i < 0) return null;
  for (let guard = 0; guard <= read.tuples.length; guard++) {
    if (read.rules[i] === 0) {
      if (read.premises[2 * i] !== read.facts || read.tuples[i] !== vulnerable) throw Error('Chain does not end at the vulnerable fact');
      return steps;
    }
    const fact = read.premises[2 * i] - 1, next = read.premises[2 * i + 1] - read.facts - 1;
    if (fact < 0 || 2 * fact >= edges.length || next < 0 || next >= i) throw Error('Chain premise out of range');
    if (edges[2 * fact] !== read.tuples[i] || edges[2 * fact + 1] !== read.tuples[next]) throw Error('Chain step is not a dependency edge');
    steps.push(edges[2 * fact + 1]);
    i = next;
  }
  throw Error('Chain does not terminate');
}

/**
 * The density grid: each layer split into `cells` runs of packages in
 * popularity order, with the count affected in each run.
 */
export function density(reg, distance, cells) {
  return reg.counts.map((n, layer) => {
    const runs = Math.min(cells, n), hit = new Uint32Array(runs), size = new Uint32Array(runs);
    let affected = 0;
    for (let position = 0; position < n; position++) {
      const cell = Math.floor(position * runs / n);
      size[cell]++;
      if (distance[reg.starts[layer] + position] >= 0) { hit[cell]++; affected++; }
    }
    return { layer, count: n, affected, hit, size };
  });
}

/** How many affected packages sit at each chain length from the vulnerable one. */
export function waves(distance) {
  const counts = [];
  for (const d of distance) if (d >= 0) counts[d] = (counts[d] ?? 0) + 1;
  return Array.from(counts, c => c ?? 0);
}
