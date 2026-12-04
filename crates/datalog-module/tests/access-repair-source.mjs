// The production generator and source encoder supply the frozen fixture.
globalThis.self = globalThis;
const { preparedRequest } = await import('../../../wasm/www/datalog-worker.js');
const { organisation, source, ACCOUNTS, INPUTS, nameIndex, replayAccess } = await import('../../../wasm/www/access-model.js');
const org = organisation(ACCOUNTS), original = source(org);
const request = preparedRequest(original);
const tag = new TextEncoder().encode('datalog-prepared-request.v1').length + 5;
const obligations = { schema: 'access-repair-obligations.v1', source_id: '98169354ec07463a2b582b113bdff4c9697ba22bba9afc8360fb00132b1f203f', accounts_requested: ACCOUNTS, accounts: org.users, max_rows: org.maxRows, target: nameIndex(org).get('Production database'), allowed_categories: 130, categories: Array.from(org.categories), required: Array.from(org.required), deletable: INPUTS, unit_cost: 1 };
const repaired = source(org, { kind: 'fact-ids', ids: [64336, 66080] });
const replay = replayAccess({ ...org, relations: Object.fromEntries(INPUTS.map((name, i) => [name, repaired.facts[i]])) });
const targetPosition = Array.from(org.resources).indexOf(obligations.target);
for (let u = 0; u < org.users; u++) if ((org.categories[u] & 130) === 0 && replay[u * org.resources.length + targetPosition]) throw Error('Independent replay retained forbidden access');
for (let i = 0; i < org.required.length; i += 2) if (!replay[org.required[i] * org.resources.length + Array.from(org.resources).indexOf(org.required[i + 1])]) throw Error('Independent replay lost required access');
for (const ids of [[0], [66095], [1, 1], [2, 1]]) {
  let rejected = false;
  try { source(org, { kind: 'fact-ids', ids }); } catch { rejected = true; }
  if (!rejected) throw Error('Malformed original-fact deletion accepted');
}
process.stdout.write(JSON.stringify({ encoding: Array.from(request.subarray(tag)), obligations: JSON.stringify(obligations) }));
