import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { organisation, source, INPUTS } from '../www/access-model.js';
import { loadInputs, admitOrganisation, masks, size, coverage, minimality, rank, editedLinks, accessSource, checkPath, digest } from '../www/hardening-model.js';
const fetcher=async url=>{const bytes=await readFile(url);return {ok:true,arrayBuffer:async()=>bytes.buffer.slice(bytes.byteOffset,bytes.byteOffset+bytes.byteLength)};};
const inputs=await loadInputs(fetcher),org=organisation(inputs.manifest.access.accounts_requested);

test('frozen inputs bind all named edits and admit exactly 93 original-source plans',async()=>{
  await admitOrganisation(org,inputs.manifest);
  const all=masks();assert.equal(all.length,93);assert.equal(new Set(all).size,93);
  assert.deepEqual([0,1,2,3].map(n=>all.filter(mask=>size(mask)===n).length),[1,8,28,56]);
  const original=source(org),count=src=>src.facts.slice(0,INPUTS.length).reduce((n,c)=>n+c.length/2,0);
  assert.equal(count(original),66094);
  for(const mask of all){assert.equal(count(accessSource(org,inputs.manifest,mask)),66094-size(mask));}
  assert.equal(count(source(org)),66094);
  assert.throws(()=>accessSource(org,inputs.manifest,255));
  await assert.rejects(()=>loadInputs(async url=>{const r=await fetcher(url);if(!String(url).endsWith('manifest.json'))return r;const bytes=new Uint8Array(await r.arrayBuffer());bytes[0]^=1;return {ok:true,arrayBuffer:async()=>bytes.buffer};}));
});
test('synthetic gates remove only the declared original links',()=>{
  const rows=bytes=>new TextDecoder().decode(bytes).trimEnd().split('\n');
  assert.equal(rows(editedLinks(inputs,0)).length,6144);
  for(const mask of masks()) {
    const actual=new Set(rows(editedLinks(inputs,mask)));
    for(const gate of inputs.manifest.gates)assert.equal(actual.has(gate.link.join('\t')),!gate.facts_present.some(bit=>mask&(1<<bit)));
  }
  assert(!rows(editedLinks(inputs,(1<<0)|(1<<5)|(1<<6))).some(row=>row.startsWith('0\t')));
});
test('unknown cheaper trials withhold minimum claims and ranking preserves unit costs',()=>{
  const rows=masks().map(mask=>({mask,status:'checked',feasible:mask===35}));
  assert.deepEqual(coverage(rows),[1,8,28,56]);assert(minimality(35,coverage(rows),rows));
  rows.find(row=>row.mask===1).status='refused';assert(!minimality(35,coverage(rows),rows));
  rows.find(row=>row.mask===1).status='checked';rows.find(row=>row.mask===3).feasible=true;assert(!minimality(35,coverage(rows),rows));
  assert.throws(()=>coverage([...rows,rows[0]]));
  const plans=[{mask:35,costs:[100,100]},{mask:3,costs:[12,12]},{mask:5,costs:[0xffffffff,0xffffffff]}].sort(rank);
  assert.deepEqual(plans.map(plan=>plan.mask),[5,3,35]);
});
test('a below-threshold witness must use the active original links',()=>{
  const steps=[{from:0,to:1,hours:4},{from:1,to:2,hours:3}];
  checkPath(steps,[0,1,2],2,12);
  assert.throws(()=>checkPath(steps.slice(1),[0,1,2],2,12));
  assert.throws(()=>checkPath(steps,[0,1,2],2,7));
  assert.throws(()=>checkPath(steps,[1,2],2,12));
});
test('shared access obligations preserve the frozen identity and bind required pairs',async()=>{
  const { repairObligations }=await import('../www/access-model.js');
  const obligations=repairObligations(org,inputs.manifest.access.source_id);
  assert.equal(await digest(new TextEncoder().encode(JSON.stringify(obligations))),inputs.manifest.access.obligations_sha256);
  const changed={...org,required:org.required.slice()};changed.required[0]^=1;
  assert.notEqual(await digest(new TextEncoder().encode(JSON.stringify(repairObligations(changed,inputs.manifest.access.source_id)))),inputs.manifest.access.obligations_sha256);
  await assert.rejects(()=>admitOrganisation(changed,inputs.manifest),/Required access obligations differ/);
});
