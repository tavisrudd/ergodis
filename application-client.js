import {StaticFitDenseStream,SchedulingInspectionDenseStream,inspectionCapacity} from './fit-single-dense.mjs';
import {LrcDenseStream,LRC_FORMAT} from './lrc-dense.mjs';
import {FIT_RUN_FORMAT,fitRunCapacity,fitCheckpoint} from './fit-dense.mjs';
import {decodeAllocationDomain} from './allocation-dense.mjs';
import {threadRuntime} from './thread-runtime.mjs';
import {createOwner} from './css-thread-broker.mjs';
const {DESCRIPTOR_CAPACITY,MAX_IO_CAPACITY}=await import(new URL(import.meta.url.startsWith('file:')
  ?'../../../../ergodis/wasm/www/module-host.js':'/ergodis/core/module-host.js',import.meta.url));
// One publication policy for worker telemetry and frame-coalesced charts.
export function chartUpdateRate(){return globalThis.matchMedia?.('(pointer: coarse)').matches?10:15;}
export function workerProgressRate(){return chartUpdateRate()*0.8;}
// Cold application adapters over the canonical public module Worker.
// Preserve the native provider's numeric status; never infer rejection from prose.
export class ModuleStatusError extends Error {
  constructor(status,operation,diagnostic) {
    super(({1:'Input or query rejected',2:'Stale execution handle',3:'Resource capacity exceeded',4:'Readout unsupported',5:'Resource still in use'})[status]||'Module failed');
    this.name='ModuleStatusError';this.status=status;this.operation=operation;
    this.diagnostic=diagnostic??{kind:'diagnostic_unavailable',status,operation,reason:'missing_diagnostic'};
    this.message+=': '+(this.diagnostic.kind==='diagnostic_unavailable'?'Provider diagnostic unavailable ('+this.diagnostic.reason+')':this.diagnostic.code??'Provider diagnostic unavailable');
  }
}
export class ModuleHostError extends Error {
  constructor(code,message) {super(message);this.name='ModuleHostError';this.code=code;}
}
export const isAdmissionRejection=error=>error instanceof ModuleStatusError&&error.status===1&&error.operation===3&&error.effect==='admit';
// The workspace server answers 409 for an asset address from before a served
// file changed. The page then holds old addresses until it is reloaded.
const unavailable=(response,otherwise)=>response.status===409?'The served files changed while the page was open. Reload the page.':otherwise;
const encoder = new TextEncoder();
const uint = (value, name) => {
  if (!Number.isInteger(value) || value < 0 || value > 0xffffffff) throw Error(`Invalid ${name}`);
  return value;
};
const words = values => {
  const bytes = new Uint8Array(values.length * 4), view = new DataView(bytes.buffer);
  values.forEach((value, i) => view.setUint32(i * 4, uint(value, 'integer'), true));
  return bytes;
};
const append = (a, b) => { const out = new Uint8Array(a.length + b.length); out.set(a); out.set(b, a.length); return out; };
const view = bytes => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
const value64 = (bytes, offset = 0) => view(bytes).getBigUint64(offset, true).toString();

export function abortable(promise,signal) {
  if(!signal)return promise;
  return new Promise((resolve,reject)=>{
    const abort=()=>reject(new DOMException('Stopped by user','AbortError'));
    if(signal.aborted){abort();promise.catch(()=>{});return;}
    signal.addEventListener('abort',abort,{once:true});
    promise.then(resolve,reject).finally(()=>signal.removeEventListener('abort',abort));
  });
}

// A race owns its cancellation scope: one failed arm stops its siblings too.
export async function runAbortableRace(parentSignal,run) {
  const controller=new AbortController(),abort=()=>controller.abort();
  if(parentSignal?.aborted)abort();else parentSignal?.addEventListener('abort',abort,{once:true});
  try{return await run(controller.signal);}
  finally{controller.abort();parentSignal?.removeEventListener('abort',abort);}
}

// Discovery workers need the same bounded readiness lifecycle as module RPCs.
export function waitForDiscoveryWorker(worker,{signal,timeoutMs=120000,start=()=>{}}={}) {
  return new Promise((resolve,reject)=>{
    let timer;
    const finish=(error,data)=>{clearTimeout(timer);signal?.removeEventListener('abort',abort);worker.onmessage=null;worker.onerror=null;worker.onmessageerror=null;error?reject(error):resolve(data);};
    const abort=()=>finish(new DOMException('Stopped by user','AbortError'));
    worker.onmessage=({data})=>{if(data?.type==='ready')finish(null,data);else if(data?.type==='error')finish(Error(data.error));};
    worker.onerror=e=>finish(Error(e.message||'Discovery worker failed'));
    worker.onmessageerror=()=>finish(Error('Unreadable discovery response'));
    if(signal?.aborted){abort();return;}
    signal?.addEventListener('abort',abort,{once:true});
    timer=setTimeout(()=>finish(Error('Discovery worker readiness timed out')),timeoutMs);
    try{start();}catch(error){finish(error);}
  });
}

