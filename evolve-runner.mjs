import {ALLOCATION_RUN_FORMAT,AllocationRunJournal,prepareAllocationRun,bindAllocationRun,replayAllocationRun,projectAllocationRun,allocationFamilySource,allocationForwardStart,allocationForwardRequest,allocationForwardCheckpoint,NONE} from './allocation-run-dense.mjs';
import {prepareSharedSurface} from './shared-surface-client.mjs';
import {computeWorkerConfiguration,releaseOtherIdleResources} from './css-thread-broker.mjs';
import {supportsAllocationSurface,runAllocationSpecialization} from './allocation-specialized.mjs';
import {admitStructure,admitAllocationRepresentation} from './structural-discovery.mjs';
import {proposeRegions,admitRegion,admitScheduleWitness,closeCapacityQuery,compileCapacityBounds,proposeCapacityProbe} from './capacity-reduction.mjs';
import {sha256} from './vendor/noble-hashes/sha2.js';
import {runAbortableRace,SchedulingApplication,readyWorkerRace,problemSetupTimings,abortable,waitForDiscoveryWorker,isAdmissionRejection} from './application-client.js';
import {admitBound} from './capacity-reduction.mjs';
import {admitCover,coverFormula} from './cover-theorems.mjs';
export const ALLOCATION_CLOCK_SCOPE='complete dense output; JSON conversion and independent checking outside';
const encode=new TextEncoder();
const digest=async value=>Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',encode.encode(JSON.stringify(value)))),x=>x.toString(16).padStart(2,'0')).join('');
const hashReceipt=value=>Array.from(sha256(encode.encode(JSON.stringify(value))),x=>x.toString(16).padStart(2,'0')).join('');
async function runReductionComparisonOwned(model,{target=36,steps=17,structural=false,priorKnowledge=null,continueDiscovery=false,onProgress=()=>{},onPreparation=()=>{},initialRepresentation="auto",queryDomain="auto",specializedComparison="auto",readoutBatchSize=8,parallelTables=true,tableThreads=null,phaseTimings=false,denseReadouts=true,compiled=false,kernelThreads=1,onTiming=()=>{},signal}={}){
 if(compiled&&(!priorKnowledge||continueDiscovery||!denseReadouts))throw Error('Compiled rerun requires retained proofs, dense readouts and discovery off');
 if(![1,4].includes(kernelThreads))throw Error('Compiled table worker count must be one or four');
 if(tableThreads!==null&&(!Number.isInteger(tableThreads)||tableThreads<1||tableThreads>4))throw Error('Invalid allocation thread count');
 if(model.kind!=='resource-allocation'||model.capacities.length!==3||!Number.isInteger(steps)||steps<3||steps>33)throw Error('This comparison supports three-resource allocation with 3–33 grid steps');
 if(!Number.isInteger(readoutBatchSize)||readoutBatchSize<1||readoutBatchSize>16)throw Error('Readout batch size must be 1–16');
 if(!['auto','reference'].includes(specializedComparison))throw Error('Unknown specialized comparison policy');
 if(!['auto','off'].includes(queryDomain))throw Error('Unknown query domain policy');
 if(!['auto','general'].includes(initialRepresentation))throw Error('Unknown initial representation policy');
 if(!denseReadouts)throw Error('Complete allocation runs require binary readouts');
 const originalModelBytes=encode.encode(JSON.stringify(model));
 model=structuredClone(model);model.query={target,mode:'evaluate'};
 const axis=b=>[...new Set(Array.from({length:steps},(_,i)=>Math.round(Math.min(0xffffffff,Math.max(8,2*b))*i/(steps-1))))];
 const x=axis(model.capacities[0]),y=axis(model.capacities[1]);const grid=x.flatMap(a=>y.map(b=>[a,b,model.capacities[2]]));
 const order=grid.map((_,i)=>i);
 if(structural)order.sort((i,j)=>grid[i].reduce((n,x,r)=>n+Math.abs(x-model.capacities[r]),0)-grid[j].reduce((n,x,r)=>n+Math.abs(x-model.capacities[r]),0)||i-j);
 const runSource=prepareAllocationRun(originalModelBytes,{target,x,y,grid}),originalFamilyBytes=allocationFamilySource(model.families);
 const spec=await digest({model,target,x,y}),evidence=[],seen=new Set();
 if(spec!==runSource.specDigest)throw Error('Allocation source preparation mismatch');
 let baselinePublisher=null,specializedArtifact=null;
 const rawTrace=arm=>({schema:'ergodis.progress.v1',clock_scope:ALLOCATION_CLOCK_SCOPE,run_id:crypto.randomUUID(),spec_sha256:spec,scope:`${model.families.length}-job resource allocation; target ${target}; ${grid.length} finite capacity configurations`,unit:'capacity configurations',model,target,grid:{x,y,fixed:model.capacities[2]},arm,initial_states:String(grid.length),samples:[]});
 const baseline=rawTrace('baseline'),evolved=rawTrace('evolved');evolved.discovery=[];evolved.discovery_mode='feedback-driven-cover-and-weight-grammar';let baselineAnswers=[],evolvedAnswers=[];
 const retained=priorKnowledge?structuredClone({spec_sha256:priorKnowledge.spec_sha256,run_id:priorKnowledge.run_id,live_evidence:priorKnowledge.live_evidence,structure_evidence:priorKnowledge.structure_evidence,bound_compilation:priorKnowledge.bound_compilation}):null;
 if(retained&&(retained.spec_sha256!==spec||!Array.isArray(retained.live_evidence)||retained.live_evidence.length>4096))throw Error('Learned reductions do not match this model and query grid');
 // Evidence IDs are assigned without encoding receipts while either arm races.
 // Resolve their SHA-256 links only after both clocks have stopped.
 const pendingReceipts=new Map(),prefix='pending:'+crypto.randomUUID()+':';
 const receiptHash=value=>{const id=prefix+pendingReceipts.size;pendingReceipts.set(id,value);return id;};
 const resolvedReceipts=new Map();
 const resolveReceipt=value=>{
  if(value instanceof Uint8Array)return Array.from(value);
  if(typeof value==='string'&&pendingReceipts.has(value)){
   if(!resolvedReceipts.has(value))resolvedReceipts.set(value,hashReceipt(resolveReceipt(pendingReceipts.get(value))));
   return resolvedReceipts.get(value);
  }
  if(Array.isArray(value))return value.map(resolveReceipt);
  if(value&&typeof value==='object')return Object.fromEntries(Object.entries(value).map(([key,item])=>[key,resolveReceipt(item)]));
  return value;
 };
 if(retained)for(const receipt of [...retained.live_evidence,...(retained.structure_evidence?[retained.structure_evidence]:[])]){const {sha256,...body}=receipt;if(receipt.spec_sha256!==spec||hashReceipt(body)!==sha256)throw Error('Retained proof digest or source mismatch');}
 const checkStop=()=>{if(signal?.aborted)throw new DOMException('Comparison stopped','AbortError');};
 async function execute(trace,useReductions){
  const phases=phaseTimings?{publication_ms:0,witness_replay_ms:0,region_proofs_ms:0,admission_ms:0,query_reuse_ms:0}:null;
  if(phases)trace.phase_timings=phases;
  let journal,solvedEvents,pendingHolds,structureEvent=NONE,structuredFamilyBytes=null,forwardRun=0;
  let start,supportsRepresentation=false,domainEligible=false,domainReady=false,domainBatch=false;const pendingDomain=new Map();const problemStarted=performance.now(),app=new SchedulingApplication(model);let discoveryWorker=null,sharedSurface=null;
  const state=new Uint8Array(grid.length);let visited=0,eliminated=0,processed=0,lastTime=-1,activeQueries=0,reuseBatch=null;trace.reuse_evidence=[];
  const emit=(reduction=null,completedAt=null)=>{const phaseStart=phases?performance.now():0;if(reuseBatch){const receipt={spec_sha256:spec,kind:'capacity-answer-reuse.v1',queries:reuseBatch},hash=receiptHash(receipt);trace.reuse_evidence.push({...receipt,sha256:hash});reduction={id:`${reuseBatch.length} answers reused`,kind:'answer-reuse',status:'admitted',evidence:hash};reuseBatch=null;}const now=completedAt??(performance.now()-start)/1000;if(now<lastTime)throw Error('Monotonic clock moved backwards');lastTime=now;const s={sequence:trace.samples.length,elapsed_s:now,visited:String(visited),eliminated:String(eliminated),remaining:String(grid.length-visited-eliminated),processed:String(processed),active_queries:activeQueries};if(reduction)s.reduction=reduction;trace.samples.push(s);onProgress({trace:evolved.samples.length?evolved:trace,baseline,phase:'race',evidence});if(phases)phases.publication_ms+=performance.now()-phaseStart;};
  const solveOrder=[...order];let nextSolve=0,checkedStructure=null,readyRepresentation=null;const observations=[],regions=[],witnesses=[];trace.witness_evidence=[];trace.closure_evidence=[];trace.inferred_queries=[];trace.region_evidence=[];const liveRules=[],compiledBounds=compileCapacityBounds(model,grid),preparedRules=new Map();let preparedStructure=null,retainedPreparationMs=0,availableRules=0;trace.live_adoptions=[];trace.representation_adoptions=[];trace.representation_decisions=[];trace.initial_representation_policy=initialRepresentation;trace.queries=[];
  async function ensureDomain(){
   if(domainReady)return;
   const began=performance.now();if(phases)phases.domain_start_offset_ms=began-start;checkStop();let current=await app.startAllocationDomain(maxima);
   // Fixed source-layer batches keep page scheduling out of work dispatch.
   const layers=8;
   trace.query_domain={readout_batch_size:domainBatch?readoutBatchSize:1,maxima:current.maxima,shape:current.representation_shape,table_layout:current.table_layout,parallel_workers:current.parallel_workers??1,source:current.family_substitution?'checked-family-substitution':'original',family_substitution:current.family_substitution,surface_updates:'0',queries:0,build_ms:0};
   while(current.state==='yielded'){
    checkStop();const t=performance.now();current=await app.advanceAllocationDomain(layers);
    trace.query_domain.surface_updates=current.surface_updates;trace.query_domain.completed_layers=current.completed_layers;trace.query_domain.build_ms=performance.now()-began;
    // Construction is measured work, not resolved capacity queries.
    if(performance.now()-t>8||current.state==='complete')emit();
   }
   if(current.state!=='complete')throw Error('Capacity domain did not complete');
   domainReady=true;
  }
  async function solveBatch(limit){let count=0;while(nextSolve<grid.length&&count<limit){const i=solveOrder[nextSolve++];
    checkStop();if(state[i]&&!pendingDomain.has(i))continue;
    if(useReductions&&!pendingDomain.has(i)){const phaseStart=phases?performance.now():0;const cell=compiledBounds.at(i),closure=closeCapacityQuery(model,grid[i],witnesses,cell.rule?[{upper:()=>cell.upper,hash:cell.rule.hash}]:[]);if(closure){journal.closure(i,witnesses.find(w=>w.hash===closure.witness).event,closure.upper?liveRules.find(r=>r.hash===closure.upper).event:NONE,closure.witness_prefix??NONE,closure.scheduled);const receipt={spec_sha256:spec,query_index:i,...closure},hash=receiptHash(receipt);if(phases)phases.query_reuse_ms+=performance.now()-phaseStart;trace.closure_evidence.push({...receipt,sha256:hash});evolvedAnswers[i]=closure.scheduled;state[i]=1;visited++;count++;trace.inferred_queries.push({query_index:i,scheduled:closure.scheduled,evidence:hash,method:'witness-and-source-bound'});(reuseBatch??=[]).push(trace.inferred_queries.at(-1));continue;}if(phases)phases.query_reuse_ms+=performance.now()-phaseStart;}
    if(useReductions&&!pendingDomain.has(i)){const phaseStart=phases?performance.now():0;const region=regions.find(r=>r.bound.contains(grid[i]));if(phases)phases.query_reuse_ms+=performance.now()-phaseStart;if(region){journal.regionOutcome(i,region.event,region.bound.scheduled);evolvedAnswers[i]=region.bound.scheduled;state[i]=1;visited++;count++;trace.inferred_queries.push({query_index:i,scheduled:region.bound.scheduled,evidence:region.hash,method:'equal-endpoint-region'});(reuseBatch??=[]).push(trace.inferred_queries.at(-1));continue;}}
    if(reuseBatch)emit();if(!pendingHolds[i])pendingHolds[i]=journal.hold(44+16*model.families.length);if(state[i]!==3){state[i]=3;activeQueries++;}
    const queryStart=performance.now(),timing={query_index:i,execute_calls:0,execute_ms:0,bound_selection_ms:0};
    const queryStructureEvent=useReductions&&checkedStructure?structureEvent:NONE;
    const next={...model,families:useReductions&&checkedStructure?checkedStructure.families:model.families,capacities:grid[i]};timing.structural_reduction=useReductions&&checkedStructure?trace.structure_evidence.sha256:null;
    const answer=domainEligible?await (async()=>{
     await ensureDomain();checkStop();
     if(!pendingDomain.has(i)){
      const indices=[i],batchLimit=readoutBatchSize-pendingDomain.size;
      if(batchLimit<1)throw Error('Capacity readout buffer exhausted');
      if(domainBatch)for(let pos=nextSolve;pos<solveOrder.length&&indices.length<batchLimit;pos++){
       const j=solveOrder[pos];if(state[j])continue;
       if(useReductions){const cell=compiledBounds.at(j);if(closeCapacityQuery(model,grid[j],witnesses,cell.rule?[{upper:()=>cell.upper,hash:cell.rule.hash}]:[])||regions.some(r=>r.bound.contains(grid[j])))continue;}
       indices.push(j);
      }
      if(indices.length>1){const bytes=44+16*model.families.length;journal.hold(bytes*(indices.length-1),indices.length-1);for(let k=1;k<indices.length;k++){const j=indices[k];pendingHolds[j]=bytes;state[j]=3;activeQueries++;}}
      const t=performance.now(),current=domainBatch?await app.queryAllocationDomainBatch(indices.map(j=>grid[j]),target):await app.queryAllocationDomain(grid[i],target);
      checkStop();timing.execute_calls=1;timing.execute_ms=performance.now()-t;timing.batch_size=indices.length;
      const results=domainBatch?current.results:[current.result];
      if(current.state!=='complete'||!Array.isArray(results)||results.length!==indices.length||results.some(r=>!r?.complete))throw Error('Capacity domain batch failed');
      indices.forEach((j,k)=>pendingDomain.set(j,results[k]));trace.query_domain.max_buffered_answers=Math.max(trace.query_domain.max_buffered_answers??0,pendingDomain.size);trace.query_domain.queries=Number(current.queries);
      trace.query_domain.readout_calls=(trace.query_domain.readout_calls??0)+1;
     }
     timing.work_units='0';timing.surface_updates='0';timing.initial_representation=timing.final_representation='capacity-domain';timing.structural_reduction=null;
     const answer=pendingDomain.get(i);pendingDomain.delete(i);return answer;
    })():await (async()=>{
     const runId=++forwardRun;
     const call=async data=>{const started=performance.now();const bytes=await app.session.executeReadout('allocation-forward-binary',data,1,undefined,app.ioCapacity()+1024);const result=allocationForwardCheckpoint(bytes,target);timing.execute_calls++;timing.execute_ms+=performance.now()-started;timing.work_units=result.work_units;return result;};
     let current=await call(allocationForwardStart(initialRepresentation==='auto'&&supportsRepresentation?26:20,runId,target,grid[i],useReductions&&checkedStructure?structuredFamilyBytes:originalFamilyBytes));
     timing.initial_representation=current.representation;let representationAttempted=false;
     while(current.state==='yielded'){
      checkStop();
      if(useReductions&&supportsRepresentation&&readyRepresentation&&!representationAttempted&&current.representation!=='budget-envelope'){
       representationAttempted=true;let shape=current.representation_shape;
       if(!shape)try{shape=admitAllocationRepresentation(next,grid[i],readyRepresentation);}catch{}
       const profitable=shape&&shape.estimated_surface_updates<=Math.max(0,shape.estimated_general_scan-Number(current.work_units));
       if(!profitable){trace.representation_decisions.push({query_index:i,status:'deferred',reason:'Estimated build cost exceeds remaining general scan work'});}
       else {const before=current,input=allocationForwardRequest(25,runId,Number(current.applied_epoch)+1,readyRepresentation);let held=true;journal.hold(56);
       try{
        current=await call(input);
        if(current.run!==before.run||current.work_units!==before.work_units||current.surface_updates!=='0'||current.representation!=='budget-envelope'||current.switch_strategy!=='restart-query')throw Error('Invalid representation adoption');
        const receipt={spec_sha256:spec,query_index:i,proposal:readyRepresentation,source_reduction:timing.structural_reduction,shape:current.representation_shape,strategy:current.switch_strategy,prior_general_work:current.work_units,elapsed_s:(performance.now()-start)/1000};
        journal.release(56);held=false;journal.representation(i,timing.structural_reduction?queryStructureEvent:NONE,current.representation_shape,current.work_units);
        const hash=receiptHash(receipt);trace.representation_adoptions.push({...receipt,sha256:hash});
        emit({id:'Budget-envelope representation · restart query',kind:'representation-switch',status:'admitted',evidence:hash});
       }catch(error){if(!isAdmissionRejection(error))throw error;trace.representation_adoptions.push({query_index:i,status:'rejected',reason:error.message});}finally{if(held)journal.release(56);}
       }
      }
      if(useReductions&&current.representation!=='budget-envelope'){
       const selectionStart=performance.now();
       // The cold compiler caches the winning admitted proof for this query.
       const cell=compiledBounds.at(i),ready=cell.rule&&cell.rule.epoch>Number(current.applied_epoch)&&cell.upper<current.upper?cell.rule:null;
       timing.bound_selection_ms+=performance.now()-selectionStart;
       if(ready){
        const input=allocationForwardRequest(22,runId,ready.epoch,journal.eventBytes(ready.event));
        const before=current;current=await call(input);
        if(current.run!==before.run||current.work_units!==before.work_units)throw Error('Live admission restarted or advanced the search');
        trace.live_adoptions.push({query_index:i,run:current.run,epoch:current.applied_epoch,evidence:ready.hash,work_units:current.work_units,previous_upper:before.upper,upper:current.upper,incumbent:current.incumbent,complete:current.state==='complete',elapsed_s:(performance.now()-start)/1000});
        emit();
       }
      }
      if(current.state==='yielded')current=await call(allocationForwardRequest(21,runId,65536));
     }
     if(current.state!=='complete')throw Error('Query did not complete');
     timing.final_representation=current.representation;timing.surface_updates=current.surface_updates;return current.result;
    })();
    timing.elapsed_ms=performance.now()-queryStart;timing.scheduled=answer.scheduled;trace.queries.push(timing);
    journal.release(pendingHolds[i]);pendingHolds[i]=0;
    const solvedEvent=journal.solved(i,timing.structural_reduction?queryStructureEvent:NONE,answer);solvedEvents[i]=solvedEvent;
    (useReductions?evolvedAnswers:baselineAnswers)[i]=answer.scheduled;
    if(useReductions){const phaseStart=phases?performance.now():0;const witness=admitScheduleWitness(model,answer.assignment);if(witness.scheduled!==answer.scheduled||!witness.fits(grid[i]))throw Error('Returned schedule disagrees with its source witness');const receipt={spec_sha256:spec,query_index:i,assignment:witness.assignment,scheduled:witness.scheduled,loads:witness.loads},hash=receiptHash(receipt);witnesses.push({bound:witness,hash,event:solvedEvent});trace.witness_evidence.push({...receipt,sha256:hash});if(phases)phases.witness_replay_ms+=performance.now()-phaseStart;}
    if(useReductions){const phaseStart=phases?performance.now():0;const next={index:i,capacity:grid[i],scheduled:answer.scheduled};for(const proposal of proposeRegions(observations,next)){const bound=admitRegion(model,grid,evolvedAnswers,proposal),receipt={spec_sha256:spec,proposal,scheduled:bound.scheduled},hash=receiptHash(receipt);regions.push({bound,hash,event:journal.region(solvedEvents[proposal.lower],solvedEvents[proposal.upper],bound.scheduled)});trace.region_evidence.push({...receipt,sha256:hash});}observations.push(next);if(phases)phases.region_proofs_ms+=performance.now()-phaseStart;}
    state[i]=1;activeQueries--;visited++;processed++;count++;emit();
    if(useReductions&&(!domainEligible||pendingDomain.size===0))discoveryWorker?.postMessage({type:'frontier',indices:Array.from(state,(v,j)=>v===0||v===3?j:-1).filter(j=>j>=0)});
   }
   if(reuseBatch)emit();
  }
  const compilationMs=performance.now()-problemStarted;
  try{
   if(compiled&&useReductions)app.preparationIoCapacity=()=> (32<<20)-1024;
   app.signal=signal;app.onPreparation=onPreparation;app.threads=compiled&&useReductions?0:threadCount;await app.prepare();trace.search_threads=threadCount||1;trace.provider_payload_sha256=app.session.payload;supportsRepresentation=app.session.descriptor?.execution_contract?.readouts?.some(r=>r.id===26&&r.name==='start-allocation-auto')??false;trace.representation_capability=supportsRepresentation;
   domainEligible=queryDomain==='auto'&&initialRepresentation==='auto'&&supportsAllocationSurface(model,maxima)&&app.session.descriptor?.execution_contract?.readouts?.some(r=>r.id===27&&r.name==='start-allocation-domain');
   app.denseDomain=Boolean(denseReadouts&&domainEligible);
   if(app.denseDomain&&!app.session.descriptor.execution_contract.readouts.some(r=>r.name==='allocation-domain-dense'))throw Error('Scheduling provider needs dense domain readouts; refresh its runtime');
   trace.result_format=ALLOCATION_RUN_FORMAT;trace.provider_readout_format=app.denseDomain?'allocation-domain-dense.le.v1':'allocation-forward-checkpoint.le.v1';
   const bindingStarted=performance.now();await bindAllocationRun(app,runSource);trace.run_binding_preparation_ms=performance.now()-bindingStarted;app.session.problemPreparationMs+=trace.run_binding_preparation_ms;if(!useReductions)baselinePublisher=app;
   domainBatch=domainEligible&&app.session.descriptor.execution_contract.readouts.some(r=>r.name==='query-allocation-domain-batch');
   trace.query_domain_policy=domainEligible?'shared-capacity-domain':'per-query';
   if(compiled&&useReductions){
    if(!domainEligible)throw Error('This source cannot compile the original shared-table policy');
    sharedSurface=await prepareSharedSurface(app,{model,maxima,target,spec,prior:retained,threads:kernelThreads,diagnostics:phaseTimings,signal});
    trace.compilation=sharedSurface.compilation;trace.provider_readout_format='allocation-domain-dense.le.v1';
    app.startAllocationDomain=()=>sharedSurface.start();app.advanceAllocationDomain=layers=>sharedSurface.advance(layers);
    app.queryAllocationDomain=async(capacities,target)=>{const r=await sharedSurface.query([capacities],target);return {...r,result:r.results[0]};};
    app.queryAllocationDomainBatch=(capacities,target)=>sharedSurface.query(capacities,target);
   }
   if(useReductions&&(!retained||continueDiscovery)){discoveryWorker=new Worker('/ergodis/evolve-worker.mjs',{type:'module'});const ready=await waitForDiscoveryWorker(discoveryWorker,{signal,start:()=>discoveryWorker.postMessage({type:'warmup'})});trace.core_payload_sha256=ready.core;}
   if(useReductions&&retained){
    const began=performance.now();availableRules=retained.live_evidence.length;
    const activeIds=retained.bound_compilation?.active_evidence;
    if(Array.isArray(activeIds)&&activeIds.length){const selected=new Set(activeIds);retained.live_evidence=retained.live_evidence.filter(r=>selected.has(r.sha256));}
    if(retained.structure_evidence)preparedStructure=admitStructure({families:model.families,dimensions:model.capacities.length,readout:'max-cardinality'},retained.structure_evidence.proposal);
    const excluded=new Set();
    for(const receipt of retained.live_evidence){
     checkStop();const proposal=receipt.proposal,isCover=proposal.kind==='partition-resource-cover.v1';
     const bound=isCover?admitCover(model,proposal):admitBound(model,target,proposal);
     const upper=capacity=>sharedSurface?sharedSurface.ruleUpper(proposal,capacity):bound.upper(capacity);
     const liveReceipt={spec_sha256:spec,target,proposal,role:'original-job-count-upper-bound'},liveHash=receiptHash(liveReceipt);
     const rule={epoch:preparedRules.size+1,proposal,upper,hash:liveHash};compiledBounds.add(rule);
     const fresh=grid.map((capacity,i)=>!excluded.has(i)&&compiledBounds.at(i).rule===rule&&compiledBounds.at(i).upper<target?i:-1).filter(i=>i>=0);
     fresh.forEach(i=>excluded.add(i));
     preparedRules.set('retained:'+receipt.sha256,{rule,liveReceipt,fresh,summary:compiledBounds.summary()});
    }
    retainedPreparationMs=performance.now()-began;
   }
   if(sharedSurface)trace.compiled_readiness=await sharedSurface.markReady();
   start=await raceGate.ready(app.session);if(phases){phases.gate_observed_offset_ms=performance.now()-start;phases.gate_epoch_ms=performance.timeOrigin+start;}trace.operation_timing=sharedSurface?sharedSurface.beginMeasurements():app.session.beginMeasurements();trace.operation_timing.clock='Worker operation wall time; page end-to-end race time reported separately';onTiming({arm:trace.arm,active:true});journal=new AllocationRunJournal(useReductions?1:0);solvedEvents=new Uint32Array(grid.length).fill(NONE);pendingHolds=new Uint32Array(grid.length);Object.assign(trace,problemSetupTimings([app.session],compilationMs));trace.timing_scope='ready-worker';trace.retained_preparation_ms=retainedPreparationMs;trace.setup_ms+=retainedPreparationMs;trace.other_setup_ms+=retainedPreparationMs;trace.readiness=app.session.readiness;checkStop();emit();
   if(useReductions){
    evolved.execution_mode=retained?'retained-rules-without-discovery-worker':'independent-solve-and-discovery-workers';if(retained)evolved.discovery_mode=continueDiscovery?'retained-then-feedback-driven':'retained-only';evolved.promotion_scope='active-search-and-queued-capacity-queries';
    const ancestry=new Map();
    const discovering=new Promise((resolve,reject)=>{
     if(!retained||continueDiscovery){discoveryWorker.onerror=e=>reject(Error(e.message));discoveryWorker.onmessageerror=()=>reject(Error('Unreadable discovery response'));}
     const receive=({data})=>{
      const phaseStart=phases?performance.now():0;
      try{
       checkStop();
       if(data.type==='error')throw Error(data.error);
       if(data.type==='ready'){trace.core_payload_sha256=data.core;emit();return;}
       if(data.type==='exhausted'){trace.discovery_exhausted={candidates:data.candidates,round:data.round};return;}
       if(data.type==='idle'){trace.discovery_rounds=data.round;return;}
       if(data.type==='done'){evolved.discovery_complete=true;evolved.discovery_elapsed_s=(performance.now()-start)/1000;emit();resolve();return;}
       if(data.type==='query-probe'){
        const {index}=data.proposal;if(!Number.isInteger(index)||index<0||index>=grid.length)throw Error('Invalid discovery query');
        const position=solveOrder.indexOf(index,nextSolve);if(position>=0){solveOrder.splice(position,1);solveOrder.splice(nextSolve,0,index);}
        trace.discovery_probe={...data.proposal,scope:'Source-derived query ordering only; the answer is solved normally'};return;
       }
       if(data.type==='representation'){readyRepresentation=data.proposal;trace.representation_proposal={proposal:data.proposal,status:'proposed',scope:'Native source/query admission required'};return;}
       if(data.type==='structure'){
        const admittedStructure=(data.proposal===retained?.structure_evidence?.proposal?preparedStructure:null)??admitStructure({families:model.families,dimensions:model.capacities.length,readout:'max-cardinality'},data.proposal);
        structureEvent=journal.structure(data.proposal);checkedStructure=admittedStructure;structuredFamilyBytes=allocationFamilySource(checkedStructure.families);
        const receipt={spec_sha256:spec,proposal:data.proposal,removed_options:checkedStructure.removed,distinct_blocks:checkedStructure.classes.length,scope:domainEligible?'Equivalent-block discovery; source-bound capacity domain remains in use':'Equivalent-block discovery; checked option removals apply to subsequent queries'};
        trace.structure_evidence={...receipt,sha256:receiptHash(receipt)};emit();return;
       }
       const {event,proposal}=data;seen.add(event.key);evolved.discovery.push(event);
       if(!proposal){emit();return;}
       // Independent controller admission from immutable source options. Evolve's
       // score and claimed checker outcome never authorize skipped work.
       const isCover=proposal.kind==='partition-resource-cover.v1';
       const prepared=preparedRules.get(event.key);
       let rule,liveReceipt,fresh;
       if(prepared){({rule,liveReceipt}=prepared);rule.event=journal.bound(proposal);fresh=prepared.fresh.filter(i=>state[i]===0);trace.bound_compilation=prepared.summary;}
       else{
        const bound=isCover?admitCover(model,proposal):admitBound(model,target,proposal);
        const upper=capacity=>sharedSurface?sharedSurface.ruleUpper(proposal,capacity):bound.upper(capacity);
        liveReceipt={spec_sha256:spec,target,proposal,role:'original-job-count-upper-bound'};
        rule={epoch:liveRules.length+1,proposal,upper,hash:receiptHash(liveReceipt),event:journal.bound(proposal)};compiledBounds.add(rule);trace.bound_compilation=compiledBounds.summary();
        fresh=grid.map((capacity,i)=>state[i]===0&&compiledBounds.at(i).rule===rule&&compiledBounds.at(i).upper<target?i:-1).filter(i=>i>=0);
       }
       liveRules.push(rule);
       (trace.live_evidence??=[]).push({...liveReceipt,sha256:rule.hash});
       event.status=fresh.length?'admitted':'checked-no-gain';event.additional=fresh.length;
       if(fresh.length){
        if(fresh.some(i=>baselineAnswers[i]>=target))throw Error('Checked reduction disagrees with full-grid control');
        const {generation,key,parent}=event;
        const common={target,spec_sha256:spec,generation,origin:event.origin??(generation===0?'seed':'evolved')};
        const receipt=isCover?{rule:proposal.kind,...common,key,parent,parent_evidence:ancestry.get(parent)||null,proposal,excluded_indices:fresh}:{rule:'target-cheapest-resource-weight-bound.v1',...common,weights:proposal.weights,required:proposal.required,excluded_indices:fresh};
        // Publish atomically in this controller turn. In-flight queries (state 3)
        // finish normally and can never also be counted as eliminated.
        journal.exclude(rule.event,fresh);
        const hash=receiptHash(receipt);evidence.push({...receipt,sha256:hash});ancestry.set(key,hash);event.evidence=hash;event.promotion_delay_ms=Math.max(0,performance.timeOrigin+performance.now()-data.ready_at_ms);
        fresh.forEach(i=>state[i]=2);eliminated+=fresh.length;
        const label=isCover?(event.genome[0]===0?'Resource cover':event.genome[0]===1?'Hardware-affinity partition':event.genome[0]===2?'Option-family partition':'Joint resource bottleneck')+(event.genome[2]?' + integer slots':''):`Weights [${proposal.weights.join(', ')}], capacity ≥ ${proposal.required}`;
        emit({id:`${label} · g${generation}`,status:'admitted',evidence:hash});
       }else emit();
      }catch(e){reject(e);}finally{if(phases)phases.admission_ms+=performance.now()-phaseStart;}
     };
     if(retained){
      // Only proof proposals are carried forward. Neither arm receives prior
      // answers, solved regions, assignments, elapsed times or fitness scores.
      receive({data:{type:'query-probe',proposal:proposeCapacityProbe(grid)}});
      trace.warm_start={source_run_id:retained.run_id,available_rules:availableRules,rechecked_rules:retained.live_evidence.length,scope:'Retained proof proposals; no prior query answers',discovery_enabled:Boolean(continueDiscovery)};
      if(retained.structure_evidence)receive({data:{type:'structure',proposal:retained.structure_evidence.proposal}});
      for(const receipt of retained.live_evidence){const proposal=receipt.proposal,cover=proposal.kind==='partition-resource-cover.v1';receive({data:{type:'proposal',event:{key:'retained:'+receipt.sha256,parent:null,generation:0,origin:'retained',genome:cover?proposal.genome:proposal.weights,status:'checked',formula:cover?coverFormula(proposal):`Resource weights [${proposal.weights.join(', ')}]`},proposal,ready_at_ms:performance.timeOrigin+performance.now()}});}
     }
     if(retained&&!continueDiscovery){evolved.discovery_complete=true;resolve();}else{discoveryWorker.onmessage=receive;discoveryWorker.postMessage({model,target,grid,structural,...(retained&&continueDiscovery?{seeds:retained.live_evidence.map(r=>r.proposal.kind==='partition-resource-cover.v1'?{family:'cover',point:r.proposal.genome}:{family:'weight',point:r.proposal.weights})}:{})});}
    });
    // No generation barrier: query completions immediately dispatch the next
    // queued query. Discovery publishes checked exclusions opportunistically.
    await Promise.all([abortable(discovering,signal),solveBatch(Infinity).then(()=>{trace.solve_complete=true;trace.search_elapsed_s=(performance.now()-start)/1000;discoveryWorker?.postMessage({type:'finish'});emit();})]);
   }else{await solveBatch(Infinity);trace.solve_complete=true;trace.search_elapsed_s=(performance.now()-start)/1000;}
   if(phases&&sharedSurface)phases.compiled_rpc=sharedSurface.measurements;
   trace.dense_artifact=await journal.publish(app);trace.output_elapsed_s=(performance.now()-start)/1000;trace.solve_elapsed_s=trace.output_elapsed_s;trace.complete=true;onTiming({arm:trace.arm,active:false});emit(null,trace.output_elapsed_s);
   await raceGate.outputReady(app.session);
   const decode=bytes=>projectAllocationRun(app,bytes);
   const checking=performance.now(),verified=await replayAllocationRun(trace.dense_artifact,originalModelBytes,{target,x,y,grid},decode);trace.independent_check_ms=performance.now()-checking;
   trace.dense_verification={count:verified.count,claims:verified.claims,conditional:verified.conditional,state:verified.state,arm:verified.arm};
   if(!useReductions&&specializedArtifact){const checked=await replayAllocationRun(specializedArtifact,originalModelBytes,{target,x,y,grid},decode);trace.specialized_dense_verification={count:checked.count,claims:checked.claims,conditional:checked.conditional,state:checked.state,arm:checked.arm};}
   return trace;
  }catch(error){raceGate.fail(error);throw error;}finally{onTiming({arm:trace.arm,active:false});sharedSurface?.close();app.close();discoveryWorker?.terminate();}
 }
 // The direct table client is an overhead reference when ordinary execution
 // already selects that same table. Do not present it as a distinct solver.
 const maxima=grid[grid.length-1],sameTablePolicy=queryDomain==='auto'&&initialRepresentation==='auto';
 const specializedSupported=supportsAllocationSurface(model,maxima)&&(specializedComparison==='reference'||!sameTablePolicy);
 evolved.specialized_comparison=specializedSupported?'capacity-table-reference':sameTablePolicy?'omitted-shared-algorithm':'unavailable';
 releaseOtherIdleResources('scheduling');
 const budget=computeWorkerConfiguration().workers;
 const threadCount=parallelTables&&globalThis.crossOriginIsolated&&budget>=4&&sameTablePolicy?Math.min(tableThreads??4,Math.max(1,Math.floor((budget-(specializedSupported?2:1))/2))):0;
 const raceGate=readyWorkerRace(specializedSupported?3:2);
 if(specializedSupported)evolved.specialized={complete:false,engine:'ergodis-wasm',algorithm:'two-resource-capacity-surface',samples:[]};
 await Promise.all([execute(baseline,false),execute(evolved,true),specializedSupported?runAllocationSpecialization(model,{maxima,capacities:grid,signal,raceGate,onTiming:active=>onTiming({arm:'specialized',active}),publish:async answers=>{const j=new AllocationRunJournal(2);for(let i=0;i<answers.length;i++)j.solved(i,NONE,answers[i]);specializedArtifact=await j.publish(baselinePublisher);return specializedArtifact;},onProgress:sample=>{evolved.specialized.samples.push(sample);evolved.specialized.transitions=sample.work_units;evolved.specialized.completed_queries=sample.completed_queries;onProgress({trace:evolved,baseline,phase:'race',evidence});}}).then(result=>{evolved.specialized=result;onProgress({trace:evolved,baseline,phase:'race',evidence});}):null]);
 if(evolved.specialized)for(let i=0;i<grid.length;i++)if(evolved.specialized.answers[i].scheduled!==baselineAnswers[i])throw Error('Specialized surface disagrees with default search');
 for(let i=0;i<grid.length;i++)if(evolvedAnswers[i]!==undefined&&evolvedAnswers[i]!==baselineAnswers[i])throw Error('Repeated query differs from baseline');
 for(const receipt of evidence)for(const i of receipt.excluded_indices)if(baselineAnswers[i]>=target)throw Error('Checked reduction disagrees with full-grid control');
 evolved.comparison_mode='concurrent-race';evolved.clock_scope=ALLOCATION_CLOCK_SCOPE+'; '+(retained?'Ready-worker clock; retained proof preparation reported separately; one solver Worker per arm; '+(continueDiscovery?'live discovery admission included':'discovery off'):'Ready-worker clock; problem setup reported separately; one solver Worker per arm plus an independent discovery Worker');
 const artifacts=[baseline.dense_artifact,evolved.dense_artifact,...(specializedArtifact?[specializedArtifact]:[])];delete baseline.dense_artifact;delete evolved.dense_artifact;
 return resolveReceipt({...evolved,baseline,evidence,model,target,grid:{x,y,fixed:model.capacities[2]},candidate_count:seen.size,original_model_bytes:originalModelBytes,dense_request:{target,x,y},dense_artifacts:artifacts});
}

export function runReductionComparison(model,options={}){return runAbortableRace(options.signal,signal=>runReductionComparisonOwned(model,{...options,signal}));}
