import {HADAMARD_FORMAT,hadamardCheckpoint,hadamardControl} from './construction-dense.mjs';
import {symmetricCorrelationSource} from './hadamard-source.mjs';
import {admitAdditiveJoinFields as admitAdditiveJoin} from './additive-join-discovery.mjs';
import {computeWorkerConfiguration,retainIdleResource,releaseOtherIdleResources} from './css-thread-broker.mjs';
import {ModuleSession,readyWorkerRace,problemSetupTimings,waitForDiscoveryWorker} from './application-client.js';
export function verifyHadamard(matrix,n){
 if(matrix?.length!==n*n||matrix.some(x=>x!==1&&x!==-1))throw Error('Invalid full matrix');
 for(let i=0;i<n;i++)for(let j=0;j<=i;j++){let dot=0;for(let k=0;k<n;k++)dot+=matrix[i*n+k]*matrix[j*n+k];if(dot!==(i===j?n:0))throw Error('Full matrix Gram check failed');}
 return true;
}
export function checkRowRelation(m,coefficients){
 if(!Number.isInteger(m)||m<3||m>27||m%2===0||!Array.isArray(coefficients)||coefficients.length!==2||coefficients.some(x=>!Number.isInteger(x)||Math.abs(x)>4))throw Error('Invalid row relation');
 const [a,b]=coefficients,mask=(1<<m)-1;
 const pop=x=>{let n=0;while(x){x&=x-1;n++;}return n;};
 for(let choice=0;choice<2**Math.floor(m/2);choice++){
  let bits=0;for(let i=1;i<=Math.floor(m/2);i++)if(choice>>(i-1)&1)bits|=(1<<i)|(1<<(m-i));
  const sum=m-2*pop(bits);let correlations=0;
  for(let shift=1;shift<=Math.floor(m/2);shift++)correlations+=m-2*pop(bits^(((bits<<shift)|(bits>>>(m-shift)))&mask));
  if(sum*sum!==a*m+b*correlations)throw Error('Source row refutes proposed relation');
 }
 return {quadrupleEnergy:4*a*m};
}
let retainedSessions=null;
function discardRetained(){const old=retainedSessions;retainedSessions=null;old?.sessions.forEach(s=>s.close());}
export async function runHadamardRace(m,{signal,onProgress=()=>{},onPreparation=()=>{},priorKnowledge=null,timeLimitMs=90000,maxBatch=4194304,single=false,onTiming=()=>{},legacyBoundary=false}={}){
 if(!Number.isSafeInteger(maxBatch)||maxBatch<4096||maxBatch>16777216)throw Error('Invalid batch limit');
 if(!Number.isFinite(timeLimitMs)||timeLimitMs<1)throw Error('Invalid time limit');
 if(priorKnowledge&&(priorKnowledge.kind!=='hadamard-race'||priorKnowledge.block_order!==m||priorKnowledge.order!==4*m))throw Error('Learned row relations do not match this source');
 let started,dense=false;const active=new Set();
 const timing=(arm,running)=>{if(running)active.add(arm);else active.delete(arm);onTiming({arm,active:running});};
 releaseOtherIdleResources('hadamard');
 const budget=computeWorkerConfiguration().workers,threads=globalThis.crossOriginIsolated&&budget>=3?Math.max(1,Math.floor((budget-1)/(single?1:2))):0;
 const previous=retainedSessions;retainedSessions=null;
 const reuse=previous?.m===m&&previous.sessions.length===(single?1:2)&&previous.threads===threads&&previous.sessions.every(s=>!s.closed);
 if(previous&&!reuse)previous.sessions.forEach(s=>s.close());
 const sessions=reuse?previous.sessions:[];let worker,successful=false;
 const input=new TextEncoder().encode(JSON.stringify({schema:'hadamard-williamson.v1',block_order:m}));
 const call=async(session,name,values=[])=>dense?hadamardCheckpoint(await session.executeReadout('construction-checkpoint',hadamardControl(name,values),1,undefined,128)):JSON.parse(new TextDecoder().decode(await session.executeReadout(name,new Uint8Array(new Uint32Array(values).buffer),1,undefined,65536)));
 try{
  if(!reuse)for(let i=0;i<(single?1:2);i++)sessions.push(new ModuleSession('hadamard','hadamard-williamson.v1',{onPreparation,threads}));
  sessions.forEach(s=>{s.onPreparation=onPreparation;s.bindAbort(signal);});
  await Promise.all(sessions.map(s=>reuse?s.resetWorkspace():s.prepare(input,131072)));
  if(threads)await Promise.all(sessions.map(async s=>{const begin=performance.now();await call(s,'configure-parallel',[threads]);s.problemPreparationMs+=performance.now()-begin;}));
  const sourceStarted=performance.now(),originalSource=symmetricCorrelationSource(m),sourcePreparationMs=performance.now()-sourceStarted;sessions.forEach(s=>s.problemPreparationMs+=sourcePreparationMs);
  const inboxes=[[],[]],checkedRetained=new WeakSet();let error,retainedPreparationMs=0;
  const enqueue=(proposal,retained=false)=>{if(proposal.kind==='additive-pair-join.v1'){const item=structuredClone(proposal);inboxes[single?0:1].push(item);if(retained)checkedRetained.add(item);}};
  if(priorKnowledge){
   const began=performance.now(),events=priorKnowledge.results.find(r=>r.arm==='evolved').events||[];
   const source=originalSource;
   for(const event of events)if(event.kind==='additive-pair-join.v1'){
    const {type,ready,origin,...body}=event.proposal;admitAdditiveJoin(source,body);enqueue(body,true);
   }
   retainedPreparationMs=performance.now()-began;sessions[single?0:1].problemPreparationMs+=retainedPreparationMs;
  }
  else{onPreparation('Starting discovery worker…');worker=new Worker('/ergodis/hadamard-discovery-worker.mjs',{type:'module'});
   await waitForDiscoveryWorker(worker,{signal});
   worker.onmessage=({data})=>{if(data.type==='proposal')enqueue(data);if(data.type==='error')error=Error(data.error);};worker.onerror=e=>{error=Error(e.message);};worker.onmessageerror=()=>{error=Error('Unreadable discovery response');};}

  const initialStates=await Promise.all(sessions.map(async s=>{const begin=performance.now(),state=legacyBoundary?await call(s,'status'):hadamardCheckpoint(await s.executeReadout('construction-checkpoint',hadamardControl('prepare'),1,undefined,128));s.problemPreparationMs+=performance.now()-begin;return state;})),raceGate=readyWorkerRace(sessions.length);
  started=(await Promise.all(sessions.map(s=>raceGate.ready(s))))[0];dense=!legacyBoundary;sessions.forEach(s=>s.beginMeasurements());const setup=problemSetupTimings(sessions);worker?.postMessage({m});
  const results=await Promise.all(sessions.map(async(session,index)=>{
   const arm=single?'evolved':['baseline','evolved'][index],inbox=inboxes[index],events=[],checkedRelations=[],samples=[];let state=initialStates[index],epoch=0,batch=4096;
   timing(arm,true);
   const initial={arm,seconds:0,...setup,state:{...state,matrix:undefined}};samples.push(initial);onProgress(initial);
   while(state.state==='running'){
    if(signal?.aborted){state=await call(session,'cancel');break;}
    if(performance.now()-started>=timeLimitMs){state={...state,state:'unfinished',stop_reason:'time-limit'};break;}
    if(error)throw error;
    if((index||single)&&state.state==='running')while(inbox.length){const proposal=inbox.shift();if(state.level>=5)continue;
     if(proposal.kind==='additive-pair-join.v1'){
      const {type,ready,origin,...body}=proposal;if(!checkedRetained.has(proposal))admitAdditiveJoin(originalSource,body);
      const before=state.tested;const compileStart=performance.now();state=await call(session,'install-equality-join',[++epoch]);if(state.tested!==before)throw Error('Join changed search cursor');
      const event={kind:body.kind,proposal:body,proof_checked_in_preparation:checkedRetained.has(proposal),formula:'Exact additive equality → pair-sum join',sourceRows:body.sourceRows,epoch,tested:state.tested,seconds:(performance.now()-started)/1000,compilation_ms:performance.now()-compileStart};events.push(event);onProgress({arm,seconds:event.seconds,state:{...state,matrix:undefined},promotion:event});continue;
     }
    }
    if(state.needs_compile)state=await call(session,'compile-next-partition');
    state=await call(session,'advance',[batch]);
    batch=Math.min(maxBatch,batch*2);
    const sample={arm,seconds:Math.max(0,session.workerCompletedAt-performance.timeOrigin-started)/1000,...setup,state:{...state,matrix:undefined}};samples.push(sample);onProgress(sample);
   }
   const controllerStop=state.stop_reason;let output={},received;
   if(dense){
    const artifact=await session.executeReadout('construction-dense',new Uint8Array(),1,undefined,65536);received=performance.now();timing(arm,false);
    onProgress({arm,seconds:Math.max(0,received-started)/1000,...setup,state:{...state,matrix:undefined},finished:true});
    await raceGate.outputReady(session);
    const projected=JSON.parse(new TextDecoder().decode(await session.executeReadout('construction-json',artifact,1,undefined,262144)));
    if(projected.format!==HADAMARD_FORMAT)throw Error('Construction dense format mismatch');
    state=projected.payload.status;if(controllerStop)state={...state,state:'unfinished',stop_reason:controllerStop};
    output={result_format:HADAMARD_FORMAT,dense_artifact:artifact,dense_bytes:artifact.length};
   }else{
    received=session.workerCompletedAt-performance.timeOrigin;timing(arm,false);
    onProgress({arm,seconds:Math.max(0,received-started)/1000,...setup,state:{...state,matrix:undefined},finished:true});
    await raceGate.outputReady(session);output={clock_scope:'clock includes JSON'};
   }
   const checked=performance.now();if(state.state==='found')verifyHadamard(state.matrix,state.order);const independent_check_ms=performance.now()-checked;
   const result={arm,state,...output,independent_check_ms,readiness:session.readiness,operation_timing:session.measurement,checked_relations:checkedRelations,seconds:Math.max(0,received-started)/1000,...setup,events,samples};onProgress({...result,finished:true});return result;
  }).map(task=>task.catch(error=>{raceGate.fail(error);throw error;})));
  if(error)throw error;
  if(results.filter(r=>r.state.state==='found').some(r=>JSON.stringify(r.state.matrix)!==JSON.stringify(results.find(r=>r.state.state==='found').state.matrix)))throw Error('Race arms returned different first matrices');
  successful=!signal?.aborted;return {kind:'hadamard-race',general_equality:true,discovery_scope:'Generic additive pair-join recognition and compilation from original source constraints',compiled_plan_reused:Boolean(reuse),retained_preparation_ms:retainedPreparationMs,lifecycle:{provider:reuse?'retained':'new',workspace:reuse?'reset':'new'},batching:{initial_candidates:4096,max_candidates:maxBatch,policy:'deterministic-doubling'},...setup,timing_scope:'ready-worker',...(dense?{result_format:HADAMARD_FORMAT}:{}),time_limit_ms:timeLimitMs,order:4*m,block_order:m,results,warm_start:priorKnowledge?{discovery_enabled:false}:null,clock_scope:(dense?'Dense write/flush and caller receipt included; JSON and independent checking follow all outputs; ':'clock includes JSON; ')+(priorKnowledge?'Ready-worker clock; retained relation checks prepared separately; pair-table construction and solve calls included':'Ready-worker clock; relation checking, pair-table construction and solve calls included; provider preparation excluded')};
 }finally{
  for(const arm of active)timing(arm,false);
  worker?.terminate();
  if(successful&&!signal?.aborted&&sessions.every(s=>!s.closed)){
   sessions.forEach(s=>s.bindAbort());discardRetained();retainedSessions={m,threads,sessions};
   retainIdleResource('hadamard',discardRetained);
  }else sessions.forEach(s=>s.close());
 }
}
