export const LRC_FORMAT='lrc-request-result.le.v1';
// An existing DataView also supports scalar appends without buffer allocation.
export const lrcWords=(values,output=null,offset=0)=>{
 const scalar=typeof values==='number',n=scalar?1:values.length,b=output??new Uint8Array(n*4),v=b instanceof DataView?b:new DataView(b.buffer,b.byteOffset,b.byteLength);
 for(let i=0;i<n;i++){const x=scalar?values:values[i];if(!Number.isInteger(x)||x<0||x>0xffffffff)throw Error('Invalid LRC word');v.setUint32(offset+4*i,x,true);}
 return b;
};
const append=(...parts)=>{const b=new Uint8Array(parts.reduce((n,p)=>n+p.length,0));let at=0;for(const p of parts){b.set(p,at);at+=p.length;}return b;};
const selectors={count:0,threshold:1,witness:2,'minimum-capacity-upgrades':3};
function equal(a,b){return a.length===b.length&&a.every((v,i)=>v===b[i]);}
function legacy(payload){
 const {selector,values,design,witnesses}=payload;
 const fields=selector===3?null:selector===2?witnesses.flatMap(w=>[w.repaired_count,...w.mode_counts.flat(),...w.total_loads,w.totals_checked]):values;
 const bytes=new Uint8Array(selector===3?56:8*fields.length),v=new DataView(bytes.buffer);
 if(selector===3){if(design.feasible){v.setBigUint64(0,1n,true);v.setBigUint64(8,BigInt(design.added),true);design.capacities.forEach((c,i)=>v.setUint32(16+4*i,c,true));v.setUint32(52,design.probes,true);}}
 else fields.forEach((x,i)=>v.setBigUint64(i*8,BigInt(x),true));
 return bytes;
}
export class LrcDenseStream {
 constructor(session,model){this.session=session;this.model=model.slice();this.cache=new Map();this.records=[];this.bytes=0;this.lastReceipt=null;this.clockScope='Complete LRC artifact stream and final caller receipt included; adaptive child bindings paid; JSON, output hashes and independent checking follow';}
 async reset(){await this.session.executeReadout('lrc-reset',new Uint8Array(),1,undefined,4);}
 async bind(model,name,body){
  if(!Object.hasOwn(selectors,name))throw Error('Unknown LRC operation');
  const wire=append(lrcWords([selectors[name]]),body),keys=append(model,wire);let node=this.cache;
  for(const key of keys){if(!node.has(key))node.set(key,new Map());node=node.get(key);}
  if(node.has('binding'))return node.get('binding');
  const binding=await this.session.executeReadout('lrc-bind',append(model,wire),1,undefined,40);
  if(binding.length!==40)throw Error('Invalid LRC binding reply');
  const record={model:model.slice(),wire,binding};node.set('binding',record);return record;
 }
 async retain(frames){
  const retained=[];
  for(const frame of frames){
   const binding=await this.session.executeReadout('lrc-bind',append(frame.model,frame.wire),1,undefined,40);
   if(binding.length!==40)throw Error('Invalid retained LRC binding');
   const record={model:frame.model,wire:frame.wire,binding};
   await this.session.executeReadout('lrc-retain',append(record.binding.subarray(0,8),frame.artifact),1,undefined,4);
   retained.push({...record,raw:frame.raw});
  }
  return retained;
 }
 async publishRetained(records){
  for(const record of records){
   const artifact=await this.session.executeReadout('lrc-dense',record.binding.subarray(0,8),1,undefined,131072);this.lastReceipt=performance.now();
   this.records.push({...record,artifact});this.bytes+=artifact.length;
   if(this.records.length>256||this.bytes>32*1024*1024)throw Error('LRC output stream capacity');
  }
 }
 async read(name,body,rows=1,run){
  const model=run?.lrcModel??this.model,record=await this.bind(model,name,body),selector=selectors[name],capacity=selector===3?56:rows*(selector===2?232:8);
  const raw=await this.session.executeReadout('lrc-solve',record.binding.subarray(0,8),1,run,Math.max(1,capacity));
  const artifact=await this.session.executeReadout('lrc-dense',record.binding.subarray(0,8),1,run,192+248*rows+288);
  this.lastReceipt=performance.now();
  if(this.records.length>=256||this.bytes+artifact.length>32*1024*1024)throw Error('LRC output stream capacity');
  this.records.push({...record,artifact,raw});this.bytes+=artifact.length;
  return raw;
 }
 async finish(){
  const started=performance.now();
  for(const record of this.records){
   const {artifact,binding,model,wire,raw}=record;
   const value=JSON.parse(new TextDecoder().decode(await this.session.executeReadout('lrc-json',append(binding.subarray(8),artifact),1,undefined,4*1024*1024)));
   if(value.format!==LRC_FORMAT)throw Error('LRC dense format mismatch');
   const p=value.payload,original=append(lrcWords([p.selector]),lrcWords(p.queries.flat()));
   if(!equal(lrcWords(p.model),model)||!equal(original,wire))throw Error('LRC dense source/request mismatch');
   const decoded=legacy(p);if(!equal(decoded,raw))throw Error('LRC dense/control result mismatch');raw.set(decoded);
  }
  const projection_ms=performance.now()-started,checked=performance.now();
  for(const {model,wire,artifact} of this.records){
   const result=await this.session.executeReadout('lrc-replay',append(model,lrcWords([wire.length]),wire,artifact),1,undefined,4);
   if(result.length!==4||new DataView(result.buffer,result.byteOffset,result.byteLength).getUint32(0,true)!==1)throw Error('LRC independent replay refused');
  }
  return {result_format:LRC_FORMAT,readiness:this.session.readiness,operation_timing:this.session.measurement,dense_artifacts:this.records.map(r=>r.artifact),dense_bytes:this.bytes,projection_ms,independent_check_ms:performance.now()-checked};
 }
}
