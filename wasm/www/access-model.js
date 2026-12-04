// A synthetic organisation for the access-audit page. People sit in squads,
// squads in teams, engineering teams in divisions, teams and divisions in
// departments, and departments in an all-staff group; on-call engineers sit
// in per-division rotations nested into the primary on-call group; interns,
// contractors from two vendors and per-team CI service accounts complete it.
// Roles hand out access to eight systems. Two misconfigurations are planted
// the way they usually happen: a contractor group nested into a temporary
// migration group that was itself nested into the database team, and a
// reporting service account given the platform administrator role. The two
// are independent, so no single edit removes every violation of the
// production-database policy. The generator is deterministic, so every
// visitor sees the same organisation at a given size.
//
// Every relation is one flat Uint32Array of pairs, ascending and distinct:
// the order in which a prepared source numbers the facts.

export const ACCOUNTS = 50_000;
export const LADDER = [1_000, 3_000, 10_000, 30_000, 90_000];

export const CATEGORIES = [
  { key: 'eng', name: 'Engineering' },
  { key: 'ops', name: 'Operations' },
  { key: 'data', name: 'Data' },
  { key: 'finance', name: 'Finance' },
  { key: 'support', name: 'Customer support' },
  { key: 'sales', name: 'Sales' },
  { key: 'people', name: 'People' },
  { key: 'oncall', name: 'On-call rotation' },
  { key: 'contractor', name: 'Contractors' },
  { key: 'intern', name: 'Interns' },
  { key: 'service', name: 'Service accounts' },
];
const BIT = Object.fromEntries(CATEGORIES.map((c, i) => [c.key, 1 << i]));
export const categoryMask = keys => keys.reduce((mask, key) => mask | BIT[key], 0);
export const categoryNames = mask => CATEGORIES.filter((_, i) => mask & (1 << i)).map(c => c.name);
export const TYPES = ['Employee', 'Intern', 'Contractor, Acme', 'Contractor, Globex', 'Service account'];

export const RESOURCES = [
  { key: 'prod-db', name: 'Production database', policy: ['ops', 'oncall'] },
  { key: 'prod-logs', name: 'Production logs', policy: ['eng', 'ops', 'oncall', 'intern', 'service'] },
  { key: 'staging', name: 'Staging environment', policy: ['eng', 'ops', 'data', 'oncall', 'contractor', 'intern', 'service'] },
  { key: 'deploy', name: 'Deployment pipeline', policy: ['eng', 'ops', 'service'] },
  { key: 'source', name: 'Source code', policy: ['eng', 'ops', 'data', 'contractor', 'intern', 'service'] },
  { key: 'warehouse', name: 'Customer data warehouse', policy: ['data', 'finance', 'service'] },
  { key: 'billing', name: 'Billing system', policy: ['finance', 'support', 'service'] },
  { key: 'hr', name: 'HR records', policy: ['people'] },
];

// Departments: their share of employees, and their teams with relative
// sizes. Engineering teams are numbered within divisions instead.
const DEPARTMENTS = [
  { key: 'eng', group: 'dept-engineering', share: 34, divisions: ['payments', 'search', 'mobile', 'web', 'identity', 'platform-api', 'growth', 'frontend-infra', 'ads', 'maps', 'messaging', 'commerce'] },
  { key: 'ops', group: 'dept-operations', share: 7, teams: [['sre', 34], ['database', 18], ['network', 22], ['security-ops', 20], ['it-helpdesk', 26]] },
  { key: 'data', group: 'dept-data', share: 8, teams: [['analytics', 60], ['data-eng', 45], ['ml', 35]] },
  { key: 'finance', group: 'dept-finance', share: 6, teams: [['accounting', 40], ['billing-ops', 30], ['payroll', 15], ['fp-and-a', 25]] },
  { key: 'support', group: 'dept-support', share: 22, teams: [['tier-1', 220], ['tier-2', 110], ['escalations', 50]] },
  { key: 'sales', group: 'dept-sales', share: 19, teams: [['enterprise', 140], ['smb', 160], ['sales-ops', 50], ['partnerships', 70]] },
  { key: 'people', group: 'dept-people', share: 4, teams: [['recruiting', 40], ['hr-ops', 20], ['workplace', 10]] },
];
const ENGINEERING_TEAM = 9, SQUAD = 8;

