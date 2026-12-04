import {symmetricCorrelationSource} from './hadamard-source.mjs';
import {admitAdditiveJoin} from './additive-join-discovery.mjs';
import {coordinateOrbits} from './css-discovery.mjs';
import {admitBound,admitScheduleWitness,closeCapacityQuery,admitRegion,compileCapacityBounds} from './capacity-reduction.mjs';
import {admitCover} from './cover-theorems.mjs';
import {admitStructure,admitAllocationRepresentation} from './structural-discovery.mjs';
import {sha256} from './vendor/noble-hashes/sha2.js';
const bytes=value=>new TextEncoder().encode(JSON.stringify(value));
const digest=value=>Array.from(sha256(bytes(value)),x=>x.toString(16).padStart(2,'0')).join('');

export function verifyCapacityCertificates(raw){
 if(raw.model?.kind!=='resource-allocation'||raw.grid?.fixed!==raw.model.capacities[2]||digest({model:raw.model,target:raw.target,x:raw.grid.x,y:raw.grid.y})!==raw.spec_sha256)throw Error('Source binding mismatch');
 if(raw.grid.x.length*raw.grid.y.length>4096)throw Error('Verification domain too large');
 const grid=raw.grid.x.flatMap(x=>raw.grid.y.map(y=>[x,y,raw.grid.fixed])),proofs=new Map(),witnesses=new Map(),answers=[];
 let count=0,conditional=0,closures=0,representations=0;
 const check=receipt=>{if(!receipt)throw Error('Missing proof payload');const {sha256,...body}=receipt;if(digest(body)!==sha256||receipt.spec_sha256!==raw.spec_sha256)throw Error('Proof digest or source mismatch');count++;};
 const compiled=compileCapacityBounds(raw.model,grid);
 for(const receipt of raw.live_evidence||[]){check(receipt);if(receipt.target!==raw.target)throw Error('Bound target mismatch');const bound=receipt.proposal.kind==='partition-resource-cover.v1'?admitCover(raw.model,receipt.proposal):admitBound(raw.model,raw.target,receipt.proposal);const rule={upper:c=>bound.upper(c),hash:receipt.sha256};proofs.set(receipt.sha256,rule);compiled.add(rule);}
 const excluded=new Set();
 for(const receipt of raw.evidence||[]){check(receipt);if(receipt.target!==raw.target)throw Error('Exclusion target mismatch');const bound=receipt.proposal?admitCover(raw.model,receipt.proposal):admitBound(raw.model,raw.target,receipt);
  for(const i of receipt.excluded_indices){if(!Number.isInteger(i)||!grid[i]||excluded.has(i)||!bound.excludes(grid[i],raw.target))throw Error('Invalid or duplicate exclusion');excluded.add(i);}}
 if(raw.structure_evidence){check(raw.structure_evidence);admitStructure({families:raw.model.families,dimensions:raw.model.capacities.length,readout:'max-cardinality'},raw.structure_evidence.proposal);}
 for(const receipt of raw.representation_adoptions||[]){
  if(receipt.status==='rejected')continue;
  check(receipt);if(!Number.isInteger(receipt.query_index)||!grid[receipt.query_index]||receipt.strategy!=='restart-query')throw Error('Invalid representation scope');
  let model=raw.model;
  if(receipt.source_reduction){if(receipt.source_reduction!==raw.structure_evidence?.sha256)throw Error('Missing representation source transformation');const structure=admitStructure({families:model.families,dimensions:model.capacities.length,readout:'max-cardinality'},raw.structure_evidence.proposal);model={...model,families:structure.families};}
  const shape=admitAllocationRepresentation(model,grid[receipt.query_index],receipt.proposal);
  if(!receipt.shape||Object.keys(shape).some(k=>shape[k]!==receipt.shape[k]))throw Error('Representation shape disagrees with source');
  representations++;
 }
 for(const receipt of raw.witness_evidence||[]){check(receipt);const bound=admitScheduleWitness(raw.model,receipt.assignment);if(!grid[receipt.query_index]||!bound.fits(grid[receipt.query_index])||bound.scheduled!==receipt.scheduled)throw Error('Invalid source witness');witnesses.set(receipt.sha256,{bound,hash:receipt.sha256});}
 for(const query of raw.queries||[])answers[query.query_index]=query.scheduled;
 for(const receipt of raw.region_evidence||[]){check(receipt);admitRegion(raw.model,grid,answers,receipt.proposal);conditional++;}
 for(const receipt of raw.closure_evidence||[]){check(receipt);const witness=witnesses.get(receipt.witness),rule=receipt.upper?proofs.get(receipt.upper):null;if(!witness||receipt.upper&&!rule||!grid[receipt.query_index])throw Error('Missing closure obligation');const result=closeCapacityQuery(raw.model,grid[receipt.query_index],[witness],rule?[rule]:[]);if(!result||result.scheduled!==receipt.scheduled||result.witness_prefix!==receipt.witness_prefix)throw Error('Unproved exact closure');closures++;}
 if(raw.samples?.length&&BigInt(raw.samples.at(-1).eliminated)!==BigInt(excluded.size))throw Error('Exclusion count disagrees with certificates');
 return {count,claims:[`${excluded.size} excluded configurations checked against source rules`,`${witnesses.size} source assignments replayed`,`${closures} exact answers closed by matching lower and upper bounds`,`${compiled.summary().active_rules} active rules in the compiled query domain`,`${representations} representation applicability checks replayed; table optimality still relies on the exact executor`],conditional:conditional?`${conditional} monotone regions rely on recorded exact endpoint solves; endpoint optimality is not independently reproved here.`:null};
}