export class ModuleSession {
  constructor(family, schema, {timeoutMs = 120000, prepareTimeoutMs = 10 * timeoutMs, maxPending = 64, onPreparation = ()=>{}, threads = 0, privateRuntime = false, ioLimit = MAX_IO_CAPACITY} = {}) {
    if (!Number.isSafeInteger(timeoutMs) || timeoutMs < 1 || !Number.isSafeInteger(prepareTimeoutMs) || prepareTimeoutMs < 1 || !Number.isSafeInteger(maxPending) || maxPending < 1) throw Error('Invalid request limits');
    if(!Number.isInteger(ioLimit)||ioLimit<DESCRIPTOR_CAPACITY||ioLimit>MAX_IO_CAPACITY)throw Error('I/O capacity');
    this.ioLimit=ioLimit;
    // Preparation spans four RPCs plus hashing and both downloads.
    this.prepareTimeoutMs = prepareTimeoutMs; this.timeoutMs = timeoutMs; this.maxPending = maxPending; this.onPreparation=onPreparation;
    this.family = family; this.schema = schema; this.pending = new Map(); this.next = 0; this.fetchAbort=new AbortController();
    this.threads=threads;
    this.privateRuntime=privateRuntime;
    this.worker = threads||privateRuntime ? createOwner(new URL('./css-thread-module-worker.mjs',import.meta.url),threads||1) : new Worker('/ergodis/core/module-worker.js', {type: 'module'});
    this.worker.onmessage = ({data}) => {
      if (!data || !Number.isSafeInteger(data.id)) { this.close('Malformed module response'); return; }
      const waiting = this.pending.get(data.id); if (!waiting) return;
      if(Object.hasOwn(data,'error')){
        const detail=data.error_detail;
        if(detail?.kind==='provider_refusal'&&Number.isInteger(detail.status)&&detail.status>=1&&detail.status<=5&&Number.isInteger(detail.operation)){
          clearTimeout(waiting.timer);this.pending.delete(data.id);
          waiting.reject(new ModuleStatusError(detail.status,detail.operation,detail.diagnostic));
        }else this.close(new ModuleHostError('remote-failure',String(data.error)));
        return;
      }
      if(data.progress){
        try{waiting.onProgress?.(data.result,data.completedAt,data.history);if(waiting.progressWatchdog){clearTimeout(waiting.timer);waiting.timer=setTimeout(()=>this.close('Module execution stopped reporting progress'),this.timeoutMs);}}catch(error){this.close(error);}
        return;
      }
      clearTimeout(waiting.timer);
      this.pending.delete(data.id);
      this.workerCompletedAt = data.completedAt;
      this.workerOperationMs = data.operationMs;
      if(waiting.measurement){
        if(!Number.isFinite(data.operationMs)||data.operationMs<0){this.close('Invalid Worker operation time');waiting.reject(this.closeError);return;}
        waiting.measurement.rpc_count++;waiting.measurement.worker_operation_ms+=data.operationMs;waiting.measurement.rpc_roundtrip_ms+=performance.now()-waiting.sentAt;
      }
      if(Number.isFinite(data.compilationMs))this.workerCompilationMs=data.compilationMs;
      if(data.history)data.result.history=data.history;
      waiting.resolve(data.result);
    };
    this.worker.onerror = event => this.close(`Module worker failed: ${event.message || 'script load error'}${event.filename?' ('+event.filename+':'+event.lineno+')':''}`);
    this.worker.onmessageerror = () => this.close('Unreadable module response');
  }
  bindAbort(signal) {
    this.unbindAbort?.();this.signal=signal;
    const abort=()=>this.close(new DOMException('Stopped by user','AbortError'));
    this.unbindAbort=()=>signal?.removeEventListener('abort',abort);
    if(signal?.aborted)abort();else signal?.addEventListener('abort',abort,{once:true});
  }
  rpc(data, onProgress, progressWatchdog=false) {
    if (this.closed) return Promise.reject(this.closeError??Error('Session closed'));
    if (this.pending.size >= this.maxPending) return Promise.reject(Error('Module request limit reached'));
    if (this.next >= Number.MAX_SAFE_INTEGER) { this.close('Module request IDs exhausted'); return Promise.reject(Error('Module request IDs exhausted')); }
    return new Promise((resolve, reject) => {
      const id = ++this.next;
      // A timed-out mutation has an unknown outcome: terminate, never retry it.
      const timer = setTimeout(() => this.close('Module request timed out'), this.timeoutMs);
      this.pending.set(id, {resolve, reject, timer, onProgress, progressWatchdog,measurement:this.measurement,sentAt:performance.now()});
      try { this.worker.postMessage({...data, id, generation: this.generation}); }
      catch (error) { clearTimeout(timer); this.pending.delete(id); reject(error); }
    });
  }
  async prepare(model,ioCapacity=4096) {
    if(this.closed)throw this.closeError;
    if(this.preparing||this.prepared)throw Error('Module session is already preparing or prepared');
    this.preparing=true;
    const deadline=setTimeout(()=>this.close(new ModuleHostError('preparation-timeout','Module preparation timed out')),this.prepareTimeoutMs);
    try{
    this.onPreparation("Checking input…");
    model=model.slice();this.originalModel=model.slice();
    this.inputDigest = [...new Uint8Array(await crypto.subtle.digest('SHA-256',model))].map(v=>v.toString(16).padStart(2,'0')).join('');
    const base = `/ergodis/modules/${this.family}/`;
    this.onPreparation("Loading module manifest…");
    const response = await fetch((this.threads||this.privateRuntime ? threadRuntime(this.family).manifest : base + 'manifest.json'),{signal:this.fetchAbort.signal});
    if (!response.ok) throw Error(unavailable(response, 'Module package is unavailable'));
    const manifest = await response.json();
    if (manifest.schema !== this.schema) throw Error('Module schema mismatch');
    // Inspection does not instantiate the executable payload.
    this.onPreparation("Starting worker…");
    await this.rpc({op: 'inspect', manifest});
    this.onPreparation("Loading solver module…");
    const artifact = await fetch(this.threads||this.privateRuntime ? threadRuntime(this.family).wasm : base + manifest.artifact,{signal:this.fetchAbort.signal});
    if (!artifact.ok) throw Error(unavailable(artifact, 'Module payload is unavailable'));
    this.onPreparation("Initializing WASM runtime…");
    this.ioCapacity=Math.max(ioCapacity,model.length,DESCRIPTOR_CAPACITY);
    if(this.ioCapacity>this.ioLimit)throw Error('I/O capacity');
    const loaded = await this.rpc({op: 'load', manifest, threads:this.threads||1, bytes: await artifact.arrayBuffer(),capacity:this.ioCapacity,ioLimit:this.ioLimit});
    this.provider = loaded.handle; this.generation = loaded.generation;
    this.descriptor = loaded.descriptor; this.payload = manifest.sha256;
    this.onPreparation("Compiling problem…");
    const problemStarted=performance.now();
    this.plan = view(await this.call(1, 0n, model, 8)).getBigUint64(0, true);
    this.compilationMs=performance.now()-problemStarted;
    this.onPreparation("Preparing search workspace…");
    this.workspace = view(await this.call(2, this.plan, words([256]), 8)).getBigUint64(0, true);
    this.problemPreparationMs=performance.now()-problemStarted;
    this.onPreparation("Waiting for search workers…");
    this.prepared=true;
    }catch(error){this.close(error);throw this.closeError;}finally{clearTimeout(deadline);this.preparing=false;}
  }
  async reserveIo(capacity) {
    if(this.closed)throw this.closeError;
    if(!Number.isInteger(capacity)||capacity<0||capacity>this.ioLimit)throw Error('I/O capacity');
    if(capacity<=this.ioCapacity)return this.ioCapacity;
    const reserved=await this.rpc({op:'reserve-io',provider:this.provider,capacity});
    if(!Number.isInteger(reserved)||reserved<capacity||reserved>this.ioLimit){const error=new ModuleHostError('response-contract','Malformed I/O reservation');this.close(error);throw error;}
    this.ioCapacity=Math.max(this.ioCapacity,reserved);return this.ioCapacity;
  }
  async call(operation, handle, input, capacity) {
    const required=Math.max(input.length,capacity);
    if(required>this.ioCapacity)await this.reserveIo(required);
    const result = await this.rpc({op: 'call', provider: this.provider, operation, handle, input, capacity});
    if(!result||!Number.isInteger(result.status)||result.status<0||result.status>5||!(result.output instanceof Uint8Array)||result.output.length>capacity||(result.status!==0&&result.output.length!==0)){
      const error=new ModuleHostError('response-contract','Malformed provider readout');this.close(error);throw error;
    }
    if (result.status) throw new ModuleStatusError(result.status,operation,result.diagnostic);
    return result.output;
  }
  async executeLoop(input, {maxBatch=4096,onProgress=()=>{},run=null}={}) {
    if(this.closed)throw this.closeError;
    if(!this.prepared||this.preparing||this.resetting||this.loopActive)throw Error('Execution loop requires a ready idle controller');
    const selector=view(input).getUint32(0,true);
    const format=this.descriptor?.execution_contract?.readouts.find(r=>r.id===selector)?.output_format;
    const version=({'execution-checkpoint.le.v1':1,'search-progress.le.v1':2})[format];
    if(!version)throw Error('Unsupported progress format');
    this.loopActive=true;this.executing=(this.executing??0)+1;
    const decode=(result,completedAt,history)=>{
      if(result?.status!==0||!(result.output instanceof Uint8Array)||result.output.length!==64)throw Error('Invalid execution checkpoint');
      const v=view(result.output),state=['yielded','complete','budget-exhausted','cancelled'][v.getUint32(4,true)];
      if(v.getUint32(0,true)!==version||!state)throw Error('Invalid execution checkpoint header');
      const samples=[];
      if(history){if(!Number.isSafeInteger(history.dropped)||history.dropped<0||!(history.times instanceof Float64Array)||!(history.bytes instanceof Uint8Array)||history.times.length>512||history.bytes.length!==history.times.length*64)throw Error('Invalid checkpoint history');for(let i=0;i<history.times.length;i++){if(!Number.isFinite(history.times[i])||history.times[i]>completedAt||(i&&history.times[i]<history.times[i-1]))throw Error('Invalid checkpoint time');samples.push(decode({status:0,output:history.bytes.subarray(i*64,i*64+64)},history.times[i]));}}
      if(v.getUint32(8,true)!==new DataView(input.buffer,input.byteOffset,input.byteLength).getUint32(4,true))throw Error('Checkpoint run mismatch');
      if(version===2){
        const verdict=['unknown','found','exhausted'][v.getUint32(12,true)];
        const completed=v.getBigUint64(24,true),total=v.getBigUint64(32,true);
        if(!verdict||completed>total||v.getBigUint64(40,true)!==0n||v.getUint32(60,true)!==0||(state==='complete')!==(verdict!=='unknown')||(verdict==='exhausted'&&completed!==total))throw Error('Invalid search progress');
        return {history:samples,history_dropped:history?.dropped??0,run:v.getUint32(8,true),state,verdict,work_units:v.getBigUint64(16,true).toString(),completed_roots:completed.toString(),total_roots:total.toString(),shard:v.getUint32(48,true),shards:v.getUint32(52,true),radius:v.getUint32(56,true),completedAt};
      }
      return {history:samples,history_dropped:history?.dropped??0,run:v.getUint32(8,true),state,applied_epoch:v.getBigUint64(32,true).toString(),bound_prunes:v.getBigUint64(40,true).toString(),work_units:v.getBigUint64(16,true).toString(),objective_cost:v.getBigUint64(24,true).toString(),feasible:!!v.getUint32(12,true),completedAt};
    };
    try{
      const result=await this.rpc({op:'execute-loop',provider:this.provider,handle:run?.workspace??this.workspace,input,maxBatch,hz:workerProgressRate()},(result,time,history)=>onProgress(decode(result,time,history)),true);
      return decode(result,this.workerCompletedAt,result.history);
    }finally{this.loopActive=false;this.executing--;}
  }
  async executeReadout(name, body, records=1, run=(input,capacity)=>this.execute(input,capacity), outputCapacity=null) {
    const contract=this.descriptor?.execution_contract;
    const readout=contract?.readouts.find(r=>r.name===name);
    if(contract?.version!==1||contract.selector!=='u32-le-prefix'||!readout)throw Error('Provider does not declare readout '+name);
    const fixed=readout.output_stride!=null;
    const capacity=fixed?records*readout.output_stride:outputCapacity;
    if(!(body instanceof Uint8Array)||!Number.isSafeInteger(records)||records<1||(!fixed&&records!==1)||!Number.isSafeInteger(capacity)||capacity<1||capacity>32*1024*1024||(!fixed&&capacity>readout.output_max_bytes))throw Error('Readout capacity');
    let output;
    try{output=await run(append(words([readout.id]),body),capacity);}
    catch(error){if(error instanceof ModuleStatusError){error.readout=name;error.effect=readout.effect;}throw error;}
    if((fixed&&output.length!==capacity)||output.length>capacity)throw Error('Provider readout size disagrees with its contract');
    return output;
  }
  beginMeasurements(){
    this.measurement={rpc_count:0,worker_operation_ms:0,rpc_roundtrip_ms:0};return this.measurement;
  }
  async markReady(ioCapacity=DESCRIPTOR_CAPACITY) {
    if(!this.prepared||this.preparing||this.resetting||this.executing||this.pending.size)throw Error('Readiness requires an idle prepared session');
    if(ioCapacity>this.ioCapacity)await this.reserveIo(ioCapacity);
    const began=performance.now();
    // This invokes the provider in its owning Worker without executing a solve.
    // It covers the ABI and descriptor path, not solver entry points or tiering.
    const bytes=await this.call(0,0n,new Uint8Array(),DESCRIPTOR_CAPACITY);
    const descriptor=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(bytes));
    if(JSON.stringify(descriptor)!==JSON.stringify(this.descriptor)){
      const error=new ModuleHostError('readiness-contract','Provider descriptor changed');this.close(error);throw error;
    }
    this.readiness={payload:this.payload,input_sha256:this.inputDigest,generation:this.generation,workspace:this.workspace.toString(),coverage:'provider-descriptor',threads:this.threads||1,preparation_ms:performance.now()-began};
    return this.workerCompletedAt;
  }
  async resetWorkspace() {
    if(this.closed)throw this.closeError;
    if(!this.prepared||this.preparing||this.resetting||this.executing||this.pending.size)throw Error('Workspace reset requires an idle prepared session');
    this.resetting=true;
    try{
    const problemStarted=performance.now();
    this.compilationMs=0;this.workerCompilationMs=0;
    await this.call(4,this.workspace,new Uint8Array(),0);
    this.workspace=view(await this.call(2,this.plan,words([256]),8)).getBigUint64(0,true);
    this.problemPreparationMs=performance.now()-problemStarted;
    }catch(error){this.close(error);throw error;}finally{this.resetting=false;}
  }
  async execute(input, capacity) {
    if(this.closed)throw this.closeError;
    if(!this.prepared||this.preparing||this.resetting)throw Error('Execution requires a ready workspace');
    this.executing=(this.executing??0)+1;
    try{return await this.call(3,this.workspace,input,capacity);}
    finally{this.executing--;}
  }
  async withModel(model, work) {
    const plan=view(await this.call(1,0n,model,8)).getBigUint64(0,true);
    let workspace;
    try {
      workspace=view(await this.call(2,plan,words([256]),8)).getBigUint64(0,true);
      const run=(input,capacity)=>this.call(3,workspace,input,capacity);
      Object.defineProperty(run,'workspace',{value:workspace});
      return await work(run);
    } finally {
      if(workspace!==undefined)await this.call(4,workspace,new Uint8Array(),0);
      await this.call(4,plan,new Uint8Array(),0);
    }
  }
  close(reason = 'Session closed') {
    if (this.closed) return; this.closed = true; this.closeError=reason instanceof Error?reason:Error(reason);this.fetchAbort.abort();this.unbindAbort?.();this.worker.terminate();
    for (const {reject,timer} of this.pending.values()) { clearTimeout(timer); reject(this.closeError); }
    this.pending.clear();
  }
}