// Role → resources it grants.
const ROLES = {
  developer: ['source', 'staging'],
  deployer: ['deploy'],
  'log-reader': ['prod-logs'],
  sre: ['prod-db', 'prod-logs', 'staging', 'deploy'],
  'db-admin': ['prod-db', 'prod-logs'],
  'oncall-responder': ['prod-db', 'prod-logs'],
  'platform-admin': ['prod-db', 'prod-logs', 'staging', 'deploy', 'source'],
  analyst: ['warehouse'],
  'finance-reporting': ['warehouse', 'billing'],
  'support-agent': ['billing'],
  'hr-admin': ['hr'],
  'ci-runner': ['deploy', 'source', 'staging'],
  'billing-sync': ['billing'],
  'log-shipper': ['prod-logs'],
};

// Group or account → roles assigned to it.
const ASSIGNED = [
  ['dept-engineering', 'developer'], ['dept-engineering', 'deployer'], ['dept-engineering', 'log-reader'],
  ['dept-operations', 'log-reader'], ['dept-data', 'developer'], ['dept-data', 'analyst'],
  ['team-sre', 'sre'], ['team-database', 'db-admin'], ['oncall-primary', 'oncall-responder'],
  ['platform-admins', 'platform-admin'], ['dept-finance', 'finance-reporting'],
  ['dept-support', 'support-agent'], ['dept-people', 'hr-admin'], ['eng-contractors', 'developer'],
  ['interns-2026', 'developer'],
  ['svc-ci-deploy', 'ci-runner'], ['svc-build', 'ci-runner'], ['svc-billing-sync', 'billing-sync'],
  ['svc-etl', 'analyst'], ['svc-log-shipper', 'log-shipper'],
  // Intended: analyst. Given the administrator role "until the dashboards work".
  ['svc-reporting', 'analyst'], ['svc-reporting', 'platform-admin'],
];
const SERVICE_ACCOUNTS = ['svc-ci-deploy', 'svc-build', 'svc-billing-sync', 'svc-etl', 'svc-log-shipper', 'svc-reporting'];

const FIRST = ['ada', 'alex', 'amara', 'ana', 'arjun', 'ben', 'bo', 'carla', 'chen', 'chloe', 'dana', 'david', 'diego', 'elena', 'emil', 'eva', 'farah', 'felix', 'grace', 'hana', 'hugo', 'ines', 'ivan', 'jade', 'jamal', 'jin', 'jonas', 'kai', 'kenji', 'lara', 'leo', 'lina', 'luca', 'maya', 'mei', 'milo', 'nadia', 'nina', 'noah', 'omar', 'oscar', 'priya', 'rafael', 'rosa', 'ruth', 'sam', 'sara', 'sofia', 'tariq', 'theo', 'uma', 'vera', 'wei', 'yara', 'yusuf', 'zoe'];
const LAST = ['abara', 'adler', 'alvarez', 'bauer', 'bianchi', 'brennan', 'castro', 'chowdhury', 'costa', 'dahl', 'dubois', 'eriksen', 'farouk', 'fischer', 'garcia', 'haddad', 'hansen', 'ito', 'jansen', 'kaur', 'kim', 'kowalski', 'lambert', 'larsen', 'lopez', 'mahmoud', 'meyer', 'moreau', 'nakamura', 'novak', 'nowak', 'okafor', 'olsen', 'park', 'patel', 'petrov', 'quinn', 'reyes', 'rossi', 'sato', 'schmidt', 'silva', 'singh', 'sorensen', 'tanaka', 'torres', 'varga', 'vogel', 'walsh', 'weber', 'wong', 'yilmaz', 'zhang', 'zielinski'];

function rng(seed) {
  let state = seed >>> 0;
  return () => {
    state ^= state << 13; state >>>= 0;
    state ^= state >>> 17;
    state ^= state << 5; state >>>= 0;
    return state / 4294967296;
  };
}

/** A flat pair column sorted ascending, duplicates removed. */
export function sortPairs(pairs) {
  const keys = new Float64Array(pairs.length / 2);
  for (let i = 0; i < keys.length; i++) keys[i] = pairs[2 * i] * 4294967296 + pairs[2 * i + 1];
  keys.sort();
  const out = new Uint32Array(pairs.length);
  let n = 0;
  for (let i = 0; i < keys.length; i++) {
    if (i && keys[i] === keys[i - 1]) continue;
    out[2 * n] = Math.floor(keys[i] / 4294967296); out[2 * n + 1] = keys[i] % 4294967296; n++;
  }
  return out.slice(0, 2 * n);
}