export async function verifyCertificates(raw){
 if(raw.result_format==='allocation-reduction-run.le.v1'){
  const {replayAllocationArtifacts}=await import('./allocation-run-dense.mjs');
  if(!Array.isArray(raw.dense_artifacts)||!raw.dense_artifacts.length||!raw.original_model_bytes||!raw.dense_request)throw Error('Missing dense allocation replay inputs');
  return replayAllocationArtifacts(raw.dense_artifacts,Uint8Array.from(raw.original_model_bytes),raw.dense_request);
 }
 if(['css-distance-race','css-distance-run'].includes(raw.kind)){
  const {createCssSymmetryChecker,orbitRepresentatives,verifyGraphlikeDistance}=await import('./css-discovery.mjs');
  if(digest(raw.model)!==raw.source_sha256)throw Error('CSS source binding mismatch');
  const check=createCssSymmetryChecker(raw.model),n=raw.model.physical[0].length,arms=raw.kind==='css-distance-run'?['solve']:['baseline','evolved'];let count=0,witnesses=0;
  if(!Number.isSafeInteger(raw.radius)||raw.radius<1||raw.radius>n||!Array.isArray(raw.results)||raw.results.length!==arms.length||new Set(raw.results.map(r=>r.arm)).size!==arms.length||!raw.results.every(r=>arms.includes(r.arm)&&typeof r.state?.complete==='boolean'))throw Error('Invalid CSS query or race states');
  for(const arm of raw.results||[]){const generators=[];let epoch=0,representatives=n;
   for(const event of arm.events||[]){const {sha256,...body}=event.receipt;if(digest(body)!==sha256||body.source_sha256!==raw.source_sha256||body.epoch!==++epoch)throw Error('CSS receipt binding mismatch');const checked=check(body.proposal);generators.push(checked.images);if(JSON.stringify(orbitRepresentatives(n,generators))!==JSON.stringify(body.anchors))throw Error('Invalid orbit representatives');if(event.previous_representatives!==representatives||event.representatives!==body.anchors.length)throw Error('CSS quotient display disagrees with receipt');representatives=body.anchors.length;count++;}
   const w=arm.state.witness;if(arm.state.epoch!==epoch||arm.state.representatives!==representatives)throw Error('CSS final quotient disagrees with receipts');const unstarted=arm.state.complete===false&&arm.state.radius===null&&arm.state.active_anchor==null&&arm.state.roots_solved===0&&arm.state.candidates==='0'&&arm.state.distance==null&&Array.isArray(w)&&w.length===0;if(arm.state.radius!==raw.radius&&!unstarted)throw Error('CSS state radius mismatch');if(!Array.isArray(w)||new Set(w).size!==w.length||w.some(i=>!Number.isInteger(i)||i<0||i>=n))throw Error('Invalid CSS witness coordinates');
   if(w.length){if(w.length>raw.radius||w.length!==arm.state.distance||raw.model.physical.some(row=>w.reduce((p,i)=>p^row[i],0))||!raw.model.logical.some(row=>w.reduce((p,i)=>p^row[i],0)))throw Error('CSS witness does not satisfy source');count++;witnesses++;}
   else if(arm.state.distance!=null)throw Error('Missing CSS witness');
  }
  for(const receipt of raw.late_knowledge||[]){const {sha256,...body}=receipt;if(digest(body)!==sha256||body.source_sha256!==raw.source_sha256||body.role!=='checked-for-future-execution')throw Error('Late knowledge binding mismatch');check(body.proposal);count++;}
  const exact=verifyGraphlikeDistance(raw.model);
  if(exact.applicable)for(const arm of raw.results||[]){if(arm.state.complete&&(arm.state.distance==null?exact.distance!=null&&exact.distance<=raw.radius:arm.state.distance!==exact.distance))throw Error('Independent exact distance disagrees');}
  return {count:count+(exact.applicable?1:0),claims:[`${witnesses} logical-error support${witnesses===1?'':'s'} replayed against original parity checks`,...(raw.results.some(r=>r.events?.length)?['Every admitted symmetry and orbit transversal independently reconstructed']:[]),...(raw.late_knowledge?.length?[`${raw.late_knowledge.length} further source symmetries checked for future execution, not claimed as applied in this race`]:[]),...(exact.applicable?[`Minimum distance independently recomputed from the source graph: ${exact.distance??'no nonzero logical cycle'}`]:[])],conditional:exact.applicable?'Independent graph-cover verification uses no discovered symmetry or reported distance. Timing and search counters are not certificate claims.':'These certificates prove witnesses and symmetry reductions. Exhaustive negative search and minimum-distance optimality are not independently replayed by this verifier.'};
 }
 if(raw.kind==='hadamard-race'){
  const {verifyHadamard,checkRowRelation}=await import('./hadamard-runner.mjs');let matrices=0,relations=0;
  if(raw.order!==4*raw.block_order)throw Error('Hadamard source order mismatch');
  for(const arm of raw.results||[]){if(arm.state.state==='found'){verifyHadamard(arm.state.matrix,raw.order);matrices++;}for(const event of arm.events||[]){if(event.kind==='additive-pair-join.v1'){admitAdditiveJoin(symmetricCorrelationSource(raw.block_order),event.proposal);relations++;continue;}if(event.target!==2||JSON.stringify(event.predictors)!=='[0,1]'||checkRowRelation(raw.block_order,event.coefficients).quadrupleEnergy!==raw.order)throw Error('Invalid admitted row relation');relations++;}}
  if(!matrices)throw Error('No completed construction certificate supplied');
  return {count:matrices+relations,claims:[`${matrices} complete ±1 matrices: every row norm and pairwise dot product checked`,`${relations} relation or representation obligations checked against the source`],conditional:'This verifies construction and reduction obligations, not a search-time claim or uniqueness.'};
 }
 if(raw.kind==='repair-helper-race'){
  const {checkRepairChoices}=await import('./live-fit-view.mjs');checkRepairChoices({input:raw.model,repair:raw.repair});let count=1,witnesses=0,optimal=0;
  for(const arm of raw.results||[]){let lower=0;
   for(const event of arm.discoveries||[]){if(!Array.isArray(event.charges)||event.charges.length!==raw.model.families.length)throw Error('Wrong helper charge count');for(let i=0;i<event.charges.length;i++){const charge=event.charges[i];if(!Number.isSafeInteger(charge)||charge<0||raw.model.families[i].some(option=>option.reduce((n,x)=>n+x,0)<charge))throw Error('Helper option refutes charge');}lower=Math.max(lower,event.charges.reduce((n,x)=>n+x,0));count++;}
   const certificate=arm.state.representation_certificate;if(certificate){lower=Math.max(lower,verifyIndependentFitCertificate(raw.model,certificate));count++;}
   const result=arm.state.result;if(result.feasible){const witness=admitScheduleWitness(raw.model,result.assignment);if(witness.scheduled!==raw.model.families.length)throw Error('Incomplete helper selection');if(witness.loads.some(x=>x>0xffffffff))throw Error('Helper load exceeds resource limit');const cost=witness.loads.reduce((n,x)=>n+x,0);if(BigInt(cost)!==BigInt(result.total_capacity))throw Error('Witness cost mismatch');witnesses++;count++;if(cost===lower)optimal++;}
  }
  return {count,claims:['XOR topology and compiled helper-choice interpretation checked',`${witnesses} complete helper selections replayed`,`${optimal} optima certified by matching witness cost and checked lower bound`],conditional:'A work-limited control remains unproved; timings and decision counts are not proof claims.'};
 }
 return verifyCapacityCertificates(raw);
}

