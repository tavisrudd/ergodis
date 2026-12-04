import {FIT_RUN_FORMAT} from './fit-dense.mjs';
import {SchedulingApplication,readyWorkerRace,problemSetupTimings,waitForDiscoveryWorker,isAdmissionRejection} from './application-client.js';
function timingNotifications(publish){
 let active=false;return event=>{if(active!==event.active){active=event.active;publish(event);}};
}
async function finishDenseFit(app,gate,started,onTiming){
 const bytes=await app.writeDenseFit();
 const received=performance.now();onTiming({active:false});
 await gate?.outputReady?.(app.session);
 const state=await app.projectDenseFit(bytes);
 return {state,dense_artifact:bytes,dense_bytes:bytes.length,result_format:FIT_RUN_FORMAT,clock_scope:'solve, witness, dense write/flush, publication and caller receipt; JSON conversion excluded',elapsed_s:(received-started)/1000};
}
async function runLiveFitLegacy(model,{target,evolve=true,automatic=true,stride=4096,budget=20000000,onProgress=()=>{},onPreparation=()=>{},signal,raceGate,retainedProposals=null,journalRecords=256,onTiming=()=>{}}={}){
 onTiming=timingNotifications(onTiming);
 if(retainedProposals)evolve=false;
 const app=new SchedulingApplication({...model,schema:'scheduling.v1'});app.fitJournalRecords=journalRecords;let worker;
 try {
  app.signal=signal;app.onPreparation=onPreparation;await app.prepare();await app.prepareDenseFit({target,keep:false,budget,records:journalRecords});
  const inbox=retainedProposals?structuredClone(retainedProposals).map(p=>({...p,origin:'retained'})):[],discoveries=[],rejectedProposals=[];let discoveryError=null,discoveryDone=!evolve;
  if(evolve){
   worker=new Worker('/ergodis/fit-discovery-worker.mjs',{type:'module'});
   await waitForDiscoveryWorker(worker,{signal});
   worker.onmessage=({data})=>{if(data.type==='proposal')inbox.push(data);if(data.type==='done')discoveryDone=true;if(data.type==='error'){discoveryError=data.error;discoveryDone=true;}};
   worker.onerror=e=>{discoveryError=e.message;discoveryDone=true;};worker.onmessageerror=()=>{discoveryError='Unreadable discovery response';discoveryDone=true;};
  }
  const started=await (raceGate??readyWorkerRace(1)).ready(app.session);onTiming({active:true});await app.configureDenseFit();const setup=problemSetupTimings([app.session]);let state=await app.beginFit({target,keep:false,budget,automatic});
  const run=state.run,samples=[];let epoch=0,bestScore=-1,batch=Math.min(stride,256);
  if(state.state==='yielded')worker?.postMessage({model});else{worker?.terminate();discoveryDone=true;}
  onProgress({seconds:(app.session.workerCompletedAt-performance.timeOrigin-started)/1000,...setup,...state,discoveryError});
  // First advance begins useful search immediately, with no discovery barrier.
  while(state.state==='yielded'){
   if(signal?.aborted){state=await app.cancelFit();break;}
   while(inbox.length){
    const proposal=inbox.shift(),score=proposal.charges.reduce((n,x)=>n+x,0);
    if(score<=bestScore)continue;
    const before=state.result.nodes;
    try {
     state=await app.installFitCharges(++epoch,proposal.charges);
    }catch(error){if(!isAdmissionRejection(error))throw error;rejectedProposals.push({epoch,reason:error.message,provider_status:error.status,seconds:(performance.now()-started)/1000});continue;}
    if(state.run!==run||state.result.nodes!==before)throw Error('Promotion restarted or advanced the run');
    bestScore=score;
    const event={...proposal,epoch:state.applied_epoch,nodes:before,seconds:(performance.now()-started)/1000,origin:proposal.origin||'discovered',latency_ms:proposal.origin==='retained'?null:performance.timeOrigin+performance.now()-proposal.ready};
    discoveries.push(event);onProgress({...state,seconds:event.seconds,promotion:event});
   }
   state=await app.advanceFit(batch);
   batch=Math.max(1,Math.min(stride,batch*4,Math.floor(batch*12/Math.max(0.1,app.session.workerOperationMs??12))));
   const sample={seconds:(app.session.workerCompletedAt-performance.timeOrigin-started)/1000,...setup,...state,discoveryError};samples.push({seconds:sample.seconds,run:state.run,state:state.state,nodes:state.result.nodes,cost:state.result.feasible?state.result.total_capacity:null,epoch:state.applied_epoch,bound_prunes:state.bound_prunes});onProgress(sample);
   if(state.state!=='yielded')break;
  }
  const dense=await finishDenseFit(app,raceGate,started,onTiming);state=dense.state;onProgress({...state,seconds:dense.elapsed_s});
  return {...dense,run,batching:{initial_nodes:Math.min(stride,256),max_nodes:stride,target_worker_ms:12},...setup,representation_policy:automatic?'checked-source-recognition':'general-traversal',timing_scope:'ready-worker',state,samples,discoveries,rejectedProposals,discoveryDone,discoveryError,discovery_enabled:evolve,scope:'One capacity-optimization search; minimum total capacity, additional-capacity tie-break. Retained proposals, when supplied, are rechecked before the first advance and create no discovery Worker.'};
 }catch(error){raceGate?.fail(error);throw error;}finally{onTiming({active:false});worker?.terminate();app.session?.close();}
}

