import {admitFleetKnowledge,hashBytes} from './fleet-kernel-plan.mjs';
import {decodeAllocationDomain} from './allocation-dense.mjs';
import {abortable} from './application-client.js';
export async function prepareSharedSurface(app,{model,maxima,target,spec,prior,threads=1,diagnostics=false,signal}){
 const began=performance.now(),knowledge=admitFleetKnowledge(model,target,spec,prior);
 const body=new TextEncoder().encode(JSON.stringify({maxima,target,spec_sha256:spec,bounds:knowledge.bounds,structure:knowledge.structure,shared_table:true}));
 const raw=await app.session.executeReadout('compile-fleet-kernel',body,1,undefined,32<<20);
 const emitted=JSON.parse(new TextDecoder().decode(raw)),manifest=emitted.manifest,bytes=Uint8Array.from(emitted.wasm);
 if(!Array.isArray(manifest.layer_updates))throw Error('Scheduling assets changed. Reload this page to load the updated compiler.');
 if(manifest.schema!=='fleet-shared-surface.v1'||manifest.table_contents_embedded!==false||manifest.reductions.refused.length||hashBytes(bytes)!==manifest.reductions.kernel_sha256)throw Error('Invalid compiled shared surface');
 const worker=new Worker('/ergodis/shared-surface-worker.mjs',{type:'module'});let pending,measurement=null;const measurements=[];
 const call=data=>abortable(new Promise((resolve,reject)=>{
  if(pending){reject(Error('Concurrent shared surface request'));return;}
  const timer=setTimeout(()=>{pending=null;worker.terminate();reject(Error('Shared surface request timed out'));},120000);
  pending={resolve,reject,timer,measurement,op:data.op,layers:data.layers,queries:data.capacities?.length,sentAt:performance.timeOrigin+performance.now()};
  try{worker.postMessage(data);}catch(error){clearTimeout(timer);pending=null;reject(error);}
 }),signal);
 worker.onmessage=({data})=>{const p=pending;pending=null;if(!p)return;clearTimeout(p.timer);if(p.measurement&&!data.error){if(!Number.isFinite(data.operationMs)||data.operationMs<0){p.reject(Error('Invalid compiled operation time'));return;}p.measurement.rpc_count++;p.measurement.worker_operation_ms+=data.operationMs;p.measurement.rpc_roundtrip_ms+=performance.timeOrigin+performance.now()-p.sentAt;}if(diagnostics&&data.timing)measurements.push({op:p.op,layers:p.layers,queries:p.queries,sentAt:p.sentAt,...data.timing,observedAt:performance.timeOrigin+performance.now()});data.error?p.reject(Error(data.error)):p.resolve(data);};
 worker.onerror=e=>{clearTimeout(pending?.timer);pending?.reject(Error(e.message));pending=null;};
 worker.onmessageerror=()=>{clearTimeout(pending?.timer);pending?.reject(Error('Unreadable shared surface response'));pending=null;};
 try{
  const module=await WebAssembly.compile(bytes),boundMemory=new WebAssembly.Memory({initial:manifest.pages,maximum:manifest.pages,shared:true});
  const boundKernel=(await WebAssembly.instantiate(module,{env:{memory:boundMemory}})).exports,boundCaps=new Uint32Array(boundMemory.buffer,manifest.capacities,model.capacities.length);
  const boundIds=manifest.reductions.reductions.filter(r=>r.kind==='bound').map(r=>r.certificate.receipt_sha256),ruleIndices=new Map(knowledge.rules.map(r=>[r.proposal,boundIds.indexOf(r.sha256)]));
  const ready=await call({op:'prepare',manifest,module,model,threads,diagnostics});
  let run=0;
  return {measurements,beginMeasurements(){measurement={rpc_count:0,worker_operation_ms:0,rpc_roundtrip_ms:0};return measurement;},async markReady(){
    const ready=await call({op:'ready',kernel_sha256:manifest.reductions.kernel_sha256,spec_sha256:manifest.spec_sha256});
    const verify=reply=>{if(!reply.ready||typeof reply.generation!=='string'||reply.kernel_sha256!==manifest.reductions.kernel_sha256||reply.spec_sha256!==spec||!Number.isSafeInteger(reply.contexts)||reply.contexts<1)throw Error('Invalid shared-surface readiness acknowledgement');for(const child of reply.children??[])verify(child);};
    verify(ready);return ready;
   },ruleUpper(proposal,capacities){const index=ruleIndices.get(proposal);if(index===undefined||index<0)throw Error('Compiled rule is not admitted');boundCaps.set(capacities);return boundKernel['bound_'+index]();},compilation:{manifest,omitted_reductions:knowledge.omitted,setup_ms:performance.now()-began,workers:ready.workers},
   async start(){run++;return decodeAllocationDomain((await call({op:'start',run})).output);},
   async advance(layers){return decodeAllocationDomain((await call({op:'advance',layers})).output);},
   async query(capacities,target){return decodeAllocationDomain((await call({op:'query',capacities,target})).output,target);},
   close(){worker.terminate();clearTimeout(pending?.timer);pending?.reject(new DOMException('Shared surface closed','AbortError'));pending=null;}};
 }catch(error){worker.terminate();throw error;}
}