// Inspection describes supplied obligations; verification status is separate.
export function certificateInventory(raw){
 const entries=[];
 const add=(label,structure,payload)=>entries.push({label,structure,payload});
 const armName=arm=>arm.arm==='solve'?'Solve':arm.arm==='baseline'?'Search without Evolve':arm.arm==='specialized'?'Specialized Evolve':'Evolve';
 if(['css-distance-race','css-distance-run'].includes(raw.kind)){
  for(const arm of raw.results||[]){
   for(const [i,event] of (arm.events||[]).entries()){const receipt=event.receipt;
    add(`${armName(arm)} · symmetry ${i+1}`,`${receipt?.proposal?.images?.length??0} coordinate images; ${receipt?.anchors?.length??0} orbit representatives; source digest, epoch and receipt digest.`,receipt);}
   if(arm.state?.witness?.length)add(`${armName(arm)} · logical-error witness`,`${arm.state.witness.length} coordinate indices. Checked against physical and logical parity rows; a witness alone does not prove minimum distance.`,{source_sha256:raw.source_sha256,radius:raw.radius,witness:arm.state.witness});
  }
  for(const [i,receipt] of (raw.late_knowledge||[]).entries())add(`Future execution · symmetry ${i+1}`,'Source-bound coordinate permutation; retained for a future run, not applied to this race.',receipt);
 }else if(raw.kind==='hadamard-race'){
  for(const arm of raw.results||[]){
   if(arm.state?.matrix)add(`${armName(arm)} · matrix`,`${raw.order} × ${raw.order} matrix; verification checks ±1 entries, row norms and pairwise orthogonality.`,arm.state.matrix);
   for(const [i,event] of (arm.events||[]).entries())add(`${armName(arm)} · ${event.kind==='additive-pair-join.v1'?'equality join':'row relation'} ${i+1}`,event.kind==='additive-pair-join.v1'?'Source dimensions, pair count, memory bound and exact additive semantics; fingerprints only index candidates.':'Predictor indices, target and coefficients; checked over source rows.',event);
  }
 }else if(raw.kind==='repair-helper-race'){
  for(const arm of raw.results||[]){
   for(const [i,event] of (arm.discoveries||[]).entries())add(`${armName(arm)} · lower bound ${i+1}`,`${event.charges?.length??0} option-family charges; every option must satisfy its charge.`,event);
   if(arm.state?.representation_certificate)add(`${armName(arm)} · independent choices`,'Coordinate lower bounds prove capacity does not couple the choices; family minima certify the additive optimum.',arm.state.representation_certificate);
   if(arm.state?.result?.feasible)add(`${armName(arm)} · helper selection`,'Assignment and reported cost; replayed against source resources. Optimality requires a matching checked lower bound.',{assignment:arm.state.result.assignment,total_capacity:arm.state.result.total_capacity});
  }
 }else{
  for(const [key,label,structure] of [
   ['live_evidence','Bound','Source-bound proposal and digest; checked against resource options.'],
   ['representation_adoptions','Representation','Source and query applicability for a budget envelope; reported execution switches are not independent optimality proofs.'],
   ['evidence','Exclusion','Rule and excluded query indices; each exclusion is checked.'],
   ['witness_evidence','Assignment','Source assignment, query index and achieved count.'],
   ['region_evidence','Region','Monotone region and endpoint dependencies; recorded endpoint optimality is not independently reproved.'],
   ['closure_evidence','Exact closure','Query answer with witness and upper-bound evidence references; witness_prefix selects the first indicated number of replayed assignments.']])
   for(const [i,receipt] of (raw[key]||[]).entries())if(receipt.status!=='rejected')add(`${label} ${i+1}`,structure,receipt);
  if(raw.structure_evidence)add('Structure','Source-bound structural proposal and digest.',raw.structure_evidence);
 }
 return entries;
}

