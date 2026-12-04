import {lrcWords as words} from './lrc-dense.mjs';
import {hashBytes} from './fleet-kernel-plan.mjs';
const request=(kind,bytes)=>{const b=new Uint8Array(4+bytes.length);b.set(words([kind]));b.set(bytes,4);return b;};
export class StaticFitDenseStream {
 constructor(app){this.app=app;this.lastReceipt=null;}
 async solve(){
  const app=this.app,{target,keep,budget,capacity}=app.fitDense;
  this.artifact=await app.session.executeReadout('fit-dense-operation',words([0,keep?1:2,target,budget]),1,undefined,capacity);this.lastReceipt=performance.now();
 }
 async finish(){
  const app=this.app,started=performance.now();
  const projected=JSON.parse(new TextDecoder().decode(await app.session.executeReadout('fit-dense-operation',request(1,this.artifact),1,undefined,app.fitProjectionCapacity(app.fitDense.families,0))));
  if(projected.format!=='scheduling-fit.le.v1'||projected.source_identity!==app.fitDense.source||projected.authority!=='none')throw Error('Static Fit dense projection binding mismatch');
  this.answer=projected.payload.result;const projection_ms=performance.now()-started,checked=performance.now();
  const replay=await app.session.executeReadout('fit-dense-operation',request(2,this.artifact),1,undefined,4);
  if(replay.length!==4||new DataView(replay.buffer,replay.byteOffset,replay.byteLength).getUint32(0,true)!==1)throw Error('Static Fit byte replay refused');
  return {result_format:'scheduling-fit.le.v1',dense_artifacts:[this.artifact],dense_bytes:this.artifact.length,projection_ms,independent_check_ms:performance.now()-checked,readiness:app.session.readiness,operation_timing:app.session.measurement};
 }
}

export const INSPECTION_FORMATS=['scheduling-evaluate.le.v1','scheduling-helpers.le.v1','scheduling-explore-run.le.v1'];
export function inspectionCapacity(app){
 const d=app.input.capacities.length,f=app.demands,route=app.query.mode,h=route==='helpers'?app.dataShards:0;
 const result=32+8*d+f*(4+4*d+(h?12+4*h:0));
 const total=96+72+4*d+(route==='helpers'?8+result:route==='explore'?32+72+81*(8+4*d)+81*(48+4*d+result):result);
 if(!Number.isSafeInteger(total)||total+8>32*1024*1024)throw Error('Scheduling complete output exceeds the provider limit');
 return total;
}
export class SchedulingInspectionDenseStream {
 constructor(app){this.app=app;this.lastReceipt=null;this.route={evaluate:0,helpers:1,explore:2}[app.query.mode];}
 async prepare(){
  const app=this.app,original=app.session.originalModel??app.modelBytes();
  if(app.session.inputDigest&&hashBytes(original)!==app.session.inputDigest)throw Error('Prepared scheduling original bytes differ');
  this.original=original.slice();this.capacity=inspectionCapacity(app);if(this.route===2){const model=JSON.parse(new TextDecoder().decode(this.original)),labels=model.resource_names??model.capacities.map((_,i)=>'Resource '+i);this.summary=app.sweepMetadata.call({input:model,query:app.query,resourceNames:labels});}
  const prepared=await app.session.executeReadout('scheduling-inspection',words([0,this.route,app.query.target,app.query.weight_x??1,app.query.weight_y??1]),1,undefined,40);
  const v=new DataView(prepared.buffer,prepared.byteOffset,prepared.byteLength);
  if(prepared.length!==40||v.getUint32(0,true)!==1||v.getUint32(4,true)!==this.capacity)throw Error('Scheduling inspection preparation mismatch');
  this.source=[...prepared.subarray(8)].map(v=>v.toString(16).padStart(2,'0')).join('');
 }
 async solve(){
  const app=this.app;app.stopRequested=false;
  await app.session.executeReadout('scheduling-inspection',words([1]),1,undefined,8);
  let completed=1;
  if(this.route===2){
   completed=0;const cells=[];
   while(completed<81&&!app.stopRequested){
    const bytes=await app.session.executeReadout('scheduling-inspection',words([2]),1,undefined,20),v=new DataView(bytes.buffer,bytes.byteOffset,bytes.byteLength);
    if(bytes.length!==20||v.getUint32(0,true)!==1||v.getUint32(4,true)!==completed)throw Error('Scheduling child receipt mismatch');
    cells.push({x:v.getUint32(8,true),y:v.getUint32(12,true),scheduled:v.getUint32(16,true)});completed++;
    app.onProgress?.({...this.summary,cells:[...cells],complete:completed===81});
   }
  }
  this.artifact=await app.session.executeReadout('scheduling-inspection',words([3,completed===81||this.route<2?1:3]),1,undefined,this.capacity);
  this.lastReceipt=performance.now();
 }
 async finish(){
  const app=this.app,started=performance.now(),capacity=Math.min(32*1024*1024,Math.max(app.ioCapacity()*(this.route===2?81:1)+4096,app.input.kind==='gpu-checkpoint'&&this.route===1?app.helperOutputCapacity()+4096:0));
  const decoded=JSON.parse(new TextDecoder().decode(await app.session.executeReadout('scheduling-inspection',request(4,this.artifact),1,undefined,capacity)));
  if(decoded.format!==INSPECTION_FORMATS[this.route]||decoded.source_identity!==this.source||decoded.authority!=='none')throw Error('Scheduling dense projection binding mismatch');
  const p=decoded.payload;
  this.answer=this.route<2?p.result:{kind:'sweep',x:p.x,y:p.y,weights:p.weights,labels:this.summary.labels,cells:p.children.map(c=>({x:c.x,y:c.y,scheduled:c.result.scheduled,result:c.result})),total:81,complete:p.state===1,target:p.target,fixed_capacities:p.capacities.slice(2)};
  const projection_ms=performance.now()-started,checked=performance.now();
  const replay=await app.session.executeReadout('scheduling-inspection',request(5,this.artifact),1,undefined,4);
  if(replay.length!==4||new DataView(replay.buffer,replay.byteOffset,replay.byteLength).getUint32(0,true)!==1)throw Error('Scheduling original-source replay refused');
  return {result_format:INSPECTION_FORMATS[this.route],dense_artifacts:[this.artifact],dense_bytes:this.artifact.length,output_sha256:hashBytes(this.artifact),projection_ms,independent_check_ms:performance.now()-checked,readiness:app.session.readiness,operation_timing:app.session.measurement};
 }
}
