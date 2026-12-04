// Pause authority belongs to this live host. Predicates are compiled and run in Rust.
const encode=new TextEncoder(),decode=new TextDecoder();
export class CssBreakpointController {
 constructor({plan=null,holdMs=null,onStatus=()=>{}}={}){
  this.initialPlan=plan;this.holdMs=holdMs;this.onStatus=onStatus;this.phase='pending';
  this.active=new Set();this.waiters=[];this.statuses=[];this.serial=Promise.resolve();
  this.submissions=Promise.resolve();this.heldMs=0;this.closed=false;
 }
 async connect(sessions,{signal,snapshot}){
  if(this.connected||this.closed)throw Error('Breakpoint controller already used');
  if(!crossOriginIsolated)throw Error('CSS breakpoint clock runtime unavailable');
  this.connected=true;this.sessions=sessions;this.target=sessions.length-1;this.snapshot=snapshot;
  this.signal=signal;this.abort=()=>this.close(new DOMException('Stopped by user','AbortError'));
  signal?.addEventListener('abort',this.abort,{once:true});if(signal?.aborted)this.abort();
  const run=crypto.randomUUID();
  for(let i=0;i<sessions.length;i++){
   const s=sessions[i];
   this.statuses[i]=await this.call(i,{action:'bind',identity:{source_request:'owner-bound',provider:s.payload,run,generation:s.generation,execution:String(i)}});
  }
  this.phase='open';
  if(this.initialPlan)await this.attach(this.initialPlan,{holdMs:this.holdMs});
 }
 async call(i,request){
  if(this.closed)throw this.error??Error('Execution is closed');
  const result=JSON.parse(decode.decode(await this.sessions[i].executeReadout('css-control',encode.encode(JSON.stringify(request)),1,undefined,4096)));
  this.statuses[i]=result;return result;
 }
 operation(build){
  const task=this.serial.then(()=>this.call(this.target,build(this.statuses[this.target])));
  this.serial=task.catch(()=>{});return task;
 }
 get armed(){return this.statuses[this.target]?.state==='armed';}
 get holdDurationMs(){return this.heldMs+(this.holdStarted===undefined?0:performance.now()-this.holdStarted);}
 attach(plan,{holdMs=null}={}){
  return this.operation(s=>({action:'attach',attachment:{role:'host-breakpoint',feature_schema:'css-safe-point.v1',identity:s.identity,expect_epoch:s.epoch,plan,hold_ms:holdMs}}));
 }
 detach(){return this.operation(s=>({action:'detach',identity:s.identity,expect_epoch:s.epoch}));}
 rearm(){return this.operation(s=>({action:'rearm',identity:s.identity,expect_epoch:s.epoch}));}
 async waitOpen(){
  if(this.closed)throw this.error??Error('Execution is closed');
  if(this.phase==='open')return;
  await new Promise((resolve,reject)=>this.waiters.push({resolve,reject}));
 }
 async dispatch(key,run){
  await this.serial;await this.waitOpen();
  this.active.add(key);
  try{return await run();}finally{this.active.delete(key);if(!this.active.size)this.quiescent?.();}
 }
 async boundary(index,pending){
  await this.waitOpen();
  if(index!==this.target)return;
  const status=await this.operation(()=>({action:'observe',event_kind:pending?1:0,pending_proposals:pending}));
  if(status.state!=='paused')return;
  this.phase='quiescing';this.onStatus({state:'quiescing',trigger:status.pause});
  if(this.active.size)await new Promise(resolve=>{this.quiescent=resolve;});
  this.quiescent=null;
  if(this.closed)throw this.error??Error('Execution is closed');
  const snapshots=await this.snapshot();
  this.phase='paused';this.holdStarted=performance.now();this.pause=status.pause;
  const current=this.pause;
  if(current.hold_ms!=null){
   const deadline=this.holdStarted+current.hold_ms;
   const release=()=>{
    if(this.closed||this.pause!==current)return;
    const remaining=deadline-performance.now();
    if(remaining>0)this.timer=setTimeout(release,remaining);
    else this.resume(current.id).catch(error=>this.close(error));
   };
   this.timer=setTimeout(release,current.hold_ms);
  }
  this.onStatus({state:'paused',pause:current,snapshots,solver_work_ms:this.statuses.map(s=>s.solver_work_ms)});
  await this.waitOpen();
 }
 inject(proposal,pauseId){
  if(this.phase!=='paused'||pauseId!==this.pause?.id)return Promise.reject(Error('Stale pause identity'));
  const current=this.pause;
  const task=this.submissions.then(async()=>{
   if(this.phase!=='paused'||this.pause!==current)throw Error('Stale pause identity');
   if(!this.admit)throw Error('Conjecture admission unavailable');
   return this.admit(proposal);
  });
  this.submissions=task.catch(()=>{});return task;
 }
 async resume(pauseId){
  const current=this.pause;
  if(this.phase!=='paused'||!current||pauseId!==current.id)throw Error('Stale pause identity');
  await this.submissions;
  if(this.phase!=='paused'||this.pause!==current)throw Error('Stale pause identity');
  await this.operation(s=>({action:'resume',identity:s.identity,expect_epoch:s.epoch,pause_id:pauseId}));
  clearTimeout(this.timer);this.heldMs+=performance.now()-this.holdStarted;this.holdStarted=undefined;
  this.pause=null;this.phase='open';for(const w of this.waiters.splice(0))w.resolve();
  this.onStatus({state:'resumed',pause_id:pauseId});
 }
 close(error){
  if(this.closed)return;this.closed=true;this.error=error;clearTimeout(this.timer);
  this.signal?.removeEventListener('abort',this.abort);this.quiescent?.();
  for(const w of this.waiters.splice(0))w.reject(error??Error('Execution closed'));
 }
}
