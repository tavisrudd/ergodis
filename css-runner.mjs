import {CssBreakpointController} from './css-breakpoint.mjs';
import {CSS_FORMAT,cssCheckpoint,cssDiscovery} from './css-dense.mjs';
import {computeWorkerConfiguration,retainIdleResource,releaseOtherIdleResources} from './css-thread-broker.mjs';
import {ModuleSession,readyWorkerRace,problemSetupTimings} from './application-client.js';
import {createCssSymmetryChecker,orbitRepresentatives} from './css-discovery.mjs';
import {sha256} from './vendor/noble-hashes/sha2.js';
const encode=new TextEncoder(),bytes=x=>encode.encode(JSON.stringify(x)),hash=x=>Array.from(sha256(bytes(x)),v=>v.toString(16).padStart(2,'0')).join('');
const words=values=>{const result=new Uint8Array(4*values.length),v=new DataView(result.buffer);values.forEach((x,i)=>v.setUint32(4*i,x,true));return result;};
let retainedSessions=null;
export async function runCssDistance(input,{comparison=true,availablePacking=true,radius=8,timeLimitMs=90000,priorKnowledge=null,onProgress=()=>{},onPreparation=()=>{},onTiming=()=>{},signal,breakpoint=null,measureSolverWork=false,hardHostLifetimeMs=600000}={}){
 if(!comparison&&priorKnowledge)throw Error('Learned race knowledge is not a direct-solve input');
 const controller=breakpoint??(measureSolverWork?new CssBreakpointController():null);
 if(controller&&!(controller instanceof CssBreakpointController))throw Error('Invalid CSS breakpoint host');
 if(!Number.isSafeInteger(hardHostLifetimeMs)||hardHostLifetimeMs<1||hardHostLifetimeMs>3600000)throw Error('Invalid hard host lifetime');
 const setupStarted=performance.now();let started,dense=false,hardTimer;
 const active=new Set(),timing=(arm,running)=>{if(running)active.add(arm);else active.delete(arm);onTiming({arm,active:running});};
 const model=structuredClone(input),n=model.physical?.[0]?.length;
 if(!Number.isSafeInteger(timeLimitMs)||timeLimitMs<1||timeLimitMs>600000)throw Error('Invalid search time budget');
 if(!Number.isInteger(radius)||radius<1||radius>n)throw Error('Invalid search radius');
 const outputLimit=Math.min(32*1024*1024,65536+1024*128+6*(n*128*129/2+n*128));
 const check=createCssSymmetryChecker(model),source=hash(model),inbox=[],proposals=[];
 if(priorKnowledge&&priorKnowledge.source_sha256!==source)throw Error('Learned symmetries do not match this source');
 releaseOtherIdleResources('css');
 const budget=computeWorkerConfiguration().workers,threads=availablePacking&&globalThis.crossOriginIsolated&&budget>=3?Math.max(1,Math.floor((budget-1)/(comparison?2:1))):0;
 const sourcePreparationMs=performance.now()-setupStarted,reuse=retainedSessions?.source===source&&retainedSessions.comparison===comparison&&retainedSessions.sessions[0].threads===threads&&retainedSessions.sessions[0].privateRuntime===Boolean(controller);const previous=retainedSessions;if(retainedSessions&&!reuse){retainedSessions.sessions.forEach(s=>s.close());retainedSessions.discoverySession?.close();}const sessions=reuse?retainedSessions.sessions:[];if(!reuse){try{for(let i=0;i<(comparison?2:1);i++)sessions.push(new ModuleSession('css','css-distance.v1',{onPreparation,threads,privateRuntime:Boolean(controller)}));}catch(error){sessions.forEach(s=>s.close());retainedSessions=null;throw error;}}retainedSessions=null;let discoverySession=reuse&&comparison&&!priorKnowledge?previous.discoverySession:null,discoveryTask,firstDiscovery,closing=false,successful=false;const discovery={implementation:'native incidence search via WASM',nodes:0,finished:false,worker_ms:0};
 const rawCall=async(session,name,input=new Uint8Array())=>{
  if(dense||session.cssDensePrepared){
   if(name==='discover-automorphisms')return cssDiscovery(await session.executeReadout('css-discovery',input,1,undefined,32+n*4));
   const op=({advance:controller?3:0,'install-orbit':1,status:2})[name];
   if(op===undefined)throw Error('Unknown CSS binary operation');
   const payload=new Uint8Array(4+input.length);payload.set(words([op]));payload.set(input,4);
   return cssCheckpoint(await session.executeReadout('css-checkpoint',payload,1,undefined,128));
  }
  return JSON.parse(new TextDecoder().decode(await session.executeReadout(name,input,1,undefined,65536)));
 };
 const call=(session,name,input)=>controller&&['advance','discover-automorphisms'].includes(name)?controller.dispatch(session,()=>rawCall(session,name,input)):rawCall(session,name,input);
 try{
  const reuseDiscovery=Boolean(discoverySession);if(comparison&&!priorKnowledge&&!discoverySession)discoverySession=new ModuleSession('css','css-distance.v1',{onPreparation});
  sessions.forEach(s=>{s.onPreparation=onPreparation;s.bindAbort(signal);});discoverySession?.bindAbort(signal);onPreparation("Preparing problem and discovery…");
  const prepared=await Promise.all(sessions.map(async session=>{if(reuse)await session.resetWorkspace();else await session.prepare(bytes(model),Math.max(outputLimit,bytes(model).length));session.cssDensePrepared=false;const packingStarted=performance.now();if(threads)await call(session,'configure-parallel',words([threads]));const state=await call(session,availablePacking?'enable-available-packing':'status');if(availablePacking){const ms=performance.now()-packingStarted;session.problemPreparationMs+=ms;if(!reuse||!previous.packingCompiled){session.compilationMs+=ms;session.workerCompilationMs+=session.workerOperationMs??0;}}if(state.roots_solved!==0||state.epoch!==0||state.distance!==null)throw Error('Workspace reset retained search state');const bindingStarted=performance.now();await session.executeReadout('css-checkpoint',words([8,radius,128,outputLimit]),1,undefined,128);session.cssDensePrepared=true;session.problemPreparationMs+=performance.now()-bindingStarted;return {state,ms:session.problemPreparationMs};}).concat(discoverySession?[reuseDiscovery?discoverySession.resetWorkspace():discoverySession.prepare(bytes(model),Math.max(131072,bytes(model).length))]:[]));
  const retainedGenerators=[],retainedEvents=[];let retainedPreparationMs=0;
  if(priorKnowledge){
   const began=performance.now();
   if((priorKnowledge.late_knowledge||[]).some(r=>r.role!=='checked-for-future-execution'))throw Error('Invalid retained knowledge role');
   const receipts=[...priorKnowledge.results.find(r=>r.arm==='evolved').events.map(e=>e.receipt),...(priorKnowledge.late_knowledge||[])];
   for(const receipt of receipts){
    const {sha256,...body}=receipt;if(hash(body)!==sha256||body.source_sha256!==source)throw Error('Retained symmetry digest mismatch');
    if(retainedGenerators.length>=128){proposals.push({status:'admission-budget-reached',reason:'128 checked generators retained'});continue;}
    let checked;try{checked=check(receipt.proposal);}catch(error){proposals.push({status:'rejected',reason:error.message});continue;}
    const before=orbitRepresentatives(n,retainedGenerators),next=[...retainedGenerators,checked.images],anchors=orbitRepresentatives(n,next);
    if(anchors.length>=before.length){proposals.push({status:'checked-no-gain'});continue;}
    const previousState=prepared[1].state,epoch=retainedGenerators.length+1;
    let state;try{state=await call(sessions[1],'install-orbit',words([epoch,next.length*n,anchors.length,...next.flat(),...anchors]));}catch(e){if(e.status===3){proposals.push({status:'admission-budget-reached',reason:'CSS journal capacity'});continue;}throw e;}
    if(state.candidates!==previousState.candidates||state.roots_solved!==previousState.roots_solved)throw Error('Retained orbit admission advanced or restarted search');
    prepared[1].state=state;retainedGenerators.push(checked.images);
    const admitted={source_sha256:source,proposal:{kind:checked.kind,images:checked.images},anchors,epoch};
    retainedEvents.push({receipt:{...admitted,sha256:hash(admitted)},boundary:Object.hasOwn(state,'root_branches_total')?'frontier-branch':'support-root',origin:'retained',seconds:0,preparation:true,previous_representatives:before.length,representatives:anchors.length});
    proposals.push({status:'admitted',search_nodes:receipt.proposal.search_nodes??null});
   }
   retainedPreparationMs=performance.now()-began;sessions[1].problemPreparationMs+=retainedPreparationMs;prepared[1].ms=sessions[1].problemPreparationMs;
  }
  const participants=[...sessions,...(discoverySession?[discoverySession]:[])],raceGate=readyWorkerRace(participants.length,{outputParticipants:sessions});
  started=(await Promise.all(participants.map(s=>raceGate.ready(s))))[0];
  dense=true;participants.forEach(s=>s.beginMeasurements());
  const setup=problemSetupTimings([...sessions,...(discoverySession?[discoverySession]:[])],sourcePreparationMs);
  if(controller){controller.pendingProposals=()=>inbox.map(item=>structuredClone(item.proposal));await controller.connect(sessions,{signal,snapshot:()=>Promise.all(sessions.map(s=>rawCall(s,'status')))});hardTimer=setTimeout(()=>controller.close(Error('Hard host lifetime reached')),hardHostLifetimeMs);}
  const startDiscovery=()=>{if(!priorKnowledge&&comparison){
   const unavailable=e=>{if(!closing){discovery.finished=true;discovery.stop_reason=`Discovery unavailable: ${e.message}`;proposals.push({status:'discovery-unavailable',reason:e.message});}};
   const discoverOnce=async()=>{const result=await call(discoverySession,'discover-automorphisms',words([2048,20000]));discovery.worker_ms+=discoverySession.workerOperationMs??0;discovery.nodes=result.search_nodes;if(result.proposal){if(inbox.length<128)inbox.push({proposal:result.proposal});else proposals.push({status:'admission-budget-reached',reason:'128 pending proposals'});}discovery.finished=Boolean(result.done);};
   // One bounded source-only discovery round gets the first promotion opportunity.
   // This runs on the race clock; the control never waits for it. Later rounds
   // continue independently, including while the evolved solver is advancing.
   firstDiscovery=discoverOnce().then(()=>{discovery.first_round_finished_s=(discoverySession.workerCompletedAt-performance.timeOrigin-started)/1000;}).catch(unavailable);
   discoveryTask=firstDiscovery.then(async()=>{while(!closing&&!signal?.aborted&&!discovery.finished)await discoverOnce();}).catch(unavailable);
  }};
  if(!controller)startDiscovery();
  const callbacksReady=controller?Promise.withResolvers():null,controlledStart=controller?Promise.withResolvers():null;let ownersReady=0;
  const results=await Promise.all(sessions.map(async(session,index)=>{
   const arm=comparison?(index?'evolved':'baseline'):'solve',events=index?[...retainedEvents]:[],samples=[],generators=index?[...retainedGenerators]:[];let epoch=generators.length,solveMs=0,admissionMs=0,checkMs=0,orbitMs=0,providerAdmissionMs=0,solveWorkerMs=0,admissionWorkerMs=0,callbackMs=0,lastSample=-Infinity,branchBatch=1,firstSolveDispatchedS=null;let state=prepared[index].state;const preparationMs=prepared[index].ms;
   timing(arm,true);
   // Preserve early solver boundaries; steady-state telemetry remains bounded.
   const emit=event=>{const now=performance.now();if(!event&&!state.complete&&!['time limit reached','stopped by user'].includes(state.stop_reason)&&samples.length>=32&&now-lastSample<50)return;lastSample=now;const sample={arm,seconds:samples.length===0?0:Math.max(0,session.workerCompletedAt-performance.timeOrigin-started)/1000,...setup,timing_scope:'ready-worker',first_solve_dispatched_s:firstSolveDispatchedS,state:{...state,witness:undefined},...(event?{admission_epoch:event.receipt.epoch}:{})};samples.push(sample);if(samples.length>1024){const kept=samples.filter((s,i)=>i===0||i===samples.length-1||s.admission_epoch||i%2===0);samples.splice(0,samples.length,...kept);}const callbackStarted=performance.now();onProgress({...sample,event});callbackMs+=performance.now()-callbackStarted;};if(events.length)events.forEach(emit);else emit();
   const admitItem=async item=>{if(generators.length>=128){proposals.push({status:'admission-budget-reached',reason:'128 checked generators retained'});return proposals.at(-1);}const admissionStarted=performance.now();let checked;
     try{checked=check(item.proposal);checkMs+=performance.now()-admissionStarted;}catch(e){proposals.push({status:'rejected',reason:e.message});return proposals.at(-1);}
     const orbitStarted=performance.now();const before=orbitRepresentatives(n,generators),next=[...generators,checked.images],anchors=orbitRepresentatives(n,next);
     if(anchors.length>=before.length){proposals.push({status:'checked-no-gain'});return proposals.at(-1);}
     const payload=words([epoch+1,next.length*n,anchors.length,...next.flat(),...anchors]);
     orbitMs+=performance.now()-orbitStarted;const providerStarted=performance.now();const previous=state;try{state=await call(session,'install-orbit',payload);}catch(e){if(e.status===3){proposals.push({status:'admission-budget-reached',reason:'CSS journal capacity'});return proposals.at(-1);}throw e;}providerAdmissionMs+=performance.now()-providerStarted;admissionWorkerMs+=session.workerOperationMs??0;if(state.candidates!==previous.candidates||state.roots_solved!==previous.roots_solved)throw Error('Orbit admission advanced or restarted search');
     admissionMs+=performance.now()-admissionStarted;generators.push(checked.images);epoch++;
     const body={source_sha256:source,proposal:{kind:checked.kind,images:checked.images},anchors,epoch},receipt={...body},event={receipt,boundary:Object.hasOwn(state,'root_branches_total')?'frontier-branch':'support-root',origin:item.origin||'discovered',seconds:(performance.now()-started)/1000,previous_representatives:before.length,representatives:anchors.length};events.push(event);proposals.push({status:'admitted',search_nodes:item.proposal.search_nodes??null});emit(event);
    return proposals.at(-1);
   };
   if(controller){if(index===controller.target)controller.admit=proposal=>admitItem({proposal,origin:'injected'});if(++ownersReady===sessions.length)callbacksReady.resolve();await callbacksReady.promise;if(index===controller.target){try{await controller.boundary(index,0);startDiscovery();controlledStart.resolve();}catch(error){controlledStart.reject(error);throw error;}}await controlledStart.promise;}
   if(index&&firstDiscovery)await firstDiscovery;
   while(!state.complete){
    if(performance.now()-started-(controller?.holdDurationMs??0)>=timeLimitMs){state={...state,stop_reason:'time limit reached'};emit();break;}
    if(signal?.aborted){state={...state,stop_reason:'stopped by user'};emit();break;}
    if(controller)await controller.boundary(index,inbox.length);
    if(index)while(inbox.length)await admitItem(inbox.shift());
    if(!state.complete){const solveStarted=performance.now();firstSolveDispatchedS??=(solveStarted-started)/1000;state=await call(session,'advance',words([radius,controller?1:branchBatch]));const elapsed=performance.now()-solveStarted;solveMs+=elapsed;solveWorkerMs+=session.workerOperationMs??0;branchBatch=Math.min(64,branchBatch*2);emit();}
   }
   if(controller)await controller.boundary(index,inbox.length);
   const solverWorkMs=controller?(await controller.call(index,{action:'status'})).solver_work_ms:null;
   const controllerStop=state.stop_reason;
   const artifact=await session.executeReadout('css-dense',new Uint8Array(),1,undefined,outputLimit),received=performance.now();timing(arm,false);
   await raceGate.outputReady(session);
   const projected=JSON.parse(new TextDecoder().decode(await session.executeReadout('css-json',artifact,1,undefined,outputLimit)));
   if(projected.format!==CSS_FORMAT||projected.payload.requested_radius!==radius)throw Error('CSS dense format/request mismatch');
   state=projected.payload.status;
   if(['time limit reached','stopped by user'].includes(controllerStop))state={...state,stop_reason:controllerStop};
   const checkStarted=performance.now();
   for(const event of events){const {sha256:ignored,...body}=event.receipt;event.receipt={...body,sha256:hash(body)};}
   if(state.witness.length){
    const witness=state.witness;
    if(new Set(witness).size!==witness.length||witness.some(i=>!Number.isInteger(i)||i<0||i>=n)||state.distance!==witness.length||witness.length>radius)throw Error('Invalid CSS support');
    const parity=row=>witness.reduce((p,i)=>p^row[i],0);
    if(model.physical.some(row=>parity(row)!==0)||!model.logical.some(row=>parity(row)!==0))throw Error('CSS support failed source replay');
   }
   for(const receipt of projected.payload.receipts){for(let i=0;i<receipt.proposal.images.length;i+=n)check({kind:'coordinate-permutation.v1',images:receipt.proposal.images.slice(i,i+n)});const generators=Array.from({length:receipt.proposal.images.length/n},(_,i)=>receipt.proposal.images.slice(i*n,(i+1)*n));if(orbitRepresentatives(n,generators).join(',')!==receipt.anchors.join(','))throw Error('CSS orbit receipt failed source replay');}
   const independent_check_ms=performance.now()-checkStarted;
   const result={arm,state,result_format:CSS_FORMAT,dense_artifact:artifact,dense_bytes:artifact.length,independent_check_ms,events,samples,readiness:session.readiness,operation_timing:session.measurement,preparation_ms:preparationMs,first_solve_dispatched_s:firstSolveDispatchedS,solve_calls_ms:solveMs,...(controller?{solver_work_ms:solverWorkMs,hold_ms:controller.holdDurationMs}:{}),admission_ms:admissionMs,timing_detail_ms:{source_check:checkMs,orbit_compilation:orbitMs,admission_roundtrip:providerAdmissionMs,admission_worker:admissionWorkerMs,solve_worker:solveWorkerMs,progress_callbacks:callbackMs},seconds:Math.max(0,received-started)/1000,provider_sha256:session.payload};onProgress({...result,finished:true});return result;
  }).map(task=>task.catch(error=>{raceGate.fail(error);throw error;})));
  if(comparison&&results.every(r=>r.state.complete)&&results[0].state.distance!==results[1].state.distance)throw Error('CSS race distances disagree');
  // Proposals arriving after the evolved arm finishes are knowledge for a future
  // execution, not retroactive admissions or savings in the finished race.
  const lateKnowledge=[],knowledgeStarted=performance.now();
  while(inbox.length&&lateKnowledge.length<128){const item=inbox.shift();try{const checked=check(item.proposal),body={source_sha256:source,proposal:{kind:checked.kind,images:checked.images},role:'checked-for-future-execution'};lateKnowledge.push({...body,sha256:hash(body)});}catch(e){proposals.push({status:'rejected',reason:e.message});}}
  successful=!signal?.aborted;return {result_format:CSS_FORMAT,kind:comparison?'css-distance-race':'css-distance-run',compiled_plan_reused:Boolean(reuse),shared_residual_bound:availablePacking?'available-neighborhood-packing':null,...setup,timing_scope:'ready-worker',late_knowledge:lateKnowledge,late_knowledge_check_ms:performance.now()-knowledgeStarted,model,radius,source_preparation_ms:sourcePreparationMs,time_limit_ms:timeLimitMs,retained_preparation_ms:retainedPreparationMs,lifecycle:{provider:reuse?'retained':'new',workspace:reuse?'reset':'new'},batching:{initial_branches:1,policy:'deterministic-doubling',max_branches:64,first_discovery_node_budget:comparison&&!priorKnowledge?2048:0,first_discovery_before_evolved_solve:comparison&&!priorKnowledge,hard_time_bound:false},sampling:{early_boundary_samples:32,ordinary_interval_ms:50,max_retained_samples_per_arm:1024,preserve:'initial, reduction admissions and final states'},source_sha256:source,results,proposals,discovery:priorKnowledge||!comparison?{implementation:discovery.implementation,enabled:false}:discovery,warm_start:priorKnowledge?{discovery_enabled:false,compiled_provider_reused:Boolean(reuse)}:null,clock_scope:`Complete dense write/flush and caller receipt included; JSON, receipt hashing and independent checking follow all solver outputs; Ready-worker race; browser initialization and problem preparation excluded and reported separately; progress/adoption at ${results.some(r=>Object.hasOwn(r.state,'root_branches_total'))?'frontier-branch':'support-root'} boundaries`};
 }catch(error){sessions.forEach(s=>s.close());discoverySession?.close();throw error;}finally{clearTimeout(hardTimer);controller?.close();for(const arm of active)timing(arm,false);closing=true;await discoveryTask;if(successful&&!signal?.aborted&&sessions.every(s=>!s.closed)&&!discoverySession?.closed){sessions.forEach(s=>s.bindAbort());discoverySession?.bindAbort();retainedSessions?.sessions.forEach(s=>s.close());retainedSessions?.discoverySession?.close();retainedSessions={source,comparison,sessions,packingCompiled:availablePacking||Boolean(reuse&&previous.packingCompiled),discoverySession:discoverySession??(reuse?previous.discoverySession:null)};retainIdleResource('css',()=>{retainedSessions?.sessions.forEach(s=>s.close());retainedSessions?.discoverySession?.close();retainedSessions=null;});}else{sessions.forEach(s=>s.close());discoverySession?.close();if(reuse)previous.discoverySession?.close();}if(signal?.aborted)throw new DOMException('Stopped by user','AbortError');}
}

export const runCssDistanceRace=(input,options={})=>runCssDistance(input,{...options,comparison:true});