export class Application {
  constructor(input, family, schema) { this.input = input; this.family = family; this.schema = schema; }
  async prepare() {
    if(this.running||this.preparing)throw Error('Application operation in progress');
    const epoch=this.lifecycleEpoch??0,input=structuredClone(this.input);
    const session = new ModuleSession(this.family, this.schema, {onPreparation:this.onPreparation,threads:this.threads??0});this.preparing=true;this.preparingSession=session;session.bindAbort(this.signal);
    try {
      await session.prepare(this.modelBytes(input),(this.preparationIoCapacity?.()??this.ioCapacity?.()??4096)+1024);
      if((this.lifecycleEpoch??0)!==epoch)throw Error('Application closed during preparation');
      this.session?.close();this.session=session;this.preparedInput=input;this.mapCache=undefined;
    }catch(error){session.close();throw error;}
    finally{this.preparing=false;this.preparingSession=undefined;}
  }
  async applyPendingCapacities() {
    if(this.running||this.preparing)throw Error('Application operation in progress');
    if(!this.pendingCapacities)return false;
    const pending=this.pendingCapacities,capacities=[...pending],epoch=this.lifecycleEpoch??0;
    const input=structuredClone({...this.input,capacities});
    const next=new ModuleSession(this.family,this.schema);this.preparing=true;this.preparingSession=next;next.bindAbort(this.signal);
    try {
      await next.prepare(this.modelBytes(input),this.preparationIoCapacity?.()??this.ioCapacity?.()??4096);
      if((this.lifecycleEpoch??0)!==epoch)throw Error('Application closed during preparation');
      this.session?.close();this.session=next;this.preparedInput=input;
      this.input.capacities=capacities;
      if(this.pendingCapacities===pending)this.pendingCapacities=undefined;
      this.mapCache=undefined;this.mapCacheFrames=undefined;return true;
    }catch(error){next.close();throw error;}
    finally{this.preparing=false;this.preparingSession=undefined;}
  }
  close() { this.lifecycleEpoch=(this.lifecycleEpoch??0)+1;this.preparingSession?.close();this.session?.close();this.session=undefined; }
  async run() {
    if (!this.session) throw Error('Create a runnable session first');
    if (this.running||this.preparing) throw Error('Application operation in progress');
    const session=this.session;
    // Freeze the cold operation boundary before any await. Family methods use
    // this isolated receiver, never the editable application's next query.
    const execution=Object.assign(Object.create(Object.getPrototypeOf(this)),this,{
      input:structuredClone(this.preparedInput??this.input),query:structuredClone(this.query),
      resourceNames:this.resourceNames&&[...this.resourceNames],session,
    });
    if(this.family==='scheduling')execution.clockScope=undefined;
    const identity={family:this.family,schema:this.schema,query:structuredClone(execution.query),
      payload_sha256:session.payload,input_sha256:session.inputDigest,
      plan_handle:session.plan.toString(),host_generation:session.generation,scope:this.scope,...(execution.clockScope?{clock_scope:execution.clockScope}:{})};
    // Cancellation is deliberately live; source/query identity is not.
    Object.defineProperty(execution,'stopRequested',{get:()=>this.stopRequested,set:value=>{this.stopRequested=value;}});
    const progress=this.onProgress;
    execution.onProgress=value=>{if(this.session===session&&!session.closed)progress?.(value);};
    this.running=true;let timing=false;
    try{
      const preparation=performance.now();
      await execution.prepareDenseOperation?.();
      const dense_preparation_ms=performance.now()-preparation;
      const started=performance.now();timing=Boolean(execution.denseStream);if(timing){session.beginMeasurements?.();execution.onTiming?.({active:true});}
      const pending=await execution.solve();
      const completed=execution.denseStream?.lastReceipt??null;
      if(timing){execution.onTiming?.({active:false});timing=false;}
      const dense=execution.denseStream?await execution.denseStream.finish():null;
      const answer=execution.deferPresentation?pending():pending;
      if(this.session!==session||session.closed)throw Error('Application session changed during operation');
      // The map is source-only; preserve existing repeated-query reuse.
      if(execution.mapCache){this.mapCache=typeof execution.mapCache==='function'?execution.mapCache():execution.mapCache;this.mapCacheFrames=execution.mapCacheFrames;}
      const result={...identity,answer,elapsed_ms:dense?completed-started:performance.now()-started,independent_certificate:false,...(dense?{...dense,dense_preparation_ms,clock_scope:execution.denseStream.clockScope??'Complete dense output and final caller receipt included; JSON, output hashes and independent checking follow'}:{})};
      this.lastCapture={input:execution.input,result:structuredClone(result),descriptor:structuredClone(session.descriptor)};
      return result;
    }catch(error){if(execution.denseStream)session.close(error);throw error;}finally{if(timing)execution.onTiming?.({active:false});this.running=false;}
  }
}