export function renderCertificatePanel(container,raw){
 container.replaceChildren();container.hidden=!raw;if(!raw)return;
 const add=(tag,text)=>{const e=document.createElement(tag);e.textContent=text;container.append(e);return e;};
 add('h2','Proof certificates');
 const intro=add('p','Replay the supplied proof obligations against the loaded source. Verification runs locally; its time is measured separately from solving.');intro.className='muted';
 const controls=add('div','');controls.className='run-controls';const verify=document.createElement('button');verify.textContent='Verify certificates';controls.append(verify);
 const download=document.createElement('button');download.textContent='Download evidence';controls.append(download);
 const status=add('p','Not yet verified here.');status.setAttribute('role','status');status.dataset.verification='pending';
 const details=add('div','');
 const entries=certificateInventory(raw),inspection=add('section','');
 const heading=document.createElement('h3');heading.textContent='Certificate structure';inspection.append(heading);
 const summary=document.createElement('p');summary.className='muted';summary.textContent=`${entries.length} supplied proof objects. Inspection does not verify them; source inputs are included in the evidence download.`;inspection.append(summary);
 if(entries.length){
  const label=document.createElement('label');label.textContent='Proof object ';
  const select=document.createElement('select');select.style.maxWidth='100%';select.setAttribute('aria-label','Proof object');
  entries.forEach((entry,i)=>{const option=document.createElement('option');option.value=String(i);option.textContent=entry.label;select.append(option);});label.append(select);inspection.append(label);
  const structure=document.createElement('p');inspection.append(structure);
  const toggle=document.createElement('button');toggle.textContent='Show certificate data';toggle.setAttribute('aria-expanded','false');inspection.append(toggle);
  const data=document.createElement('pre');data.hidden=true;data.style.cssText='max-height:28rem;overflow:auto;white-space:pre-wrap;overflow-wrap:anywhere;font-size:12px';inspection.append(data);
  const render=()=>{const entry=entries[Number(select.value)];structure.textContent=entry.structure;const json=JSON.stringify(entry.payload,null,2)??'null';data.textContent=json.length>200000?json.slice(0,200000)+'\n… Preview truncated. Download evidence for the complete object.':json;};
  select.onchange=render;toggle.onclick=()=>{data.hidden=!data.hidden;toggle.textContent=data.hidden?'Show certificate data':'Hide certificate data';toggle.setAttribute('aria-expanded',String(!data.hidden));};render();
 }else{summary.textContent+=' No standalone proof objects were recorded; verification may still recompute supported obligations from the source.';}
 download.onclick=()=>{const url=URL.createObjectURL(new Blob([JSON.stringify(raw,null,2)],{type:'application/json'})),a=document.createElement('a');a.href=url;a.download='ergodis-proof-evidence.json';a.click();setTimeout(()=>URL.revokeObjectURL(url),1000);};
 verify.onclick=async()=>{
  verify.disabled=true;status.textContent='Verifying…';details.replaceChildren();
  // Allow the pending state to paint, then time actual verification only.
  await new Promise(resolve=>requestAnimationFrame(resolve));const started=performance.now();
  try{const result=await verifyCertificates(raw),elapsed=performance.now()-started;status.textContent=`${result.count} certificate obligations verified · ${elapsed.toFixed(2)} ms`;status.dataset.verification='passed';status.dataset.elapsedMs=String(elapsed);for(const claim of result.claims){const p=document.createElement('p');p.textContent=claim;details.append(p);}if(result.conditional){const p=document.createElement('p');p.className='muted';p.textContent=result.conditional;details.append(p);}}
  catch(e){status.textContent=`Verification failed · ${(performance.now()-started).toFixed(2)} ms: ${e.message}`;status.dataset.verification='failed';}
  finally{verify.disabled=false;}
 };
}