/**
 * The organisation of about `total` accounts: entity names (accounts, then
 * groups, roles and resources, so an entity's index is its Datalog domain
 * value), each account's category mask and type, the five input relations,
 * the access every fix must keep, and the row bound for evaluation.
 */
export function organisation(total = ACCOUNTS, progress = () => {}) {
  const random = rng(0xacce55);
  const pick = list => list[Math.floor(random() * list.length)];
  const names = [], index = new Map();
  const add = name => { if (index.has(name)) throw Error(`Duplicate name ${name}`); index.set(name, names.length); names.push(name); return names.length - 1; };
  const taken = new Map();
  const person = (prefix = '') => {
    const base = `${prefix}${pick(FIRST)}.${pick(LAST)}`, n = (taken.get(base) ?? 0) + 1;
    taken.set(base, n);
    return n === 1 ? base : `${base}${n}`;
  };
  const interns = Math.max(20, Math.round(total * 0.04));
  const acme = Math.max(12, Math.round(total * 0.006)), globex = Math.max(24, Math.round(total * 0.05));
  const people = total - interns - acme - globex - SERVICE_ACCOUNTS.length;

  // Teams: [name, size, department key, division or null], before CI accounts.
  const teams = [];
  const shares = DEPARTMENTS.reduce((s, d) => s + d.share, 0);
  for (const dept of DEPARTMENTS) {
    const staff = Math.round(people * dept.share / shares);
    if (dept.divisions) {
      const count = Math.max(2, Math.round(staff / ENGINEERING_TEAM));
      const divisions = dept.divisions.slice(0, Math.max(2, Math.min(dept.divisions.length, Math.round(Math.sqrt(count)))));
      for (let t = 0; t < count; t++) {
        const division = divisions[t % divisions.length];
        teams.push([`team-${division}-${Math.floor(t / divisions.length) + 1}`, Math.floor(staff / count) + (t < staff % count ? 1 : 0), dept.key, `div-${division}`]);
      }
    } else {
      const weight = dept.teams.reduce((s, [, w]) => s + w, 0);
      for (const [team, w] of dept.teams) teams.push([`team-${team}`, Math.max(team === 'sre' ? 10 : team === 'database' ? 5 : 2, Math.round(staff * w / weight)), dept.key, null]);
    }
  }
  const engTeams = teams.filter(t => t[2] === 'eng');
  const services = [...SERVICE_ACCOUNTS, ...engTeams.map(([team]) => `svc-ci-${team.slice(5)}`)];

  // Accounts: employees in squads, then interns, contractors and services.
  const categories = [], type = [], home = [], members = [];
  const squadsOf = new Map(), staffOf = new Map();
  for (const [team, size, dept] of teams) {
    const squads = Math.max(1, Math.ceil(size / SQUAD)), list = [], staff = [];
    for (let s = 0; s < squads; s++) list.push(squads === 1 ? team : `squad-${team.slice(5)}-${String.fromCharCode(97 + s % 26)}${s >= 26 ? Math.floor(s / 26) + 1 : ''}`);
    squadsOf.set(team, list);
    for (let i = 0; i < size; i++) {
      const u = add(person());
      categories.push(BIT[dept]); type.push(0); home.push(list[i % squads]); staff.push(u);
      members.push([u, list[i % squads]]);
    }
    staffOf.set(team, staff);
  }
  progress(0.3);
  const internTeams = [...engTeams, ...teams.filter(t => t[2] === 'data')];
  for (let i = 0; i < interns; i++) {
    const team = internTeams[i % internTeams.length][0], squad = squadsOf.get(team)[0], u = add(person());
    categories.push(BIT.intern); type.push(1); home.push(squad);
    members.push([u, squad], [u, 'interns-2026']);
  }
  for (const [n, vendor, kind] of [[acme, 'contractors-acme', 2], [globex, 'contractors-globex', 3]]) {
    for (let i = 0; i < n; i++) { const u = add(person('ext.')); categories.push(BIT.contractor); type.push(kind); home.push(vendor); members.push([u, vendor]); }
  }
  const serviceIds = services.map(name => { const u = add(name); categories.push(BIT.service); type.push(4); home.push(null); return u; });
  const users = names.length;

  // On-call: the first eight SREs directly, and the first two engineers of
  // each engineering team through their division's rotation. Platform
  // administrators: four senior SREs. Three database administrators joined
  // the migration group directly.
  const sre = staffOf.get('team-sre'), dba = staffOf.get('team-database');
  const divisions = [...new Set(engTeams.map(t => t[3]))];
  const oncall = [];
  for (const u of sre.slice(0, 8)) { members.push([u, 'oncall-primary']); oncall.push(u); }
  for (const [team, , , division] of engTeams) for (const u of staffOf.get(team).slice(0, 2)) { members.push([u, `oncall-${division.slice(4)}`]); oncall.push(u); }
  for (const u of oncall) categories[u] |= BIT.oncall;
  for (const u of sre.slice(0, 4)) members.push([u, 'platform-admins']);
  for (const u of dba.slice(0, 3)) members.push([u, 'db-migration-2025']);

  const groups = ['all-staff', ...DEPARTMENTS.map(d => d.group), ...divisions, ...teams.flatMap(([team]) => [team, ...squadsOf.get(team).filter(s => s !== team)]),
    'oncall-primary', ...divisions.map(d => `oncall-${d.slice(4)}`), 'platform-admins', 'interns-2026', 'contractors-acme', 'contractors-globex', 'eng-contractors', 'db-migration-2025'];
  const firstGroup = names.length;
  for (const g of groups) add(g);
  const firstRole = names.length;
  for (const r of Object.keys(ROLES)) add(r);
  const resources = RESOURCES.map(r => add(r.name));
  progress(0.6);

  const deptGroup = Object.fromEntries(DEPARTMENTS.map(d => [d.key, d.group]));
  const subgroup = [
    ...DEPARTMENTS.map(d => [d.group, 'all-staff']),
    ...divisions.map(d => [d, 'dept-engineering']),
    ...teams.flatMap(([team, , dept, division]) => [[team, division ?? deptGroup[dept]], ...squadsOf.get(team).filter(s => s !== team).map(s => [s, team])]),
    ...divisions.map(d => [`oncall-${d.slice(4)}`, 'oncall-primary']),
    ['contractors-globex', 'eng-contractors'],
    ['contractors-acme', 'eng-contractors'],
    // The planted nesting: a temporary group for a 2025 database migration,
    // nested into the database team, with the Acme contractors inside it.
    ['contractors-acme', 'db-migration-2025'],
    ['db-migration-2025', 'team-database'],
  ];
  const assigned = [...ASSIGNED, ...engTeams.map(([team]) => [`svc-ci-${team.slice(5)}`, 'ci-runner'])];
  const grants = Object.entries(ROLES).flatMap(([role, keys]) => keys.map(key => [role, RESOURCES.find(r => r.key === key).name]));
  const column = pairs => {
    const flat = new Uint32Array(2 * pairs.length);
    pairs.forEach(([a, b], i) => {
      const x = typeof a === 'number' ? a : index.get(a), y = typeof b === 'number' ? b : index.get(b);
      if (x === undefined || y === undefined) throw Error(`Unknown name in ${a}, ${b}`);
      flat[2 * i] = x; flat[2 * i + 1] = y;
    });
    return sortPairs(flat);
  };
  const ids = column(assigned);
  const split = keep => { const out = []; for (let i = 0; i < ids.length; i += 2) if (keep(ids[i])) out.push([ids[i], ids[i + 1]]); return column(out); };
  const relations = { in_group: column(members), subgroup: column(subgroup), role_of: split(p => p >= users), user_role: split(p => p < users), grants: column(grants) };

  // Access every fix must keep: on-call responders reach the production
  // database and its logs, the SRE and database teams reach the database,
  // contractors reach source code and staging, and the reporting account
  // reaches the warehouse.
  const system = key => resources[RESOURCES.findIndex(r => r.key === key)];
  const required = [];
  for (const u of oncall) required.push([u, system('prod-db')], [u, system('prod-logs')]);
  for (const u of [...sre, ...dba]) required.push([u, system('prod-db')]);
  for (let u = 0; u < users; u++) if (type[u] === 2 || type[u] === 3) required.push([u, system('source')], [u, system('staging')]);
  required.push([index.get('svc-reporting'), system('warehouse')]);
  progress(0.9);

  const org = {
    total, users, names, firstGroup, firstRole, resources: Uint32Array.from(resources),
    categories: Uint16Array.from(categories), type: Uint8Array.from(type),
    relations, required: column(required), services: serviceIds.length,
    groups: groups.length, teams: teams.length, depth: 0,
  };
  const bound = rowBound(org);
  org.maxRows = bound.rows; org.depth = bound.depth;
  progress(1);
  return org;
}