export class RecoveryApplication extends Application {
  constructor(input) {
    super(input, 'lrc', 'lrc-budget.v1');
    if (input.schema !== this.schema || !Array.isArray(input.capacities) || input.capacities.length !== 9) throw Error('Expected the LRC nine-domain capacity model');
    input.capacities.forEach(v => uint(v, 'capacity')); uint(input.demand, 'repair demand');
    this.query = {extra:uint(input.query?.extra ?? 0, 'budget top-up'), target:uint(input.query?.target ?? input.demand, 'repair target'),mode:['design','optimize'].includes(input.query?.mode)?input.query.mode:'evaluate'};
    this.scope = 'Azure LRC(12,2,2) counted-repair model; capacity units and round-robin demand order of the native kernel.';
  }
  modelBytes(input=this.input) { return words([...input.capacities, input.demand]); }
  preparationIoCapacity(){return 4*1024*1024;}
  presentation(make){return this.deferPresentation?make:make();}
  resolved(value){return typeof value==='function'?value():value;}
  lrcReadout(name,body,rows=1,run){return this.denseStream?this.denseStream.read(name,body,rows,run):this.session.executeReadout(name,body,rows,run);}
  withLrcModel(model,work){return this.session.withModel(model,run=>{Object.defineProperty(run,'lrcModel',{value:model});return work(run);});}
  async prepareDenseOperation(){
    this.deferPresentation=true;this.denseStream=new LrcDenseStream(this.session,this.modelBytes());await this.denseStream.reset();
    const {extra,target,mode}=this.query,bind=(model,name,values)=>this.denseStream.bind(model,name,words(values));
    const model=this.modelBytes();
    if(mode==='design'||mode==='optimize'){
      await bind(model,'minimum-capacity-upgrades',[0,target]);
      if(mode==='optimize')await bind(words([...Array(9).fill(0),this.input.demand]),'minimum-capacity-upgrades',[0,target]);
    }else{
      for(const name of ['count','threshold','witness'])await bind(model,name,[extra,target]);
      const maximum=Math.min(32,this.input.demand,2*(0xffffffff-this.input.capacities[7]),2*(0xffffffff-this.input.capacities[8])+1);
      await bind(model,'count',Array.from({length:maximum+1},(_,i)=>[i,target]).flat());
      const saturation=Math.max(0,2*(this.input.demand-this.input.capacities[7])-1,2*(this.input.demand-this.input.capacities[8]));
      const limit=Math.min(saturation,0xffffffff,2*(0xffffffff-this.input.capacities[7]),2*(0xffffffff-this.input.capacities[8])+1);
      await bind(model,'count',[0,0,limit,0]);
    }
    if(this.mapCache&&this.mapCacheFrames)this.retainedMap=await this.denseStream.retain(this.mapCacheFrames);
    else if(this.mapCache)this.mapCache=undefined;
    if(!this.mapCache){
      const {capacities,demand}=this.input,axis=max=>[...new Set(Array.from({length:Math.min(max,12)+1},(_,i)=>max<=12?i:Math.round(i*max/12)))],floors=axis(Math.min(0xffffffff,2*demand)),totals=axis(Math.max(demand,capacities[7]+capacities[8]));
      for(const floor of floors){const capacitiesAt=capacities.map((v,i)=>i<6?Math.max(v,floor):i>=7?0:v),ordinary=totals.filter(t=>t<=0xffffffff);await bind(words([...capacitiesAt,demand]),'count',ordinary.flatMap(t=>[t,0]));for(const total of totals.filter(t=>t>0xffffffff)){const large=[...capacitiesAt];large[7]=Math.ceil(total/2);large[8]=Math.floor(total/2);await bind(words([...large,demand]),'count',[0,0]);}}
    }
    await this.session.markReady();
  }
  async capacityMap() {
    if(this.mapCache){if(this.retainedMap)await this.denseStream.publishRetained(this.retainedMap);return this.mapCache;}
    const firstFrame=this.denseStream?.records.length??0;
    const {capacities,demand}=this.input;
    const axis=max=>[...new Set(Array.from({length:Math.min(max,12)+1},(_,i)=>max<=12?i:Math.round(i*max/12)))];
    const floors=axis(Math.min(0xffffffff,2*demand));
    const totals=axis(Math.max(demand,capacities[7]+capacities[8]));
    const cells=[];
    for(const floor of floors){
      const model=capacities.map((value,i)=>i<6?Math.max(value,floor):i>=7?0:value);
      const ordinary=totals.filter(total=>total<=0xffffffff);
      const counts=await this.withLrcModel(words([...model,demand]),run=>this.lrcReadout('count',words(ordinary.flatMap(total=>[total,0])),ordinary.length,run));
      ordinary.forEach((total,i)=>cells.push([floor,total,Number(value64(counts,i*8))]));
      // A total across two u32 domains can exceed a single u32 top-up. Load
      // those configurations explicitly instead of truncating the map's axis.
      for(const total of totals.filter(total=>total>0xffffffff)){
        const large=[...model];large[7]=Math.ceil(total/2);large[8]=Math.floor(total/2);
        const count=await this.withLrcModel(words([...large,demand]),run=>this.lrcReadout('count',words([0,0]),1,run));
        cells.push([floor,total,Number(value64(count))]);
      }
    }
    if(this.denseStream)this.mapCacheFrames=this.denseStream.records.slice(firstFrame);
    return this.mapCache=this.presentation(()=>({floors,totals,cells:cells.map(([floor,total,repaired])=>({floor,total,repaired})),sampled:2*demand>12||Math.max(demand,capacities[7]+capacities[8])>12}));
  }
  async design() {
    const optimize=this.query.mode==='optimize';
    const bytes=optimize?await this.withLrcModel(words([...Array(9).fill(0),this.input.demand]),run=>this.lrcReadout('minimum-capacity-upgrades',words([0,this.query.target]),1,run)):await this.lrcReadout('minimum-capacity-upgrades',words([0,this.query.target]));
    if(value64(bytes)!=='1'){const map=await this.capacityMap();return this.presentation(()=>({kind:'design',feasible:false,capacity_map:this.resolved(map)}));}
    const capacities=Array.from({length:9},(_,i)=>view(bytes).getUint32(16+i*4,true));
    const checked=await this.withLrcModel(words([...capacities,this.input.demand]),async run=>{
      const count=await this.lrcReadout('count',words([0,this.query.target]),1,run),witness=await this.lrcReadout('witness',words([0,this.query.target]),1,run);
      return {count,witness};
    });
    if(BigInt(value64(checked.count))<BigInt(this.query.target))throw Error('Proposed configuration failed the forward repair query');
    const map=await this.capacityMap();
    return this.presentation(()=>({kind:'design',feasible:true,optimal:true,objective:optimize?'minimum-total-capacity':'minimum-additions',added:capacities.reduce((s,c,i)=>s+BigInt(Math.max(0,c-this.input.capacities[i])),0n).toString(),removed:capacities.reduce((s,c,i)=>s+BigInt(Math.max(0,this.input.capacities[i]-c)),0n).toString(),total_capacity:capacities.reduce((s,c)=>s+BigInt(c),0n).toString(),capacities,base_capacities:[...this.input.capacities],
      probes:view(bytes).getUint32(52,true),...this.readWitness(checked.count,checked.witness),capacity_map:this.resolved(map)}));
  }
  readWitness(count,witness){return {repaired:value64(count),
    mode_counts:Array.from({length:6},(_,d)=>Array.from({length:3},(_,m)=>value64(witness,8+(d*3+m)*8))),
    total_loads:Array.from({length:9},(_,i)=>value64(witness,152+i*8)),totals_checked:value64(witness,224)};}
  async parityFrontier() {
    const {demand,capacities} = this.input, target = this.query.target;
    // Once each parity domain can serve the whole demand, more parity cannot help.
    const saturation = Math.max(0,2*(demand-capacities[7])-1,2*(demand-capacities[8]));
    const maximum = Math.min(saturation,0xffffffff,
      2*(0xffffffff-capacities[7]),2*(0xffffffff-capacities[8])+1);
    const countAt = async budgets => {
      const bytes = await this.lrcReadout('count',words(budgets.flatMap(extra=>[extra,0])),budgets.length);
      return budgets.map((_,i)=>Number(value64(bytes,i*8)));
    };
    const [baseline,ceiling] = await countAt([0,maximum]);
    // All integer targets for ordinary inputs; larger imports use labelled samples.
    const targets = [...new Set(Array.from({length:Math.min(demand,128)+1},(_,i)=>
      demand<=128?i:Math.floor(i*demand/128)).concat(target))].sort((a,b)=>a-b);
    const points = targets.map(repairs=>({repairs,extra:repairs<=baseline?0:null,
      lo:0,hi:maximum,pending:repairs>baseline&&repairs<=ceiling}));
    // Parallel binary searches use count batches on the existing immutable plan.
    while(points.some(p=>p.pending&&p.hi-p.lo>1)) {
      const active = points.filter(p=>p.pending&&p.hi-p.lo>1);
      const budgets = [...new Set(active.map(p=>Math.floor((p.lo+p.hi)/2)))];
      const counts = new Map(budgets.map((b,i)=>[b,i])), values = await countAt(budgets);
      for(const p of active){const mid=Math.floor((p.lo+p.hi)/2);if(values[counts.get(mid)]>=p.repairs)p.hi=mid;else p.lo=mid;}
    }
    return this.presentation(()=>({points:points.map(p=>({repairs:p.repairs,extra:p.pending?p.hi:p.extra})),
      baseline,ceiling,maximum_extra:maximum,parity_saturated:maximum===saturation,
      sampled:demand>128}));
  }
  async solve() {
    if(['design','optimize'].includes(this.query.mode))return this.design();
    const {extra,target} = this.query;
    const count = await this.lrcReadout('count',words([extra,target]));
    const threshold = await this.lrcReadout('threshold',words([extra,target]));
    const witness = await this.lrcReadout('witness',words([extra,target]));
    // One compiled plan answers a batch of neighboring budget questions.
    const maximum = Math.min(32, this.input.demand,
      2*(0xffffffff-this.input.capacities[7]),2*(0xffffffff-this.input.capacities[8])+1);
    const budgets = Array.from({length:maximum+1}, (_,i)=>i);
    const curve = await this.lrcReadout('count',words(budgets.flatMap(v=>[v,target])),budgets.length);
    const frontier=await this.parityFrontier(),map=await this.capacityMap();
    return this.presentation(()=>({repaired:value64(count), target_met:value64(threshold)==='1',
      mode_counts:Array.from({length:6},(_,d)=>Array.from({length:3},(_,m)=>value64(witness,8+(d*3+m)*8))),
      total_loads:Array.from({length:9},(_,i)=>value64(witness,152+i*8)),
      totals_checked:value64(witness,224),
      curve:budgets.map((budget,i)=>({extra:budget,repaired:value64(curve,i*8)})),
      parity_frontier:this.resolved(frontier),capacity_map:this.resolved(map)}));
  }
}