// Stepped and worker-owned controllers share the same dense output boundary.
export async function runLiveFit(model,options={}) {
 if(options.workerOwned===false)return runLiveFitLegacy(model,options);
 const {target,onProgress=()=>{},onPreparation=()=>{},signal,raceGate,retainedProposals=null,stride=4096,budget=20000000,journalRecords=256,onTiming:publishTiming=()=>{}}=options;
 const onTiming=timingNotifications(publishTiming);
 const evolve=retainedProposals?false:options.evolve!==false;
 const automatic=options.automatic??true;
 const app=new SchedulingApplication({...model,schema:'scheduling.v1'});app.fitJournalRecords=journalRecords;let worker,finished=false,started,state,searchStarted=false;
 const discoveries=[],rejectedProposals=[],samples=[],inbox=retainedProposals?structuredClone(retainedProposals).map(p=>({...p,origin:'retained'})):[];
 let discoveryDone=!evolve,discoveryError=null,epoch=0,bestScore=-1,admissions=Promise.resolve();
 const enqueueAdmissions=()=>{
  admissions=admissions.then(async()=>{
   while(inbox.length&&!finished){
    const proposal=inbox.shift(),score=proposal.charges.reduce((n,x)=>n+x,0);
    if(score<=bestScore)continue;
    let adopted;
    try{adopted=await app.installFitCharges(++epoch,proposal.charges);}
    catch(error){if(!isAdmissionRejection(error))throw error;rejectedProposals.push({epoch,reason:error.message,provider_status:error.status,seconds:(performance.now()-started)/1000});continue;}
    if(adopted.run!==app.fitRun||(!searchStarted&&adopted.result.nodes!==state.result.nodes))throw Error('Promotion restarted or advanced the run');
    bestScore=score;
    const event={...proposal,epoch:adopted.applied_epoch,nodes:adopted.result.nodes,seconds:(app.session.workerCompletedAt-performance.timeOrigin-started)/1000,origin:proposal.origin||'discovered',latency_ms:proposal.origin==='retained'?null:performance.timeOrigin+performance.now()-proposal.ready};
    discoveries.push(event);onProgress({...adopted,seconds:event.seconds,promotion:event});
   }
  });
  // Fail the owned loop too; never leave it running after admission failure.
  admissions.catch(error=>app.session?.close(error));
  return admissions;
 };
 try{
  app.signal=signal;app.onPreparation=onPreparation;await app.prepare();
  await app.prepareDenseFit({target,keep:false,budget,records:journalRecords});
  if(evolve){
   worker=new Worker('/ergodis/fit-discovery-worker.mjs',{type:'module'});await waitForDiscoveryWorker(worker,{signal});
   worker.onmessage=({data})=>{if(data.type==='proposal'&&!finished){inbox.push(data);enqueueAdmissions();}if(data.type==='done')discoveryDone=true;if(data.type==='error'){discoveryError=data.error;discoveryDone=true;}};
   worker.onerror=e=>{discoveryError=e.message;discoveryDone=true;};worker.onmessageerror=()=>{discoveryError='Unreadable discovery response';discoveryDone=true;};
  }
  started=await (raceGate??readyWorkerRace(1)).ready(app.session);
  onTiming({active:true});await app.configureDenseFit();
  const setup=problemSetupTimings([app.session]);state=await app.beginFit({target,keep:false,budget,automatic});
  let publishedSamples=0,telemetryDropped=0;
  const emit=(checkpoint,notify=true)=>{telemetryDropped+=checkpoint.history_dropped??0;for(const h of checkpoint.history??[])if(h.completedAt!==checkpoint.completedAt)emit(h,false);if(!checkpoint.result)checkpoint={...checkpoint,result:{nodes:checkpoint.work_units,total_capacity:checkpoint.objective_cost,feasible:checkpoint.feasible}};const seconds=((checkpoint.completedAt??app.session.workerCompletedAt)-performance.timeOrigin-started)/1000;
   samples.push({seconds,run:checkpoint.run,state:checkpoint.state,nodes:checkpoint.result.nodes,options_scanned:checkpoint.representation_certificate?.options_scanned??0,cost:checkpoint.result.feasible?checkpoint.result.total_capacity:null,epoch:checkpoint.applied_epoch,bound_prunes:checkpoint.bound_prunes});
   if(notify){const history_samples=samples.slice(publishedSamples,-1);publishedSamples=samples.length;onProgress({...setup,...checkpoint,seconds,discoveryError,history_samples});}};
  emit(state);
  // Retained rules are checked before any advance. Cold discovery runs independently.
  if(state.state==='yielded'){await enqueueAdmissions();worker?.postMessage({model});}else{worker?.terminate();discoveryDone=true;inbox.length=0;}
  if(state.state==='yielded'){
   const r=app.session.descriptor.execution_contract.readouts.find(r=>r.name==='advance-fit-checkpoint');
   const input=new Uint8Array(12),v=new DataView(input.buffer);[r.id,app.fitRun,stride].forEach((x,i)=>v.setUint32(i*4,x,true));
   searchStarted=true;state=await app.session.executeLoop(input,{maxBatch:stride,onProgress:emit});
  }
  finished=true;telemetryDropped+=state.history_dropped??0;for(const h of state.history??[])emit(h,false);const completedAt=state.completedAt??app.session.workerCompletedAt;
  await admissions;
  const dense=await finishDenseFit(app,raceGate,started,onTiming);state=dense.state;
  emit({...state,completedAt:performance.timeOrigin+started+dense.elapsed_s*1000});
  return {...dense,run:state.run,batching:{initial_nodes:Math.min(stride,256),max_nodes:stride,target_worker_ms:12,worker_owned:true},search_elapsed_s:(completedAt-performance.timeOrigin-started)/1000,result_readout_ms:Math.max(0,performance.timeOrigin+started+dense.elapsed_s*1000-completedAt),telemetry:{early_samples_dropped:telemetryDropped},...setup,representation_policy:automatic?'checked-source-recognition':'general-traversal',timing_scope:'ready-worker',state,samples,discoveries,rejectedProposals,discoveryDone,discoveryError,discovery_enabled:evolve,scope:'One capacity-optimization search; minimum total capacity. Checked retained proposals precede the first advance; cold discovery is independent.'};
 }catch(error){raceGate?.fail(error);throw error;}finally{onTiming({active:false});finished=true;worker?.terminate();app.session?.close();}
}