const indexes = new WeakMap();
/** Name → entity id. */
export function nameIndex(org) {
  if (!indexes.has(org)) indexes.set(org, new Map(org.names.map((name, id) => [name, id])));
  return indexes.get(org);
}

/**
 * An upper bound on every derived relation's row count, from the group
 * nesting alone: each direct membership contributes at most its group and
 * that group's ancestors, and each account at most every resource. Also the
 * deepest nesting, in groups above a direct membership.
 */
export function rowBound(org) {
  const { in_group, subgroup } = org.relations, R = org.resources.length;
  const parents = new Map();
  for (let i = 0; i < subgroup.length; i += 2) { if (!parents.has(subgroup[i])) parents.set(subgroup[i], []); parents.get(subgroup[i]).push(subgroup[i + 1]); }
  const ancestors = new Map(), height = new Map();
  const visit = g => {
    if (ancestors.has(g)) return ancestors.get(g);
    const set = new Set();
    let h = 0;
    for (const p of parents.get(g) ?? []) { set.add(p); for (const a of visit(p)) set.add(a); h = Math.max(h, 1 + height.get(p)); }
    ancestors.set(g, set); height.set(g, h);
    return set;
  };
  let member = 0, depth = 0;
  for (let i = 1; i < in_group.length; i += 2) { member += 1 + visit(in_group[i]).size; depth = Math.max(depth, height.get(in_group[i])); }
  const required = org.required ? org.required.length / 2 : 0;
  return { rows: Math.max(member, org.users * R, required), member, depth: depth + 1 };
}