export class SchedulingApplication extends Application {
  constructor(input){
    super(input,'scheduling','scheduling.v1');
    if(input.schema!==this.schema||!Array.isArray(input.capacities)||!input.capacities.length)throw Error('Expected scheduling resources and capacities');
    input.capacities.forEach(v=>uint(v,'resource capacity'));
    if(input.kind==='gpu-checkpoint'){
      for(const field of ['shard_nodes','node_racks','failed_shards','replacement_nodes'])if(!Array.isArray(input[field]))throw Error('Missing '+field);
      for(const field of ['shard_nodes','node_racks','failed_shards','replacement_nodes'])input[field].forEach(v=>uint(v,field));
      uint(input.data_shards,'data shard count');uint(input.option_budget,'helper option budget');
      if(input.failed_shards.length!==input.replacement_nodes.length||input.capacities.length!==input.node_racks.length+2)throw Error('Checkpoint resource shape mismatch');
      this.demands=input.failed_shards.length;
      this.dataShards=input.data_shards;
      this.resourceNames=[...input.node_racks.map((_,i)=>'GPU '+i+' reads'),'Within-rack transfers','Cross-rack transfers'];
    }else if(input.kind==='resource-allocation'){
      if(!Array.isArray(input.families)||input.families.some(f=>!Array.isArray(f)||f.some(v=>!Array.isArray(v)||v.length!==input.capacities.length)))throw Error('Scheduling option width mismatch');
      input.families.flat(2).forEach(v=>uint(v,'resource load'));
      if(input.resource_names!==undefined&&(!Array.isArray(input.resource_names)||input.resource_names.length!==input.capacities.length||input.resource_names.some(x=>typeof x!=='string'||x.length>80)))throw Error('Invalid resource labels');
      this.demands=input.families.length;this.resourceNames=input.resource_names||input.capacities.map((_,i)=>'Resource '+i);
    }else throw Error('Unsupported scheduling model kind');
    if(input.query?.mode==='helpers'&&input.kind!=='gpu-checkpoint')throw Error('Helper witnesses require a GPU checkpoint source');
    this.query={target:uint(input.query?.target??this.demands,'scheduling target'),mode:['design','optimize','explore','helpers'].includes(input.query?.mode)?input.query.mode:'evaluate'};
    this.query.weight_x=uint(input.query?.weight_x??1,'CPU capacity weight');this.query.weight_y=uint(input.query?.weight_y??1,'GPU capacity weight');
    this.clockScope=undefined;
    this.scope='Exact maximum feasible batch under simultaneous resource capacities; native adaptive scheduler. This does not assign job-shop start times.';
  }
  async prepareDenseOperation(){
    if(['evaluate','helpers','explore'].includes(this.query.mode)){
      this.deferPresentation=true;this.denseStream=new SchedulingInspectionDenseStream(this);await this.denseStream.prepare();await this.session.markReady(this.preparationIoCapacity());return;
    }
    await this.prepareDenseFit({target:this.query.target,keep:this.query.mode==='design',budget:2000000,records:0});
    this.deferPresentation=true;this.denseStream=new StaticFitDenseStream(this);await this.session.markReady(Math.max(this.fitDense.capacity+8,this.fitProjectionCapacity(this.fitDense.families,0)));
  }
  preparationIoCapacity(){if(this.fitJournalRecords===undefined&&['evaluate','helpers','explore'].includes(this.query.mode))return Math.min(32*1024*1024,Math.max(inspectionCapacity(this)+8,this.ioCapacity()*(this.query.mode==='explore'?81:1)+4096,this.query.mode==='helpers'?this.helperOutputCapacity()+4096:0));return this.fitJournalRecords===undefined?(this.ioCapacity()+1024)*16+1024:Math.max(this.fitProjectionCapacity(this.demands,this.fitJournalRecords),fitRunCapacity(this.demands,this.input.capacities.length,this.fitJournalRecords));}
  fitProjectionCapacity(families,records){return Math.min(32*1024*1024,this.ioCapacity()+4096+records*(64+24*families)+24*families);}
  async prepareDenseFit({target,keep=false,budget=20000000,records=256}){
    [target,budget,records].forEach(x=>uint(x,'Fit request'));
    const began=performance.now();
    const prepared=await this.session.executeReadout('fit-run-control',words([0,keep?1:2,target,budget]),1,undefined,40);
    const compilation=performance.now()-began;this.session.compilationMs+=compilation;this.session.problemPreparationMs+=compilation;this.session.workerCompilationMs=(this.session.workerCompilationMs??0)+(this.session.workerOperationMs??0);
    const v=view(prepared);if(v.getUint32(0,true)!==1)throw Error('Fit preparation version');
    const families=v.getUint32(4,true),dimensions=this.input.capacities.length;
    this.fitDense={target,keep,budget,records,families,capacity:fitRunCapacity(families,dimensions,records),source:[...prepared.slice(8)].map(x=>x.toString(16).padStart(2,'0')).join('')};
  }
  async configureDenseFit(){
    const {records,families}=this.fitDense,bytes=8*records*(families+1);
    const result=await this.session.executeReadout('fit-run-control',words([1,records,bytes,0]),1,undefined,8);
    if(view(result).getUint32(0,true)!==1||view(result).getUint32(4,true)!==records)throw Error('Fit journal configuration mismatch');
  }
  async fitCheckpointOperation(name,query){
    const control={'start-fit-checkpoint':2,'start-fit-auto-checkpoint':3,'install-fit-charges-checkpoint':4,'cancel-fit-checkpoint':5}[name];
    const bytes=control===undefined?await this.session.executeReadout(name,words(query)):await this.session.executeReadout('fit-run-control',words([control,...query]),1,undefined,64);
    return fitCheckpoint(bytes,this.fitRun);
  }
  writeDenseFit(){return this.session.executeReadout('fit-run-dense',words([this.fitRun]),1,undefined,this.fitDense.capacity);}
  async projectDenseFit(bytes){
    const {families,records,source}=this.fitDense;
    const capacity=this.fitProjectionCapacity(families,records);
    const projected=JSON.parse(new TextDecoder().decode(await this.session.executeReadout('fit-run-json',bytes,1,undefined,capacity)));
    if(projected.format!==FIT_RUN_FORMAT||projected.source_identity!==source||projected.authority!=='none')throw Error('Fit dense projection binding mismatch');
    return {...projected.payload,run:this.fitRun};
  }
  ioCapacity(){return Math.max(4096,1536+this.demands*(12*this.input.capacities.length+80)+64*this.input.capacities.length);}
  helperOutputCapacity(){
    if(this.input.kind!=='gpu-checkpoint')throw Error('Helper witnesses require a GPU checkpoint source');
    const add=(a,b)=>{const n=a+b;if(!Number.isSafeInteger(n))throw Error('GPU helper output capacity overflow');return n;};
    const multiply=(a,b)=>{const n=a*b;if(!Number.isSafeInteger(n))throw Error('GPU helper output capacity overflow');return n;};
    const resources=this.input.capacities.length,demands=this.demands,dataShards=this.dataShards;
    const base=add(add(multiply(add(multiply(resources,12),80),demands),multiply(resources,64)),512);
    const extra=multiply(add(multiply(dataShards,8),112),demands);
    const capacity=add(base,extra),readout=this.session?.descriptor?.execution_contract?.readouts?.find(row=>row.name==='gpu-helper-witness');
    const maximum=Math.min(32*1024*1024,readout?.output_max_bytes??32*1024*1024);
    if(!Number.isSafeInteger(maximum)||maximum<1||capacity>maximum)throw Error('GPU helper output exceeds the provider limit');
    return capacity;
  }
  modelBytes(input=this.input){return encoder.encode(JSON.stringify(input));}
  sweepMetadata(){
    const axis=base=>[...new Set(Array.from({length:9},(_,i)=>Math.round(Math.min(0xffffffff,Math.max(8,base*2))*i/8)))];
    const x=axis(this.input.capacities[0]),y=axis(this.input.capacities[1]);
    const weights=[uint(this.query.weight_x??1,'CPU capacity weight'),uint(this.query.weight_y??1,'GPU capacity weight')];
    if(weights.some(w=>w>1000000))throw Error('Surface objective weights must be at most 1000000');
    return {kind:'sweep',x,y,weights,labels:this.resourceNames.slice(0,2),cells:[],total:x.length*y.length,complete:false,target:this.query.target,fixed_capacities:this.input.capacities.slice(2)};
  }
  async sweep(){
    if(this.input.kind!=='resource-allocation'||this.input.capacities.length<2)throw Error('Surface exploration requires at least two allocation resources');
    this.stopRequested=false;
    const answer=this.sweepMetadata(),{x,y}=answer;
    // Center-out order reveals the current neighborhood first. Every cell is a
    // completed exact forward solve; blank cells have no inferred value.
    const pending=x.flatMap((a,i)=>y.map((b,j)=>({i,j,a,b}))).sort((a,b)=>Math.abs(a.i-4)+Math.abs(a.j-4)-Math.abs(b.i-4)-Math.abs(b.j-4));
    for(const cell of pending){
      if(this.stopRequested)break;
      const model={...this.input,capacities:[cell.a,cell.b,...this.input.capacities.slice(2)]};
      const bytes=await this.session.withModel(this.modelBytes(model),run=>this.session.executeReadout('allocation',words([this.query.target]),1,run,this.ioCapacity()));
      const solved=JSON.parse(new TextDecoder().decode(bytes));
      answer.cells.push({x:cell.i,y:cell.j,scheduled:solved.scheduled});
      this.onProgress?.(structuredClone(answer));
    }
    answer.complete=answer.cells.length===answer.total;return answer;
  }
  // Each RPC is a real Worker task. A returned yield retains the same Rust
  // frontier; controller messages can install a checked plan before advancing.
  async beginFit({target=this.query.target,keep=true,budget=20000000,automatic=true}={}){
    const run=this.fitRun=(this.fitRun||0)+1;
    if(this.fitDense){
      if(target!==this.fitDense.target||keep!==this.fitDense.keep||budget!==this.fitDense.budget)throw Error('Fit request differs from its prepared binding');
      return this.fitCheckpointOperation(automatic?'start-fit-auto-checkpoint':'start-fit-checkpoint',[run,keep?1:2,target,budget]);
    }
    const name=automatic&&this.session.descriptor.execution_contract.readouts.some(r=>r.name==='start-fit-auto')?'start-fit-auto':'start-fit';
    return this.fitOperation(name,[run,keep?1:2,target,budget]);
  }
  async fitOperation(name,query){return JSON.parse(new TextDecoder().decode(await this.session.executeReadout(name,words(query),1,undefined,this.ioCapacity()+1024)));}
  async denseDomainOperation(kind,query,target=0,count=0){
    const d=this.input.capacities.length,capacity=128+4*d+count*(8+8*d+this.input.families.length*(4+4*d));
    const bytes=await this.session.executeReadout('allocation-domain-dense',words([({start:35,advance:36,query:37,status:38,cancel:39,batch:40})[kind],...query]),1,undefined,capacity);
    const result=decodeAllocationDomain(bytes,target);if(result.run!==this.domainRun)throw Error('Dense domain run mismatch');return result;
  }
  startAllocationDomain(maxima){this.domainRun=(this.domainRun??0)+1;if(this.denseDomain)return this.denseDomainOperation('start',[this.domainRun,maxima.length,...maxima]);return this.fitOperation('start-allocation-domain',[this.domainRun,maxima.length,...maxima]);}
  advanceAllocationDomain(layers=1){if(this.denseDomain)return this.denseDomainOperation('advance',[this.domainRun,layers]);return this.fitOperation('advance-allocation-domain',[this.domainRun,layers]);}
  queryAllocationDomain(capacities,target){if(this.denseDomain)return this.denseDomainOperation('query',[this.domainRun,target,capacities.length,...capacities],target,1);return this.fitOperation('query-allocation-domain',[this.domainRun,target,capacities.length,...capacities]);}
  async queryAllocationDomainBatch(capacities,target){
    if(!Array.isArray(capacities)||capacities.length<1||capacities.length>16)throw Error('Domain batch must contain 1–16 queries');
    const dimensions=this.input.capacities.length;
    if(capacities.some(c=>c.length!==dimensions))throw Error('Domain batch dimension mismatch');
    if(this.denseDomain)return this.denseDomainOperation('batch',[this.domainRun,target,dimensions,capacities.length,...capacities.flat()],target,capacities.length);
    const bytes=await this.session.executeReadout('query-allocation-domain-batch',words([this.domainRun,target,dimensions,capacities.length,...capacities.flat()]),1,undefined,(this.ioCapacity()+1024)*capacities.length+1024);
    return JSON.parse(new TextDecoder().decode(bytes));
  }
  cancelAllocationDomain(){if(this.denseDomain)return this.denseDomainOperation('cancel',[this.domainRun]);return this.fitOperation('cancel-allocation-domain',[this.domainRun]);}
  advanceFit(stride=4096){return this.fitDense?this.fitCheckpointOperation('advance-fit-checkpoint',[this.fitRun,stride]):this.fitOperation('advance-fit',[this.fitRun,stride]);}
  installFitCharges(epoch,charges){if(this.fitDense){uint(epoch,'Fit charge epoch');charges.forEach(x=>uint(x,'Fit charge'));}return this.fitDense?this.fitCheckpointOperation('install-fit-charges-checkpoint',[this.fitRun,epoch,charges.length,...charges]):this.fitOperation('install-fit-charges',[this.fitRun,epoch,charges.length,...charges]);}
  cancelFit(){return this.fitDense?this.fitCheckpointOperation('cancel-fit-checkpoint',[this.fitRun,0]):this.fitOperation('cancel-fit',[this.fitRun,0]);}
  async solve(){
    if(this.denseStream){await this.denseStream.solve();return ()=>this.denseStream.answer;}
    if(this.query.mode==='explore')return this.sweep();
    if(this.query.mode==='helpers')return JSON.parse(new TextDecoder().decode(await this.session.executeReadout('gpu-helper-witness',words([this.query.target]),1,undefined,this.helperOutputCapacity())));
    const name={evaluate:'allocation',design:'fit-target',optimize:'optimize-capacity'}[this.query.mode],query=this.query.mode==='evaluate'?[this.query.target]:[this.query.target,2000000];
    return JSON.parse(new TextDecoder().decode(await this.session.executeReadout(name,words(query),1,undefined,this.ioCapacity())));
  }
}