export function renderCompilationPanel(container,raw){
 container.quotientResize?.disconnect();container.quotientResize=null;
 container.replaceChildren();container.hidden=!raw;if(!raw)return;
 const heading=document.createElement('h2');heading.textContent=raw.kind==='css-distance-race'?'Quotient compilation':'Compilation and execution';container.append(heading);
 const flow=document.createElement('div');flow.className='compilation-flow';container.append(flow);
 const stage=(label,value,scope)=>{const node=document.createElement('div');node.className='compilation-stage';const name=document.createElement('span');name.textContent=label;const count=document.createElement('strong');count.textContent=value;const detail=document.createElement('p');detail.className='muted';detail.textContent=scope;node.append(name,count,detail);flow.append(node);};
 if(raw.kind==='hadamard-race'){
  stage('Source rows',(2**Math.floor(raw.block_order/2)).toLocaleString(),'Normalized symmetric circulant rows');
  if(raw.general_equality)stage('Distinct constraint rows',symmetricCorrelationSource(raw.block_order).rows.length.toLocaleString(),'Exact feature equality; original rows retained for witness reconstruction');
  stage('Admitted transformations',String(raw.results?.reduce((n,r)=>n+r.events.length,0)||0),'Generic additive join or checked row identity; see individual certificate structures');
  stage('Constructed matrix',`${raw.order} × ${raw.order}`,'Complete matrix certificate, not a root taken from a larger matrix');
 }else if(raw.kind==='repair-helper-race'){
  stage('Helper-choice blocks',String(raw.model.families.length),'Compiled from the supplied XOR topology');
  stage('Represented supports',`2^${raw.repair.levels}`,'Exact support family; not explicitly enumerated during compilation');
  stage('Learned cost bounds',String(raw.results?.reduce((n,r)=>n+r.discoveries.length,0)||0),'Evolve discovers lower bounds; it does not discover this supplied topology');
 }else if(['css-distance-race','css-distance-run'].includes(raw.kind)){
  const arm=raw.results?.find(r=>r.arm==='evolved');stage('Source coordinates',String(raw.model.physical[0].length),'Original support-root domain');
  stage('Orbit representatives',String(arm?.state.representatives??'—'),'Quotient of root anchors under independently checked source automorphisms');
  stage('Roots actually solved',String(arm?.state.roots_solved??'—'),'Representatives use the existing CSS distance kernel');
  const groups=coordinateOrbits(raw.model.physical[0].length,(arm?.events||[]).map(e=>e.receipt.proposal.images)),owners=Array(raw.model.physical[0].length);groups.forEach((g,j)=>g.forEach(i=>owners[i]=j));
  const mapHeading=document.createElement('h3');mapHeading.textContent='Source coordinates → quotient roots';const canvas=document.createElement('canvas');canvas.tabIndex=0;canvas.style.cssText='width:100%;display:block;user-select:none;touch-action:pan-y';canvas.setAttribute('aria-label','Coordinate orbits. Hover to preview; click to retain selection. Arrow keys move selection. Outlined cells are representatives.');const detail=document.createElement('p');detail.className='muted';container.append(mapHeading,canvas,detail);let pinned=0,hover=null,cols=1,cell=18;
  const draw=()=>{const width=Math.max(200,Math.floor(canvas.clientWidth)),ratio=devicePixelRatio||1;cols=Math.max(1,Math.floor(width/cell));const height=Math.ceil(owners.length/cols)*cell;canvas.width=width*ratio;canvas.height=height*ratio;canvas.style.height=height+'px';const ctx=canvas.getContext('2d');ctx.scale(ratio,ratio);const selected=hover??pinned;const css=getComputedStyle(document.documentElement),token=(name,fallback)=>css.getPropertyValue(name).trim()||fallback;const series=['--eg-d1','--eg-d2','--eg-d3','--eg-d4','--eg-d5','--eg-d6'].map(name=>token(name,'#225899')),ink=token('--eg-text','#1d1b18'),rule=token('--eg-muted','#736d63');for(let i=0;i<owners.length;i++){const group=owners[i],x=i%cols*cell,y=Math.floor(i/cols)*cell;ctx.globalAlpha=selected===undefined||selected===null||owners[selected]===group?1:.35;ctx.fillStyle=series[group%series.length];ctx.fillRect(x+2,y+2,cell-4,cell-4);ctx.globalAlpha=1;if(i===groups[group][0]||i===selected){ctx.strokeStyle=i===selected?ink:rule;ctx.lineWidth=1;ctx.strokeRect(x+1.5,y+1.5,cell-3,cell-3);}}const group=groups[owners[selected]];detail.textContent=`Coordinate ${selected} → root ${group[0]} · orbit of ${group.length} coordinates · ${raw.model.physical.filter(row=>row[selected]).length} parity checks. Outlines mark representatives; click to retain the preview.`;};
  const at=e=>{const r=canvas.getBoundingClientRect();const col=Math.floor((e.clientX-r.left)/cell);if(col<0||col>=cols)return null;const i=Math.floor((e.clientY-r.top)/cell)*cols+col;return i>=0&&i<owners.length?i:null;};canvas.onpointermove=e=>{hover=at(e);draw();};canvas.onpointerleave=()=>{hover=null;draw();};canvas.onclick=e=>{pinned=at(e)??pinned;hover=null;draw();};canvas.onkeydown=e=>{const step={ArrowLeft:-1,ArrowRight:1,ArrowUp:-cols,ArrowDown:cols}[e.key];if(step){e.preventDefault();pinned=Math.max(0,Math.min(owners.length-1,pinned+step));hover=null;draw();}};container.quotientResize?.disconnect();container.quotientResize=new ResizeObserver(draw);container.quotientResize.observe(canvas);draw();
  if(Number.isFinite(raw.source_preparation_ms)){const shared=document.createElement('p');shared.className='muted';shared.textContent=`Shared source checking and hashing: ${raw.source_preparation_ms.toFixed(1)} ms, ${raw.timing_scope==='ready-worker'?'excluded from race clocks (setup)':'included in both race clocks'}.`;container.append(shared);}
  const timing=document.createElement('table');timing.innerHTML='<thead><tr><th>Execution</th><th>Preparation</th><th>Admission</th><th>Solve calls</th></tr></thead>';const body=document.createElement('tbody');for(const result of raw.results||[]){const row=document.createElement('tr');for(const value of [result.arm==='baseline'?'Search without Evolve':raw.warm_start?'Learned symmetries · discovery off':'Evolve',...['preparation_ms','admission_ms','solve_calls_ms'].map(key=>Number.isFinite(result[key])?result[key].toFixed(1)+' ms':'—')]){const cell=document.createElement('td');cell.textContent=value;row.append(cell);}body.append(row);}timing.append(body);container.append(timing);const scope=document.createElement('p');scope.className='muted';scope.textContent=(raw.warm_start?.compiled_provider_reused?'Both arms reuse loaded providers and start with fresh solve workspaces. ':'')+`Timings include Worker round trips. Progress, reduction adoption and time-budget checks occur at ${raw.results?.some(r=>Object.hasOwn(r.state,'root_branches_total'))?'frontier-branch':'support-root'} boundaries.`;container.append(scope);


 }else if(raw.kind==='hadamard-race'){
  const evolved=raw.results.find(r=>r.arm==='evolved'),events=evolved?.events||[];
  stage('Source rows',Math.pow(2,Math.floor(raw.block_order/2)).toLocaleString(),'Normalized symmetric circulant rows; features computed from source entries');
  stage('Checked row relations',String(events.length),events.length?'Independent row check → provider admission → row-energy filter':'No row relation admitted in this trace');
  stage('Search work',`${Number(evolved?.state.tested||0).toLocaleString()} checked`,`${Number(evolved?.state.pruned||0).toLocaleString()} candidate quadruples excluded by the active filter`);
  const p=document.createElement('p');p.className='muted';p.textContent=raw.warm_start?'The retained identity was rechecked before the first search step. Discovery was off; the full matrix was constructed again.':'The identity filters the existing search at its current cursor. This is checked filtering within a construction family, not a quotient of all possible Hadamard matrices.';container.append(p);
 }else if(raw.kind==='repair-helper-race'){
  const evolved=raw.results[1],events=evolved?.discoveries||[],last=events.at(-1);
  stage('Source helper alternatives',raw.model.families.reduce((n,f)=>n+f.length,0).toLocaleString(),`${raw.model.families.length} required choice groups from the loaded XOR repair topology`);
  stage('Admitted cost bounds',String(events.length),last?`Latest bound: transfer cost ≥ ${last.charges.reduce((n,x)=>n+x,0)} units; each charge checked against every source alternative`:'No cost bound admitted');
  stage('Search pruning',Number(evolved?.state.bound_prunes||0).toLocaleString(),'Branches rejected by the active checked cost bound');
  const p=document.createElement('p');p.className='muted';p.textContent=raw.warm_start?'Retained bounds were rechecked before the first decision. Discovery was off; no prior helper selection or optimum was reused.':'The provider lowers admitted per-group charges to its existing branch-and-bound consumer. The precompiled XOR topology is separate from learned cost bounds.';container.append(p);
 }else if(raw.model?.families){
  const total=raw.model.families.reduce((n,f)=>n+f.length,0),structure=raw.structure_evidence,bounds=raw.bound_compilation,last=raw.samples?.at(-1);
  stage('Source alternatives',total.toLocaleString(),`${raw.model.families.length} jobs; ${structure?.removed_options||0} duplicate or dominated alternatives ${raw.query_domain?'recognized; original-source table retained':'removed'}`);
  stage('Checked rules → active rules',`${bounds?.admitted_rules??raw.live_evidence?.length??0} → ${bounds?.active_rules??'—'}`,'Exact upper envelope compiled for the loaded query domain');
  stage('Query outcomes',`${raw.queries?.length||0} solved · ${raw.inferred_queries?.length||0} reused`,`${last?.eliminated||0} excluded by checked bounds; ${last?.remaining||0} unresolved`);
  if(raw.query_domain){const p=document.createElement('p');p.className='muted';p.textContent=`Capacity table built once per arm · Evolve: ${raw.query_domain.build_ms.toFixed(1)} ms, ${Number(raw.query_domain.surface_updates).toLocaleString()} updates, ${raw.query_domain.queries} lookups · Search without Evolve: ${(raw.baseline?.query_domain?.build_ms??0).toFixed(1)} ms, ${raw.baseline?.query_domain?.queries??0} lookups. Construction is included in race time; every lookup is within the declared capacity maxima.`;container.append(p);}
  if(structure){const p=document.createElement('p');p.className='muted';p.textContent=`${structure.distinct_blocks} equivalent choice-block classes recognized. Multiplicity quotient execution is not used in this run; the native DP already merges equal resource states.`;container.append(p);}
 }
}