const variable = name => ({ variable: name });
const atom = (relation, ...names) => ({ relation, terms: names.map(variable) });

export const RULES = [
  { head: atom('member', 'U', 'G'), body: [atom('in_group', 'U', 'G')] },
  { head: atom('member', 'U', 'G'), body: [atom('member', 'U', 'H'), atom('subgroup', 'H', 'G')] },
  { head: atom('can_access', 'U', 'X'), body: [atom('member', 'U', 'G'), atom('role_of', 'G', 'R'), atom('grants', 'R', 'X')] },
  { head: atom('can_access', 'U', 'X'), body: [atom('user_role', 'U', 'R'), atom('grants', 'R', 'X')] },
];
const KEPT = { head: atom('kept', 'U', 'X'), body: [atom('required', 'U', 'X'), atom('can_access', 'U', 'X')] };
export const INPUTS = ['in_group', 'subgroup', 'role_of', 'user_role', 'grants'];

/** Ordered obligations shared by consumers of the frozen access organisation. */
export function repairObligations(org, sourceId) {
  return { schema: 'access-repair-obligations.v1', source_id: sourceId, accounts_requested: ACCOUNTS, accounts: org.users, max_rows: org.maxRows, target: org.resources[0], allowed_categories: 130, categories: Array.from(org.categories), required: Array.from(org.required), deletable: INPUTS, unit_cost: 1 };
}

/**
 * The prepared source of the audit: every input fact, the four rules and the
 * row bound. With `edits` (indices into EDITS) those facts are removed, and
 * the required access is added as input facts with a fifth rule that keeps
 * the required rights still held:
 *   kept(U, X) :- required(U, X), can_access(U, X).
 * The fact columns are shared with `org` unless an edit copies one.
 */