// Derive display geometry from the same flattened DEM submitted to native/WASM.
// This parses presentation data only. Model admission and solving remain Rust.
export function qecInput(input) {
  if (input.schema!==undefined && input.schema!=='qec-dem.v1') throw Error('Unsupported QEC input schema');
  if (typeof input.dem !== 'string' || encoder.encode(input.dem).length > 8*1024*1024-8) throw Error('Expected a flattened DEM within the module resource limit');
  const coordinates = new Map(), faults = []; let count = 0;
  const toggle = (set, id) => set.has(id) ? set.delete(id) : set.add(id);
  for (const raw of input.dem.split('\n')) {
    const line = raw.split('#')[0].trim(); if (!line) continue;
    for (const hit of line.matchAll(/\bD(\d+)\b/g)) count = Math.max(count, Number(hit[1])+1);
    const detector = line.match(/^detector\(([^)]*)\)\s+D(\d+)$/);
    if (detector) {
      const coords = detector[1].split(',').map(Number);
      if (!coords.every(Number.isFinite)) throw Error('Invalid detector coordinates');
      coordinates.set(Number(detector[2]), coords); continue;
    }
    const error = line.match(/^error\(([^)]*)\)\s+(.+)$/);
    if (error) {
      const detectors = new Set(), observables = new Set(), p = Number(error[1]);
      if (!Number.isFinite(p) || p<=0 || p>=1) throw Error('Invalid fault probability');
      for (const token of error[2].split(/\s+/)) {
        if (token==='^') continue;
        const match = token.match(/^([DL])(\d+)$/); if (!match) throw Error('Invalid error target');
        toggle(match[1]==='D'?detectors:observables,Number(match[2]));
      }
      faults.push({p,detectors:[...detectors],observables:[...observables]}); continue;
    }
    if (!/^logical_observable\s+L\d+$/.test(line)) throw Error('This module requires a flattened, decomposed detector error model');
  }
  if (!Number.isInteger(count) || count<1 || count>4096) throw Error('Detector count exceeds the current module resource envelope');
  const spatial = coordinates.size===count && [...coordinates.values()].every(c=>c.length===3);
  const detectors = Array.from({length:count},(_,id)=>({id,coords:spatial?coordinates.get(id):[id%16,Math.floor(id/16),0]}));
  const syndrome = input.syndrome ?? [];
  if (!Array.isArray(syndrome) || new Set(syndrome).size!==syndrome.length || syndrome.some(v=>!Number.isInteger(v)||v<0||v>=count)) throw Error('Invalid detector syndrome');
  return {...input,detectors,faults,syndrome:[...syndrome],layout:spatial?'space-time':'index',schema:'qec-dem.v1',
    generator:/^[\w .-]{1,100}$/.test(input.generator??'')?input.generator:'Loaded DEM',
    seed:Number.isSafeInteger(input.seed)?input.seed:0,shot:Number.isSafeInteger(input.shot)?input.shot:0};
}

