// One bounded candidate at a time; fresh sources and detached checks precede scores.
import { organisation } from './access-model.js';
import { DatalogClient, hex } from './datalog-client.js';
import { require, loadInputs, admitOrganisation, accessSource, accessBytes, editedLinks, stepsFromColumns, failingPath, checkPath, masks, size, rank, coverage, minimality, sameBytes as same, MANIFEST_SHA, INFINITY } from './hardening-model.js';
import { parseFactColumns, weightedRouteSource, evaluateWeightedJson, verifyWeightedRoute, produceAccessFamilies, AccessFamilies, verifyRequiredAccess, proposeEvolutionJson } from './pkg/ergodis_wasm.js';

let held;
const bytesIn = trial => trial.source.byteLength+trial.result.byteLength+trial.envelope.byteLength;
const point = mask => Array.from({length:8},(_,i)=>Number(Boolean(mask&(1<<i))));

async function booleanStage(src, bound) {
  const client=new DatalogClient();
  try {await client.evaluate(src);const evidence=await client.evidence();require(evidence.source.length+evidence.model.length<=bound,'Boolean evidence transfer bound');return evidence;}
  finally {client.close();}
}
function familyConsumer(inputs, org, shared) {
  const m=inputs.manifest;
  require(same(shared.source,accessBytes(accessSource(org,m,0))),'Shared access source is not the frozen organisation');
  const supports=new AccessFamilies(shared.source,shared.model,shared.families,m.access.access_relation,org.required,Uint32Array.from(m.edits.map(edit=>edit.fact_id)));
  try {require(hex(supports.sourceId())===m.access.source_id,'Access source identity differs');return supports;}
  catch(error) {supports.free();throw error;}
}
function activeSteps(inputs, mask) {return stepsFromColumns(parseFactColumns(editedLinks(inputs,mask),3));}
function classify(inputs, mask, missing, costs) {
  const m=inputs.manifest, targetCosts=m.constraints.targets.map(target=>costs[target.node]);
  if(missing!==INFINITY) return {mask,status:'checked',feasible:false,costs:targetCosts,failure:{kind:'required-access',index:missing}};
  const target=m.constraints.targets.find(target=>costs[target.node]<m.constraints.minimum_attack_cost);
  if(target) return {mask,status:'checked',feasible:false,costs:targetCosts,failure:{kind:'attack-path',target:target.node,path:failingPath(activeSteps(inputs,mask),costs,target.node)}};
  return {mask,status:'checked',feasible:true,costs:targetCosts};
}
function summary(inputs, rows) {
  const counts=coverage(rows), plans=rows.filter(row=>row.status==='checked'&&row.feasible).sort(rank).slice(0,inputs.manifest.search.displayed_plans);
  return {manifest:MANIFEST_SHA,causal_model:inputs.manifest.causal_model,fresh:true,coverage:counts,totals:inputs.manifest.search.size_totals,
    trials:rows.length,refusals:rows.filter(row=>row.status==='refused').length,
    plans:plans.map(row=>({...row,minimal:minimality(row.mask,counts,rows),size:size(row.mask)})),rows};
}
function evidenceBound(inputs, evidence) {
  const b=inputs.manifest.bounds;
  const shared=evidence.shared.source.length+evidence.shared.model.length+evidence.shared.families.length;
  const access=evidence.access.reduce((n,a)=>n+a.source.length+a.model.length,0);
  const weighted=evidence.weighted.reduce((n,a)=>n+bytesIn(a),0);
  const metadata=new TextEncoder().encode(JSON.stringify(evidence.rows)).length+inputs.bytes.length;
  require(shared<=b.shared_access_evidence_bytes&&access<=b.displayed_access_evidence_bytes&&weighted<=b.all_weighted_evidence_bytes&&metadata<=b.manifest_and_failures_bytes&&shared+access+weighted+metadata<=b.aggregate_evidence_bytes,'Retained evidence bound');
}