export function source(org, edits = null) {
  const relations = [...INPUTS.map(name => ({ name, arity: 2, input: true })), { name: 'member', arity: 2, input: false }, { name: 'can_access', arity: 2, input: false }];
  const facts = [...INPUTS.map(name => org.relations[name]), new Uint32Array(0), new Uint32Array(0)];
  if (!edits) return { max_rows: org.maxRows, domain: org.names.length, relations, rules: RULES, facts };
  if (edits.kind === 'fact-ids') {
    const ids = edits.ids;
    if (!Array.isArray(ids) || ids.some((id, i) => !Number.isSafeInteger(id) || id < 1 || (i > 0 && id <= ids[i - 1]))) throw Error('Fact deletions must be ascending distinct positive IDs');
    let fact = 1, cursor = 0;
    for (let r = 0; r < INPUTS.length; r++) {
      const column = facts[r], out = new Uint32Array(column.length);
      let n = 0;
      for (let i = 0; i < column.length; i += 2, fact++) {
        if (cursor < ids.length && ids[cursor] === fact) { cursor++; continue; }
        out[n++] = column[i]; out[n++] = column[i + 1];
      }
      facts[r] = out.slice(0, n);
    }
    if (cursor !== ids.length) throw Error('Fact deletion names a missing original fact');
    return { max_rows: org.maxRows, domain: org.names.length, relations, rules: RULES, facts };
  }
  const index = nameIndex(org);
  for (const e of edits) {
    const edit = EDITS[e], r = INPUTS.indexOf(edit.relation), [a, b] = edit.tuple.map(n => index.get(n)), column = facts[r];
    const out = new Uint32Array(column.length);
    let n = 0;
    for (let i = 0; i < column.length; i += 2) if (column[i] !== a || column[i + 1] !== b) { out[n++] = column[i]; out[n++] = column[i + 1]; }
    if (n === column.length) throw Error(`Edit ${edit.label} names a missing fact`);
    facts[r] = out.slice(0, n);
  }
  relations.push({ name: 'required', arity: 2, input: true }, { name: 'kept', arity: 2, input: false });
  facts.push(org.required, new Uint32Array(0));
  return { max_rows: org.maxRows, domain: org.names.length, relations, rules: [...RULES, KEPT], facts };
}

/** The prepared source built in the worker from a generated organisation. */
export const workerSource = (org, edits = null) => source(org, edits);

/**
 * Independent replay: who can reach what, by walking group nesting upwards
 * from each account. Returns one byte per account and resource position.
 */
export function replayAccess(org) {
  const { in_group, subgroup, role_of, user_role, grants } = org.relations, R = org.resources.length;
  const position = new Map(Array.from(org.resources, (x, i) => [x, i]));
  const adjacency = column => { const map = new Map(); for (let i = 0; i < column.length; i += 2) { if (!map.has(column[i])) map.set(column[i], []); map.get(column[i]).push(column[i + 1]); } return map; };
  const parents = adjacency(subgroup), roles = adjacency(role_of), direct = adjacency(in_group), own = adjacency(user_role), grant = adjacency(grants);
  // Resources reachable through a principal's own roles, as a bit mask.
  const mask = p => { let m = 0; for (const r of roles.get(p) ?? []) for (const x of grant.get(r) ?? []) m |= 1 << position.get(x); return m; };
  // Each group's closure mask over itself and its ancestors.
  const closure = new Map();
  const up = g => {
    if (closure.has(g)) return closure.get(g);
    closure.set(g, 0);
    let m = mask(g);
    for (const p of parents.get(g) ?? []) m |= up(p);
    closure.set(g, m);
    return m;
  };
  const access = new Uint8Array(org.users * R);
  for (let u = 0; u < org.users; u++) {
    let m = 0;
    for (const g of direct.get(u) ?? []) m |= up(g);
    for (const r of own.get(u) ?? []) for (const x of grant.get(r) ?? []) m |= 1 << position.get(x);
    for (let i = 0; i < R; i++) if (m & (1 << i)) access[u * R + i] = 1;
  }
  return access;
}

/**
 * Index a derivation certificate of `src`: each derivation's premise offset,
 * the derivation of each `can_access(u, resource)` and `kept(u, resource)`
 * (by account and resource position, -1 when absent), and the count of each
 * derived relation.
 */