export class QecApplication extends Application {
  constructor(input) {
    input = qecInput(input); super(input, 'qec', 'qec-dem.v1');
    this.clockScope = 'no dense certificate: summary only';
    this.query = {syndrome:[...input.syndrome]};
    this.scope = 'Minimum quantized matching weight on the complete supplied detector graph; not logical maximum-likelihood decoding. Overflow and class-cost availability are explicit. Timing: no dense certificate: summary only.';
  }
  modelBytes(input=this.input) { return append(words([4096,65536]),encoder.encode(input.dem)); }
  packed() {
    const bytes = new Uint8Array(Math.ceil(this.input.detectors.length/64)*8),seen=new Set();
    for (const id of this.query.syndrome) {
      uint(id,'detector ID');if(id>=this.input.detectors.length||seen.has(id))throw Error('Invalid or duplicate detector ID');seen.add(id);
      bytes[id>>>3] |= 1<<(id&7);
    }
    return bytes;
  }
  async solve() {
    const minimum = await this.session.executeReadout('minimum-weight',this.packed());
    const classes = await this.session.executeReadout('class-costs',this.packed());
    return {weight:value64(minimum),observable:view(minimum).getUint32(8,true),
      defects:view(minimum).getUint16(12,true),overflow:minimum[14]!==0,
      classes_available:view(classes).getUint32(12,true)!==0,
      class_weights:[value64(classes,16),value64(classes,24)]};
  }
}