export function verifyIndependentFitCertificate(model,certificate){
 if(certificate.kind!=='independent-choice-minimum.v1')throw Error('Unknown independent-choice certificate');
 const floors=model.capacities.map((_,r)=>model.families.reduce((sum,f)=>sum+Math.min(...f.map(o=>o[r])),0));
 const charges=model.families.map(f=>Math.min(...f.map(o=>o.reduce((s,x)=>s+x,0))));
 const exact=value=>{
  if(typeof value==='number'&&Number.isSafeInteger(value)&&value>=0)return BigInt(value);
  if(typeof value==='string'&&/^(0|[1-9][0-9]*)$/.test(value))return BigInt(value);
  throw Error('Invalid exact certificate integer');
 };
 const equal=(expected,actual)=>Array.isArray(actual)&&actual.length===expected.length&&expected.every((x,i)=>BigInt(x)===exact(actual[i]));
 if(floors.some((v,r)=>v<model.capacities[r])||!equal(floors,certificate.minimum_loads))throw Error('Capacity couples independent choices');
 if(!equal(charges,certificate.family_minima))throw Error('Wrong independent family minima');
 const total=charges.reduce((s,x)=>s+x,0);
 // Compilation can deduplicate or dominate options. Work counters are not a
 // proof claim; optimum and coordinate bounds are replayed on the full source.
 if(!Number.isSafeInteger(total)||BigInt(total)!==exact(certificate.minimum_total))throw Error('Wrong independent minimum summary');

 return total;
}