export function readCertificate(org, src, certificate) {
  const { rules, premises, tuples, fact_count: facts } = certificate;
  const total = src.facts.reduce((s, column, r) => s + column.length / src.relations[r].arity, 0);
  if (facts !== total) throw Error('The certificate binds a different fact count');
  const R = org.resources.length, position = new Int32Array(src.domain).fill(-1);
  org.resources.forEach((x, i) => { position[x] = i; });
  const offset = new Uint32Array(rules.length + 1);
  const access = new Int32Array(org.users * R).fill(-1), kept = new Int32Array(org.users * R).fill(-1);
  const counts = { member: 0, can_access: 0, kept: 0 };
  for (let i = 0; i < rules.length; i++) {
    const rule = src.rules[rules[i]];
    if (!rule) throw Error('Unexpected certificate rule');
    offset[i + 1] = offset[i] + Math.max(2, rule.body.length);
    const relation = rule.head.relation, u = tuples[2 * i], x = tuples[2 * i + 1];
    counts[relation]++;
    if (relation === 'can_access') access[u * R + position[x]] = i;
    else if (relation === 'kept') kept[u * R + position[x]] = i;
  }
  if (offset[rules.length] !== premises.length || 2 * rules.length !== tuples.length) throw Error('Unexpected certificate shape');
  // First fact reference of each relation.
  const first = [];
  src.facts.reduce((at, column, r) => (first.push(at), at + column.length / src.relations[r].arity), 1);
  return { facts, rules, premises, tuples, offset, access, kept, counts, first, R, position };
}

/** The input fact a 1-based reference names, checked to be in `relation`. */
function fact(src, read, ref, relation) {
  const r = src.relations.findIndex(x => x.name === relation), row = ref - read.first[r], column = src.facts[r];
  if (r < 0 || ref < 1 || ref > read.facts || row < 0 || 2 * row >= column.length) throw Error(`Premise is not a ${relation} fact`);
  return [column[2 * row], column[2 * row + 1]];
}

/**
 * The route the certificate records for `can_access(user, resource)`: the
 * groups it passes through and the role, every step checked against the
 * input facts.
 */
export function route(src, read, user, resource) {
  const i = read.access[user * read.R + read.position[resource]];
  if (i < 0) return null;
  const p = read.offset[i], rule = read.rules[i], groups = [];
  let role, grant;
  if (rule === 3) {
    const [who, r] = fact(src, read, read.premises[p], 'user_role');
    grant = fact(src, read, read.premises[p + 1], 'grants');
    if (who !== user) throw Error('Direct assignment names another principal');
    role = r;
  } else if (rule === 2) {
    let m = read.premises[p] - read.facts - 1;
    const [g, r] = fact(src, read, read.premises[p + 1], 'role_of');
    grant = fact(src, read, read.premises[p + 2], 'grants');
    role = r;
    // Walk member(U, G) back to the in_group fact it started from.
    for (let guard = 0; guard <= read.rules.length; guard++) {
      if (m < 0 || m >= i || read.rules[m] > 1 || read.tuples[2 * m] !== user) throw Error('Membership premise out of range');
      const q = read.offset[m];
      groups.unshift(read.tuples[2 * m + 1]);
      if (read.rules[m] === 0) {
        const [u, g0] = fact(src, read, read.premises[q], 'in_group');
        if (u !== user || g0 !== read.tuples[2 * m + 1]) throw Error('Membership does not start at the account');
        break;
      }
      const [h, parent] = fact(src, read, read.premises[q + 1], 'subgroup');
      const previous = read.premises[q] - read.facts - 1;
      if (parent !== read.tuples[2 * m + 1] || read.tuples[2 * previous + 1] !== h) throw Error('Nesting step is not a subgroup fact');
      m = previous;
    }
    if (groups.at(-1) !== g) throw Error('The role is not assigned to the last group');
  } else throw Error('Unexpected rule');
  if (grant[0] !== role || grant[1] !== resource) throw Error('The grant does not match');
  return { derivation: i, groups, role };
}

/**
 * Candidate edits for the production-database policy, each removing one
 * input fact: a nesting, a role assignment or a grant.
 */
export const EDITS = [
  { relation: 'subgroup', tuple: ['contractors-acme', 'db-migration-2025'], label: 'Take contractors-acme out of db-migration-2025' },
  { relation: 'subgroup', tuple: ['db-migration-2025', 'team-database'], label: 'Take db-migration-2025 out of team-database' },
  { relation: 'subgroup', tuple: ['team-database', 'dept-operations'], label: 'Take team-database out of dept-operations' },
  { relation: 'grants', tuple: ['db-admin', 'Production database'], label: 'Stop db-admin granting the production database' },
  { relation: 'role_of', tuple: ['team-database', 'db-admin'], label: 'Take the db-admin role from team-database' },
  { relation: 'grants', tuple: ['platform-admin', 'Production database'], label: 'Stop platform-admin granting the production database' },
  { relation: 'user_role', tuple: ['svc-reporting', 'platform-admin'], label: 'Take the platform-admin role from svc-reporting' },
  { relation: 'grants', tuple: ['oncall-responder', 'Production database'], label: 'Stop oncall-responder granting the production database' },
];