/** Read/check evidence again; scores and stored coverage never authorize claims. */
export async function replay(org, evidence) {
  const inputs=await loadInputs();
  await admitOrganisation(org,inputs.manifest);
  require(evidence.manifest===MANIFEST_SHA,'Evidence manifest binding differs');
  evidenceBound(inputs,evidence);
  const supports=familyConsumer(inputs,org,evidence.shared), rows=[], seen=new Set();
  try {
    const weighted=new Map(evidence.weighted.map(trial=>[trial.mask,trial]));
    require(weighted.size===evidence.weighted.length,'Duplicate weighted evidence');
    for(const saved of evidence.rows) {
      require(masks().includes(saved.mask)&&!seen.has(saved.mask),'Duplicate or out-of-universe coverage row');seen.add(saved.mask);
      if(saved.status==='refused') {rows.push({mask:saved.mask,status:'refused',reason:saved.reason});continue;}
      require(saved.status==='checked','Unknown checked-plan disposition');
      const proof=weighted.get(saved.mask);require(proof,'Missing weighted evidence');
      const expected=weightedRouteSource(inputs.manifest.graph.nodes,editedLinks(inputs,saved.mask),inputs.sourceBytes);
      require(same(proof.source,expected),'Weighted source does not implement the synthetic gates for this mask');
      const costs=verifyWeightedRoute(proof.source,proof.result,proof.envelope), missing=supports.missingRequired(saved.mask);
      const row=classify(inputs,saved.mask,missing,costs);
      require(saved.feasible===row.feasible&&JSON.stringify(saved.costs)===JSON.stringify(row.costs),'Saved plan score differs from independently checked costs/access');
      if(row.failure?.kind==='required-access') require(saved.failure?.kind==='required-access'&&saved.failure.index===missing,'Required-access rejection witness differs');
      else if(row.failure) {
        require(saved.failure?.kind==='attack-path','Missing below-threshold attack path');
        require(inputs.manifest.constraints.targets.some(target=>target.node===saved.failure.target),'Attack witness names an unrelated target');
        checkPath(activeSteps(inputs,saved.mask),saved.failure.path,saved.failure.target,inputs.manifest.constraints.minimum_attack_cost);
      } else require(!saved.failure,'Feasible plan retains a rejection witness');
      rows.push(row);
    }
    require(evidence.weighted.length===rows.filter(row=>row.status==='checked').length,'Extra or missing weighted trial');
    const checked=summary(inputs,rows), selected=new Map(evidence.access.map(trial=>[trial.mask,trial]));
    require(selected.size===evidence.access.length&&selected.size===checked.plans.length,'Displayed Boolean proof coverage differs');
    for(const plan of checked.plans) {
      const proof=selected.get(plan.mask);require(proof,'Displayed plan lacks its fresh Boolean certificate');
      require(same(proof.source,accessBytes(accessSource(org,inputs.manifest,plan.mask))),'Fresh Boolean source does not match the named deletions');
      require(verifyRequiredAccess(proof.source,proof.model,inputs.manifest.access.access_relation,org.required)===INFINITY,'Displayed plan loses required access');
    }
    return checked;
  } finally {supports.free();}
}

