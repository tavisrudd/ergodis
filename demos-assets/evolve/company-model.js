// A generated company for the symmetric-teams race: people in teams of about
// forty across six departments, each department's role issuing its working
// tools on top of the company's, team managers, engineers on call and
// contractors. The same five input relations and rules as the access audit,
// so the reduction module evaluates it unchanged.

const COMPANY_TOOLS = ['email', 'chat', 'calendar', 'wiki', 'vpn', 'sso-portal', 'hr-portal', 'expenses', 'learning', 'travel'];
const DEPARTMENTS = [
  {key: 'eng', name: 'Engineering', share: 0.45, tools: ['code-host', 'ci', 'staging', 'logs', 'metrics', 'issue-tracker'], oncall: ['pager', 'prod-console']},
  {key: 'product', name: 'Product', share: 0.08, tools: ['analytics', 'roadmap', 'design', 'issue-tracker']},
  {key: 'sales', name: 'Sales', share: 0.17, tools: ['crm', 'quoting', 'contracts']},
  {key: 'support', name: 'Support', share: 0.17, tools: ['helpdesk', 'knowledge-base', 'call-centre', 'crm']},
  {key: 'finance', name: 'Finance', share: 0.06, tools: ['erp', 'payroll', 'reporting']},
  {key: 'people', name: 'People', share: 0.07, tools: ['hris', 'recruiting', 'payroll']},
];
const MANAGER_TOOLS = ['performance-reviews', 'budgets', 'reporting'];
const CONTRACTOR_TOOLS = ['chat', 'wiki', 'vpn', 'code-host', 'issue-tracker'];
const TEAM = 40;
const FIRST = ['ada', 'ben', 'chen', 'dara', 'eli', 'fatima', 'gus', 'hana', 'ivan', 'jade', 'kofi', 'lena', 'mateo', 'nina', 'omar', 'priya', 'quinn', 'rosa', 'sam', 'tariq', 'uma', 'vik', 'wen', 'yusuf', 'zoe'];
const LAST = ['alvarez', 'brown', 'costa', 'dubois', 'evans', 'fischer', 'garcia', 'haddad', 'ito', 'jensen', 'kim', 'lopez', 'mensah', 'novak', 'okafor', 'patel', 'rossi', 'sato', 'tan', 'umar', 'vega', 'walsh', 'xu', 'yilmaz', 'zhang'];

function sortPairs(pairs) {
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

/** The company of `total` people: names (people, then groups, roles and
 * tools, so a name's index is its Datalog value) and the input relations. */
export function organisation(total = 50000) {
  const names = [], index = new Map();
  const add = name => { if (index.has(name)) throw Error(`Duplicate name ${name}`); index.set(name, names.length); names.push(name); return names.length - 1; };
  const taken = new Map();
  let draw = 0;
  const person = prefix => {
    const k = draw++, base = `${prefix}${FIRST[k % FIRST.length]}.${LAST[Math.floor(k / FIRST.length) % LAST.length]}`, n = (taken.get(base) ?? 0) + 1;
    taken.set(base, n);
    return n === 1 ? base : `${base}${n}`;
  };
  const contractors = Math.round(total * 0.05), staff = total - contractors;
  const members = [], subgroup = [], groups = ['all-staff', 'managers', 'contractors'];
  const roles = [];
  const oncall = [], managers = [];
  for (const d of DEPARTMENTS) {
    const headcount = Math.round(staff * d.share), teams = Math.max(1, Math.round(headcount / TEAM));
    groups.push(`dept-${d.key}`); subgroup.push([`dept-${d.key}`, 'all-staff']);
    if (d.oncall) groups.push(`oncall-${d.key}`);
    for (let t = 0; t < teams; t++) { groups.push(`team-${d.key}-${t + 1}`); subgroup.push([`team-${d.key}-${t + 1}`, `dept-${d.key}`]); }
    for (let i = 0; i < headcount; i++) {
      const t = i % teams, u = add(person(`${d.key}.`)), k = Math.floor(i / teams);
      members.push([u, `team-${d.key}-${t + 1}`]);
      // Each team's first member manages it; two engineers per team are on call.
      if (k === 0) { members.push([u, 'managers']); managers.push(u); }
      if (d.oncall && (k === 1 || k === 2)) { members.push([u, `oncall-${d.key}`]); oncall.push(u); }
    }
  }
  for (let i = 0; i < contractors; i++) members.push([add(person('ext.')), 'contractors']);
  const users = names.length;
  for (const g of groups) add(g);
  const firstRole = names.length;
  const grants = [], roleOf = [];
  const role = (name, group, tools) => { roles.push(name); roleOf.push([group, name]); for (const x of tools) grants.push([name, x]); };
  role('employee', 'all-staff', COMPANY_TOOLS);
  role('manager', 'managers', MANAGER_TOOLS);
  role('contractor', 'contractors', CONTRACTOR_TOOLS);
  for (const d of DEPARTMENTS) { role(`${d.key}-staff`, `dept-${d.key}`, d.tools); if (d.oncall) role(`${d.key}-oncall`, `oncall-${d.key}`, d.oncall); }
  for (const r of roles) add(r);
  const tools = [...new Set(grants.map(([, x]) => x))];
  const resources = tools.map(add);
  const column = pairs => {
    const flat = new Uint32Array(2 * pairs.length);
    pairs.forEach(([a, b], i) => { flat[2 * i] = typeof a === 'number' ? a : index.get(a); flat[2 * i + 1] = typeof b === 'number' ? b : index.get(b); });
    return sortPairs(flat);
  };
  const relations = {in_group: column(members), subgroup: column(subgroup), role_of: column(roleOf), user_role: new Uint32Array(0), grants: column(grants)};
  // Row capacity for the derived relations: one membership per group fact
  // and per ancestor of its group, one access per person and tool.
  const parents = new Map(subgroup.map(([a, b]) => [index.get(a), index.get(b)]));
  let memberRows = 0;
  for (let i = 1; i < relations.in_group.length; i += 2) { memberRows++; for (let g = relations.in_group[i]; parents.has(g); g = parents.get(g)) memberRows++; }
  return {
    total, users, names, firstRole, resources: Uint32Array.from(resources), relations,
    teams: groups.filter(g => g.startsWith('team-')).length, departments: DEPARTMENTS.length, tools: tools.length,
    maxRows: Math.max(memberRows, users * tools.length),
    // A refusal to show: an engineer on call placed in an ordinary engineer's class.
    forge: {
      companion: names.findIndex((n, v) => v < users && n.startsWith('eng.') && !oncall.includes(v) && !managers.includes(v)),
      member: oncall[0],
      text: 'placing an engineer on call in an ordinary engineer’s class',
    },
  };
}

/** The prepared source for the reduction module's load. */
export function source(org) {
  const inputs = ['in_group', 'subgroup', 'role_of', 'user_role', 'grants'];
  const relations = [...inputs.map(name => ({name, arity: 2, input: true})), {name: 'member', arity: 2, input: false}, {name: 'can_access', arity: 2, input: false}];
  return {max_rows: org.maxRows, domain: org.names.length, relations, facts: [...inputs.map(name => org.relations[name]), new Uint32Array(0), new Uint32Array(0)]};
}
