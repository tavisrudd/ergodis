import {admitCover,coverFormula} from './cover-theorems.mjs';
import {admitBound,admitScheduleWitness,closeCapacityQuery,admitRegion} from './capacity-reduction.mjs';
import {admitStructure,admitAllocationRepresentation} from './structural-discovery.mjs';
const hash=async value=>Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',new TextEncoder().encode(JSON.stringify(value)))),x=>x.toString(16).padStart(2,'0')).join('');
export function inspectReduction(container,raw,sample){
 container.replaceChildren();
 const add=(tag,text,cls)=>{const e=document.createElement(tag);e.textContent=text;if(cls)e.className=cls;container.append(e);return e;};
 if(sample.reduction.kind==='representation-switch'){
  const receipt=raw.representation_adoptions?.find(e=>e.sha256===sample.reduction.evidence);
  add('strong','Switched to a budget-envelope representation');
  if(!receipt){add('p','Representation receipt is missing.');return;}
  add('p',`${receipt.shape.varying_dimensions} varying resource dimensions · ${receipt.shape.cells.toLocaleString()} capacity cells`);
  add('p',`The query restarted using the specialized executor. ${receipt.prior_general_work} prior general scan steps remain in the work record. This switch does not itself eliminate configurations.`);
  const status=add('p','The trace reports native admission. Recheck source applicability below; this is not a proof of table optimality.','muted');
  const button=add('button','Recheck representation');button.onclick=async()=>{
   button.disabled=true;try{
    const check=async r=>{const {sha256,...body}=r;if(await hash(body)!==sha256||r.spec_sha256!==raw.spec_sha256)throw Error('Receipt digest or source mismatch');};await check(receipt);
    const grid=raw.grid.x.flatMap(x=>raw.grid.y.map(y=>[x,y,raw.grid.fixed]));
    if(raw.grid.fixed!==raw.model.capacities[2]||await hash({model:raw.model,target:raw.target,x:raw.grid.x,y:raw.grid.y})!==raw.spec_sha256||!Number.isInteger(receipt.query_index)||!grid[receipt.query_index])throw Error('Query scope mismatch');
    let model=raw.model;if(receipt.source_reduction){if(receipt.source_reduction!==raw.structure_evidence?.sha256)throw Error('Missing source transformation');await check(raw.structure_evidence);model={...model,families:admitStructure({families:model.families,dimensions:model.capacities.length,readout:'max-cardinality'},raw.structure_evidence.proposal).families};}
    const shape=admitAllocationRepresentation(model,grid[receipt.query_index],receipt.proposal);
    if(receipt.strategy!=='restart-query'||Object.keys(shape).some(k=>shape[k]!==receipt.shape[k]))throw Error('Representation shape mismatch');
    status.textContent='Source applicability and workspace shape rechecked. Execution timing and table optimality are not independently proved by this receipt.';
   }catch(error){status.textContent=`Recheck failed: ${error.message}`;}finally{button.disabled=false;}
  };return;
 }
 if(sample.reduction.kind==='answer-reuse'){
  const receipt=raw.reuse_evidence?.find(e=>e.sha256===sample.reduction.evidence);
  add('strong',sample.reduction.id);
  if(!receipt){add('p','Reuse evidence is missing from this trace.');return;}
  const certified=receipt.queries.filter(q=>q.method==='witness-and-source-bound').length;
  add('p',`${receipt.queries.length} exact query answers reused; ${sample.remaining.toLocaleString()} configurations remain.`);
  if(certified)add('p',`${certified} answers: a source-checked feasible assignment meets a source-checked upper bound. No new search is needed.`);
  if(certified<receipt.queries.length)add('p',`${receipt.queries.length-certified} answers: capacity lies between two solved queries with the same optimum. Monotonicity forces the same answer throughout that region. This relies on the recorded endpoint solves.`);
  add('p','This marker records using existing evidence, not a new theorem discovery.','muted');
  const status=add('p','Inspect the recorded evidence or recheck its source obligations.','muted');
  const button=add('button','Recheck query reuse');button.onclick=async()=>{
   button.disabled=true;
   try{
    const checked=async r=>{if(!r)throw Error('Missing referenced evidence');const {sha256,...body}=r;if(await hash(body)!==sha256||r.spec_sha256!==raw.spec_sha256)throw Error('Evidence digest or source mismatch');return r;};
    const grid=raw.grid.x.flatMap(x=>raw.grid.y.map(y=>[x,y,raw.grid.fixed]));
    if(raw.grid.fixed!==raw.model.capacities[2]||await hash({model:raw.model,target:raw.target,x:raw.grid.x,y:raw.grid.y})!==raw.spec_sha256)throw Error('Source mismatch');
    await checked(receipt);
    for(const query of receipt.queries){
     if(!Number.isInteger(query.query_index)||!grid[query.query_index])throw Error('Invalid query index');
     if(query.method==='witness-and-source-bound'){
      const closure=await checked(raw.closure_evidence?.find(r=>r.sha256===query.evidence));
      const witness=await checked(raw.witness_evidence?.find(r=>r.sha256===closure.witness));
      const bound=admitScheduleWitness(raw.model,witness.assignment),rules=[];
      if(closure.upper){const r=await checked(raw.live_evidence?.find(r=>r.sha256===closure.upper));const b=r.proposal.kind==='partition-resource-cover.v1'?admitCover(raw.model,r.proposal):admitBound(raw.model,r.target,r.proposal);rules.push({upper:c=>b.upper(c),hash:r.sha256});}
      const result=closeCapacityQuery(raw.model,grid[query.query_index],[{bound,hash:witness.sha256}],rules);
      if(!result||result.scheduled!==query.scheduled||closure.query_index!==query.query_index)throw Error('Witness and bound do not establish this answer');
     }else if(query.method==='equal-endpoint-region'){
      const region=await checked(raw.region_evidence?.find(r=>r.sha256===query.evidence)),answers=[];
      for(const q of raw.queries||[])answers[q.query_index]=q.scheduled;
      const bound=admitRegion(raw.model,grid,answers,region.proposal);
      if(!bound.contains(grid[query.query_index])||bound.scheduled!==query.scheduled)throw Error('Endpoint region does not establish this answer');
     }else throw Error('Unknown reuse method');
    }
    status.textContent=`Rechecked ${receipt.queries.length} source-bound reuse steps. ${certified<receipt.queries.length?'Endpoint optimality remains supplied by the recorded exact solves.':'All answers have replayed source witnesses and upper bounds.'}`;
   }catch(e){status.textContent=`Recheck failed: ${e.message}`;}finally{button.disabled=false;}
  };return;
 }
 const receipt=raw.evidence?.find(e=>e.sha256===sample.reduction.evidence);
 add('strong',sample.reduction.id);
 add('p',`${sample.newly_eliminated.toLocaleString()} additional configurations removed · ${sample.remaining.toLocaleString()} remain`);
 if(!receipt){add('p','This trace includes an admission reference but no proof payload to inspect.');return;}
 const cover=receipt.rule==='partition-resource-cover.v1';
 add('p',cover?coverFormula(receipt.proposal):receipt.weights.map((w,i)=>`${w} × ${['CPU','GPU','Transfer'][i]}`).join(' + ')+` ≥ ${receipt.required}`,'theorem-formula');
 add('p',`Applies to this ${raw.model.families.length}-job model and target ${receipt.target}. Capacities and job counts are nonnegative integers; each job selects at most one supplied option.`,'muted');
 if(cover){
  add('p','Why it holds: every option of each job must pay at least one resource charge. Resource r supplies at most ⌊capacity / charge⌋ such charges. A group cannot complete more jobs than it contains. The groups partition the jobs; adding their upper bounds remains safe even when they share resources.');
  const table=document.createElement('table');container.append(table);
  for(const [i,g] of receipt.proposal.groups.entries()){
   const row=table.insertRow();row.insertCell().textContent=`Group ${i+1}: ${g.jobs.length} jobs`;
   row.insertCell().textContent=g.terms.map(t=>`${['CPU','GPU','Transfer'][t.resource]} ≥ ${t.quantum}`).join(' or ');
   row.insertCell().textContent=g.capped?`Capped at ${g.jobs.length} jobs`:'Resource bound';
   row.title='Source job indices: '+g.jobs.map(j=>j+1).join(', ');
  }
  const parent=raw.discovery?.find(e=>e.key===receipt.parent);
  if(parent){add('p',`Refines proposal ${parent.key}: ${parent.formula||parent.reason}`,'muted');add('p',`Structural edit: ${parent.genome[0]!==receipt.proposal.genome[0]?'changed the job partition and its count caps':parent.genome[1]!==receipt.proposal.genome[1]?'changed the resource terms':'introduced integer resource-slot charges'}. This is an additional checked bound; pointwise dominance over its parent is not assumed.`,'muted');}
 }else add('p','Why it holds: every selected job pays at least its cheapest weighted option cost. Any target-size selection costs at least the sum of the target cheapest job minima. The checker recomputes those minima from source options.');
 const index=receipt.excluded_indices[0],grid=raw.grid;
 if(grid&&index!==undefined){const capacity=[grid.x[Math.floor(index/grid.y.length)],grid.y[index%grid.y.length],grid.fixed];add('p',`Example excluded configuration: CPU ${capacity[0]}, GPU ${capacity[1]}, Transfer ${capacity[2]}. ${cover?'Checked upper bound: '+admitCover(raw.model,receipt.proposal).upper(capacity)+' jobs; target '+receipt.target+'.':'It violates the displayed necessary inequality.'}`);}
 const event=raw.discovery?.find(e=>e.evidence===receipt.sha256);if(Number.isFinite(event?.promotion_delay_ms))add('p',`Promoted ${event.promotion_delay_ms.toFixed(1)} ms after the discovery Worker published its checked proposal. Ready bounds also reach active searches at execution safe points.`,'muted');
 add('p',`Evidence SHA-256: ${receipt.sha256}`,'muted evidence-hash');
 const status=add('p','Admission is reported by this trace. Recheck the supplied source and proof here.','muted');
 const button=add('button','Recheck reduction');button.onclick=async()=>{
  button.disabled=true;
  try{
   const {sha256,...body}=receipt;
   if(await hash(body)!==sha256)throw Error('Receipt digest mismatch');
   if(!grid||grid.fixed!==raw.model.capacities[2]||await hash({model:raw.model,target:raw.target,x:grid.x,y:grid.y})!==raw.spec_sha256||receipt.spec_sha256!==raw.spec_sha256||receipt.target!==raw.target)throw Error('Source scope mismatch');
   const bound=cover?admitCover(raw.model,receipt.proposal):admitBound(raw.model,receipt.target,receipt);
   const seen=new Set();for(const i of receipt.excluded_indices){
    if(!Number.isInteger(i)||i<0||i>=grid.x.length*grid.y.length||seen.has(i))throw Error('Invalid excluded configuration');seen.add(i);
    if(!bound.excludes([grid.x[Math.floor(i/grid.y.length)],grid.y[i%grid.y.length],grid.fixed],receipt.target))throw Error('Configuration not excluded by this proof');
   }
   status.textContent=`Rechecked here: source binding, ${cover?'every option charge and the job partition':'weighted minima'}, and all ${seen.size} excluded configurations pass.`;
  }catch(e){status.textContent=`Recheck failed: ${e.message}`;}finally{button.disabled=false;}
 };
}