export async function run(progress=()=>{}) {
  held=null;
  const inputs=await loadInputs(), m=inputs.manifest, org=organisation(m.access.accounts_requested);
  await admitOrganisation(org,m);
  const evidence={manifest:MANIFEST_SHA,shared:null,rows:[],weighted:[],access:[]}, observations=[];
  let supports;
  const trial=async mask=>{
    if(evidence.rows.some(row=>row.mask===mask))return;
    require(evidence.rows.length<m.search.max_evaluations,'Plan evaluation cap');
    const previousAccess=evidence.access;
    try {
      const access=await booleanStage(accessSource(org,m,mask),m.bounds.transfer_bytes);
      require(same(access.source,accessBytes(accessSource(org,m,mask))),'Boolean producer changed the requested source');
      const missing=verifyRequiredAccess(access.source,access.model,m.access.access_relation,org.required);
      if(mask===0) {
        const families=produceAccessFamilies(access.source,access.model);
        evidence.shared={...access,families};supports=familyConsumer(inputs,org,evidence.shared);
      }
      require(supports,'Original complete access families are unavailable');
      require(supports.missingRequired(mask)===missing,'Fresh access and complete support replay disagree');
      const source=weightedRouteSource(m.graph.nodes,editedLinks(inputs,mask),inputs.sourceBytes);
      const produced=JSON.parse(evaluateWeightedJson(source,m.bounds.weighted_rows_per_relation,m.bounds.weighted_work));
      const weighted={mask,source,result:Uint8Array.from(produced.result),envelope:Uint8Array.from(produced.envelope)};
      const costs=verifyWeightedRoute(source,weighted.result,weighted.envelope), row=classify(inputs,mask,missing,costs);
      evidence.weighted.push(weighted);evidence.rows.push(row);
      if(row.feasible) {
        evidence.access.push({mask,...access});const wanted=new Set(summary(inputs,evidence.rows).plans.map(plan=>plan.mask));evidence.access=evidence.access.filter(proof=>wanted.has(proof.mask));
      }
      evidenceBound(inputs,evidence);
      observations.push({point:point(mask),score:row.feasible?100000-100*size(mask)+Math.min(9999,...row.costs):Math.min(99,...row.costs)*10-1000*Number(missing!==INFINITY)-size(mask)});
    } catch(error) {
      if(mask===0&&!supports)throw error;
      evidence.weighted=evidence.weighted.filter(proof=>proof.mask!==mask);evidence.access=previousAccess;
      evidence.rows=evidence.rows.filter(row=>row.mask!==mask);evidence.rows.push({mask,status:'refused',reason:String(error.message??error).slice(0,1000)});
    }
    progress({completed:evidence.rows.length,coverage:coverage(evidence.rows),refusals:evidence.rows.filter(row=>row.status==='refused').length});
  };
  try {
    await trial(0);
    for(let batch=0;batch<m.search.max_proposal_batches;batch++) {
      const proposals=JSON.parse(proposeEvolutionJson(JSON.stringify({bounds:m.edits.map(()=>1),observations,beam:4}))).proposals;
      const admitted=[];
      for(const proposed of proposals) {
        if(proposed.length!==8||proposed.some(bit=>bit!==0&&bit!==1))continue;
        const mask=proposed.reduce((n,bit,i)=>n+(bit<<i),0);
        if(size(mask)<=3&&!evidence.rows.some(row=>row.mask===mask)&&!admitted.includes(mask))admitted.push(mask);
        if(admitted.length===m.search.proposals_per_batch)break;
      }
      if(!admitted.length)break;
      for(const mask of admitted)await trial(mask);
    }
    for(const mask of masks())await trial(mask);
  } finally {supports?.free();}
  held={inputs,org,evidence};
  return summary(inputs,evidence.rows);
}
export async function check() {require(held,'No retained hardening evidence');return {...await replay(held.org,held.evidence),checked:true};}
export async function tamper() {
  require(held,'No retained hardening evidence');
  const variants=[
    ['coverage',p=>{p.rows=p.rows.filter(row=>row.mask!==1);p.weighted=p.weighted.filter(proof=>proof.mask!==1);}],
    ['gate binding',p=>{const trial=p.weighted.find(proof=>proof.mask!==0);trial.source=p.weighted.find(proof=>proof.mask===0).source;}],
    ['attack cost',p=>{p.weighted[0].result[p.weighted[0].result.length-1]^=1;}],
    ['required access',p=>{p.shared.families[p.shared.families.length-1]^=1;}],
  ];
  const refused=[];
  for(const [name,alter] of variants){const copy=structuredClone(held.evidence);alter(copy);let rejected=false;try{const result=await replay(held.org,copy);if(name==='coverage')rejected=result.coverage[1]===7&&result.plans.every(plan=>!plan.minimal);}catch{rejected=true;}require(rejected,`Altered ${name} was accepted`);refused.push(name);}
  return {refused};
}