/** Whether an account's categories satisfy a policy, given as category keys. */
export const allowedBy = policy => { const mask = categoryMask([...policy]); return (org, u) => (org.categories[u] & mask) !== 0; };

/**
 * Judge one evaluated edit set from its certificate: the accounts outside the
 * production-database policy that still reach it, and the required rights no
 * longer kept. Both read only certified relations.
 */
export function judge(org, src, certificate, summary) {
  const read = readCertificate(org, src, certificate), allowed = allowedBy(RESOURCES[0].policy);
  const violators = [], lost = [];
  for (let u = 0; u < org.users; u++) if (read.access[u * read.R] >= 0 && !allowed(org, u)) violators.push(u);
  const required = org.required;
  for (let i = 0; i < required.length; i += 2) if (read.kept[required[i] * read.R + read.position[required[i + 1]]] < 0) lost.push([required[i], required[i + 1]]);
  if (read.counts.kept !== summary.relations.find(r => r.name === 'kept').tuples || read.counts.kept + lost.length !== required.length / 2) throw Error('The kept rights do not add up');
  return { read, violators, lost };
}

/**
 * Search for the smallest fix. Each point is one bit per candidate edit; the
 * zero point is the organisation as it is. Evolve proposes points from the
 * scored observations, every proposal is evaluated and its certificate
 * checked, and the search stops after the round in which a fix appears. Every
 * single-edit point is evaluated whether or not Evolve proposes it. The edit
 * sets of one round are evaluated concurrently and judged in a fixed order,
 * so the observations Evolve sees do not depend on timing.
 * `io.evaluate(edits)` returns `{ src, result, checked }`; `io.propose(request)`
 * returns Evolve's proposals; `report(trial)` sees each trial as it is judged.
 */
export async function searchFix(org, io, report, { rounds = 6, beam = 2 } = {}) {
  const observations = [], trials = new Map();
  const score = trial => -(1000 * (trial.violators.length + trial.lost.length) + trial.edits.length);
  const runAll = async batch => {
    const outcomes = await Promise.all(batch.map(([point]) => io.evaluate(point.flatMap((bit, i) => bit ? [i] : []))));
    return batch.map(([point, origin], k) => {
      const edits = point.flatMap((bit, i) => bit ? [i] : []), { src, result, checked } = outcomes[k];
      if (!checked.accepted) throw Error(`The checker refused the certificate for ${edits.join(', ') || 'no edits'}`);
      const judged = judge(org, src, result.certificate, result.summary);
      const trial = { point, edits, origin, src, result, checked, ...judged, fixed: !judged.violators.length && !judged.lost.length };
      trials.set(`${point}`, trial);
      observations.push({ point, score: score(trial) });
      report(trial);
      return trial;
    });
  };
  const zero = EDITS.map(() => 0);
  const [baseline] = await runAll([[zero, 'as it is']]);
  let proposals = 0;
  for (let round = 1; round <= rounds; round++) {
    const proposed = (await io.propose({ bounds: EDITS.map(() => 1), observations, beam })).proposals;
    proposals += proposed.length;
    const fresh = proposed.filter((point, i) => !trials.has(`${point}`) && proposed.findIndex(p => `${p}` === `${point}`) === i);
    if (!fresh.length) break;
    const batch = fresh.map(point => [point, `Evolve, round ${round}`]);
    if (round === 1) for (let i = 0; i < EDITS.length; i++) {
      const single = zero.map((_, j) => Number(i === j));
      if (!fresh.some(p => `${p}` === `${single}`)) batch.push([single, 'exhaustive single edit']);
    }
    await runAll(batch);
    if ([...trials.values()].some(t => t.fixed)) break;
  }
  const singles = [...trials.values()].filter(t => t.edits.length === 1);
  const fixes = [...trials.values()].filter(t => t.fixed).sort((a, b) => a.edits.length - b.edits.length);
  return { baseline, trials: [...trials.values()], singles, fixes, proposals };
}