export function applicationFor(key,input) {
  if (key==='qec' && typeof input?.dem==='string') return new QecApplication(input);
  if (key==='scheduling' && input?.schema==='scheduling.v1') return new SchedulingApplication(input);
  if (key==='recovery' && input?.schema==='lrc-budget.v1') return new RecoveryApplication(input);
  return null;
}

// Start together only after all participants have prepared their workers.
export function readyWorkerRace(count=2,{outputParticipants=null}={}){
 if(!Number.isSafeInteger(count)||count<1)throw Error('Invalid race participant count');
 if(outputParticipants!==null&&(!Array.isArray(outputParticipants)||!outputParticipants.length||outputParticipants.length>count||new Set(outputParticipants).size!==outputParticipants.length))throw Error('Invalid output participant subset');
 const outputSessions=outputParticipants===null?null:[...outputParticipants],outputCount=outputSessions?.length??count;
 const arrivals=[];let rejectGate,resolveGate,resolveOutput,rejectOutput;const outputs=new Set();
 const output=new Promise((resolve,reject)=>{resolveOutput=resolve;rejectOutput=reject;});output.catch(()=>{});
 const fail=error=>{rejectGate(error);rejectOutput(error);};
 const gate=new Promise((resolve,reject)=>{resolveGate=resolve;rejectGate=reject;});gate.catch(()=>{});
 return {async ready(session){if(arrivals.includes(session)||arrivals.length>=count){const error=Error('Invalid or repeated readiness participant');fail(error);throw error;}arrivals.push(session);if(arrivals.length===count)Promise.all(arrivals.map(s=>s.markReady())).then(times=>{
  if(times.some(time=>!Number.isFinite(time)))throw Error('Invalid worker readiness time');
  if(outputSessions?.some(session=>!arrivals.includes(session)))throw Error('Output participant is not a ready participant');
  // Release both arms together after every ready acknowledgement. Earlier
  // worker timestamps describe setup, not elapsed solve time. A page monotonic
  // origin also avoids epoch-conversion rounding before the first dispatch.
  resolveGate(performance.now());
 }).catch(fail);return gate;},outputReady(session){if(!arrivals.includes(session)||outputSessions&&!outputSessions.includes(session)||outputs.has(session)){const error=Error('Invalid or repeated output participant');fail(error);return Promise.reject(error);}outputs.add(session);if(outputs.size===outputCount)resolveOutput();return output;},fail};
}

export function problemSetupTimings(sessions,otherMs=0){
 // Use the same slowest preparation for both parts, so the split adds to total.
 const slowest=sessions.reduce((a,b)=>a.problemPreparationMs>=b.problemPreparationMs?a:b);
 return {setup_ms:otherMs+slowest.problemPreparationMs,compilation_ms:slowest.compilationMs,compilation_worker_ms:slowest.workerCompilationMs,other_setup_ms:otherMs+slowest.problemPreparationMs-slowest.compilationMs,compilation_reused:sessions.every(s=>s.compilationMs===0)};
}
