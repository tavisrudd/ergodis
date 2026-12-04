import {sha256} from './vendor/noble-hashes/sha2.js';
import {hexToBytes,bytesToHex} from './vendor/noble-hashes/utils.js';
import {hashBytes,hashValue} from './fleet-kernel-plan.mjs';
import {lrcWords} from './lrc-dense.mjs';
import {admitRegion} from './capacity-reduction.mjs';
import {verifyCapacityCertificates} from './proof-certificates.mjs';

export const ALLOCATION_RUN_FORMAT='allocation-reduction-run.le.v1';
export const NONE=0xffffffff;
const encoder=new TextEncoder(),decoder=new TextDecoder('utf-8',{fatal:true});
const number=value=>{const n=BigInt(value);if(n<0n||n>BigInt(Number.MAX_SAFE_INTEGER))throw Error('Allocation integer exceeds checker range');return Number(n);};

// The only authority inputs here are externally retained model bytes and request.
export function prepareAllocationRun(originalBytes,{target,x,y,grid:expectedGrid}={}){
 if(!(originalBytes instanceof Uint8Array))throw Error('Original allocation model bytes required');
 const original=JSON.parse(decoder.decode(originalBytes));
 if(original.kind!=='resource-allocation'||original.capacities?.length!==3||!Array.isArray(original.families)||original.families.length>4096||!Number.isInteger(target)||target<0||target>original.families.length||!Array.isArray(x)||!Array.isArray(y)||!x.length||!y.length||x.length*y.length>4096)throw Error('Invalid allocation run request');
 const grid=x.flatMap(a=>y.map(b=>[a,b,original.capacities[2]]));
 if(expectedGrid&&JSON.stringify(expectedGrid)!==JSON.stringify(grid))throw Error('Allocation grid disagrees with external request');
 const model=structuredClone(original);model.query={target,mode:'evaluate'};
 const modelDigest=hashBytes(originalBytes),specDigest=hashValue({model,target,x,y});
 const h=sha256.create().update(encoder.encode('allocation-reduction-run-source-v1')).update(hexToBytes(modelDigest)).update(hexToBytes(specDigest));
 h.update(lrcWords([3,target,original.families.length,...original.capacities]));
 for(const axis of [x,y])h.update(lrcWords([axis.length,...axis]));
 h.update(lrcWords([grid.length,...grid.flat()]));
 return {model,target,x:[...x],y:[...y],grid,modelDigest,specDigest,source:bytesToHex(h.digest())};
}

export async function bindAllocationRun(app,source){
 const b=new Uint8Array(96+4*(source.x.length+source.y.length));
 b.set(lrcWords([0]));b.set(hexToBytes(source.modelDigest),4);b.set(hexToBytes(source.specDigest),36);
 b.set(lrcWords([...source.model.capacities,source.model.families.length,source.target,source.x.length,source.y.length,...source.x,...source.y]),68);
 const reply=await app.session.executeReadout('allocation-run',b,1,undefined,36);
 if(reply.length!==36||new DataView(reply.buffer,reply.byteOffset,reply.byteLength).getUint32(0,true)!==1||bytesToHex(reply.subarray(4))!==source.source)throw Error('Allocation run preparation mismatch');
}
export async function projectAllocationRun(app,bytes){
 const body=new Uint8Array(4+bytes.length);body.set(lrcWords([2]));body.set(bytes,4);
 return JSON.parse(decoder.decode(await app.session.executeReadout('allocation-run',body,1,undefined,32*1024*1024)));
}

export async function replayAllocationArtifacts(artifacts,originalBytes,request){
 const source=prepareAllocationRun(originalBytes,request);
 const {SchedulingApplication}=await import('./application-client.js');
 const app=new SchedulingApplication(source.model);
 try{
  await app.prepare();await bindAllocationRun(app,source);
  const results=[];
  for(const bytes of artifacts)results.push(await replayAllocationRun(Uint8Array.from(bytes),originalBytes,request,bytes=>projectAllocationRun(app,bytes)));
  const arms=new Set(results.map(r=>r.arm));
  if(results.length<2||results.length>3||arms.size!==results.length||!arms.has(0)||!arms.has(1))throw Error('Missing or duplicate allocation arm artifact');
  const limitations=[];
  if(results.some(r=>r.state!==1))limitations.push('Partial or cancelled output does not certify complete grid coverage.');
  if(results.some(r=>r.conditional))limitations.push('Monotone regions rely on recorded exact endpoint solves; endpoint optimality is not independently reproved.');
  return {count:results.reduce((n,r)=>n+r.count,0),claims:results.flatMap(r=>r.claims.map(claim=>['Baseline','Evolved','Reference'][r.arm]+': '+claim)),conditional:limitations.join(' ')||null};
 }finally{app.close();}
}

// A single initialized scalar pool. A failed stage leaves the committed extent
// and count unchanged; reserve checks the whole nested record before writing.
export class AllocationRunJournal {
 constructor(arm,{bytes=32*1024*1024-131072,events=1048576}={}){
  if(!Number.isInteger(bytes)||bytes<16||bytes>32*1024*1024-131072||!Number.isInteger(events)||events<0||events>1048576||![0,1,2].includes(arm))throw Error('Allocation journal budget');
  this.buffer=new Uint8Array(bytes);this.view=new DataView(this.buffer.buffer);this.starts=new Uint32Array(events+1);this.starts[0]=16;this.used=16;this.count=0;this.limit=events;this.arm=arm;this.heldBytes=0;this.heldSlots=0;
 }
 reserve(bytes){if(this.count+this.heldSlots>=this.limit||this.used+this.heldBytes+bytes>this.buffer.length)throw Error('Allocation journal capacity');this.cursor=this.used;return this.count;}
 hold(bytes,slots=1){if(!Number.isSafeInteger(bytes)||bytes<0||!Number.isInteger(slots)||slots<1||this.used+this.heldBytes+bytes>this.buffer.length||this.count+this.heldSlots+slots>this.limit)throw Error('Allocation journal capacity');this.heldBytes+=bytes;this.heldSlots+=slots;return bytes;}
 release(bytes,slots=1){if(bytes>this.heldBytes||slots>this.heldSlots)throw Error('Allocation journal reservation');this.heldBytes-=bytes;this.heldSlots-=slots;}
 u32(n){lrcWords(n,this.view,this.cursor);this.cursor+=4;}
 u64(n){n=Number(n);if(!Number.isSafeInteger(n)||n<0)throw Error('Invalid allocation journal wide integer');this.u32(n%4294967296);this.u32(Math.floor(n/4294967296));}
 commit(){this.used=this.cursor;const index=this.count++;this.starts[this.count]=this.used;return index;}
 eventBytes(index){if(!Number.isInteger(index)||index<0||index>=this.count)throw Error('Unknown allocation event');return this.buffer.subarray(this.starts[index],this.starts[index+1]);}
 bound(p){
  if(p.kind!=='partition-resource-cover.v1'){
   if(p.weights?.length!==3)throw Error('Invalid allocation weights shape');
   this.reserve(24);this.u32(0);for(let i=0;i<3;i++)this.u32(p.weights[i]);this.u64(p.required);return this.commit();
  }
  if(p.genome?.length!==3)throw Error('Invalid allocation cover genome');
  let bytes=20;for(let i=0;i<p.groups.length;i++){const g=p.groups[i];bytes+=12+4*g.jobs.length+8*g.terms.length;}
  this.reserve(bytes);this.u32(1);for(let i=0;i<3;i++)this.u32(p.genome[i]);this.u32(p.groups.length);
  for(let i=0;i<p.groups.length;i++){const g=p.groups[i];if(typeof g.capped!=='boolean')throw Error('Invalid cover Boolean');this.u32(Number(g.capped));this.u32(g.jobs.length);for(let k=0;k<g.jobs.length;k++)this.u32(g.jobs[k]);this.u32(g.terms.length);for(let k=0;k<g.terms.length;k++){const t=g.terms[k];this.u32(t.resource);this.u32(t.quantum);}}
  return this.commit();
 }
 structure(p){
  let bytes=12+12*p.removals.length;for(let i=0;i<p.classes.length;i++)bytes+=4+4*p.classes[i].length;
  this.reserve(bytes);this.u32(2);this.u32(p.removals.length);for(let i=0;i<p.removals.length;i++){const r=p.removals[i];this.u32(r.block);this.u32(r.option);this.u32(r.replacement);}this.u32(p.classes.length);for(let i=0;i<p.classes.length;i++){const g=p.classes[i];this.u32(g.length);for(let k=0;k<g.length;k++)this.u32(g[k]);}return this.commit();
 }
 representation(query,structure,shape,work){
  this.reserve(56);this.u32(3);this.u32(query);this.u32(structure);this.u32(shape.varying_dimensions);this.u64(shape.cells);this.u64(shape.estimated_surface_updates);this.u64(shape.estimated_general_scan);this.u64(shape.workspace_bytes);this.u64(work);return this.commit();
 }
 solved(query,structure,answer){
  this.reserve(44+16*answer.assignment.length);this.u32(4);this.u32(query);this.u32(answer.scheduled);this.u32(structure);
  for(let r=0;r<3;r++){let total=0;for(let i=0;i<answer.assignment.length;i++)total+=answer.assignment[i].loads[r];this.u64(total);}
  this.u32(answer.assignment.length);for(let i=0;i<answer.assignment.length;i++){const a=answer.assignment[i];this.u32(a.demand);for(let r=0;r<3;r++)this.u32(a.loads[r]);}return this.commit();
 }
 exclude(bound,indices){this.reserve(12+4*indices.length);this.u32(5);this.u32(bound);this.u32(indices.length);for(let i=0;i<indices.length;i++)this.u32(indices[i]);return this.commit();}
 region(lower,upper,scheduled){this.reserve(16);this.u32(6);this.u32(lower);this.u32(upper);this.u32(scheduled);return this.commit();}
 regionOutcome(query,region,scheduled){this.reserve(16);this.u32(7);this.u32(query);this.u32(region);this.u32(scheduled);return this.commit();}
 closure(query,witness,upper,prefix,scheduled){this.reserve(24);this.u32(8);this.u32(query);this.u32(witness);this.u32(upper);this.u32(prefix);this.u32(scheduled);return this.commit();}
 async publish(app,state=1){
  this.view.setUint32(0,1,true);this.view.setUint32(4,state,true);this.view.setUint32(8,this.arm,true);this.view.setUint32(12,this.count,true);
  return app.session.executeReadout('allocation-run',this.buffer.subarray(0,this.used),1,undefined,32*1024*1024);
 }
}

export function allocationForwardRequest(op,run,value=0,proposal=null){
 if(op===25)return lrcWords([op,run,value,proposal===null||proposal.kind==='allocation-budget-surface.v1'&&Object.keys(proposal).length===1?0:NONE]);
 const header=lrcWords([op,run,value]);if(!proposal)return header;
 const b=new Uint8Array(header.length+proposal.length);b.set(header);b.set(proposal,header.length);return b;
}
export function allocationFamilySource(families){
 return lrcWords([families.length,...families.flatMap(f=>[f.length,...f.flat()])]);
}
export function allocationForwardStart(op,run,target,capacities,families){
 const prefix=lrcWords([op,run,target,...capacities]),b=new Uint8Array(prefix.length+families.length);
 b.set(prefix);b.set(families,prefix.length);return b;
}
export function allocationForwardCheckpoint(bytes,target){
 if(!(bytes instanceof Uint8Array)||bytes.length<128)throw Error('Invalid allocation checkpoint extent');
 const v=new DataView(bytes.buffer,bytes.byteOffset,bytes.byteLength),u=at=>v.getUint32(at,true),wide=at=>v.getBigUint64(at,true).toString(),states={0:'yielded',1:'complete',3:'cancelled'},count=u(96);
 if(u(0)!==1||!states[u(4)]||!u(8)||u(20)>1||u(24)>1||u(56)>1||u(60)>2||u(100)!==3||count>4096||bytes.length!==128+16*count||bytes.subarray(104,128).some(x=>x!==0)||u(4)===1&&count!==u(12)||u(4)!==1&&count!==0)throw Error('Invalid allocation checkpoint fields');
 const assignment=[];const total=[0,0,0];
 for(let i=0;i<count;i++){const at=128+16*i,loads=[u(at+4),u(at+8),u(at+12)];for(let r=0;r<3;r++)total[r]+=loads[r];assignment.push({demand:u(at),loads});}
 const shape=u(56)?{varying_dimensions:u(60),cells:number(wide(64)),estimated_surface_updates:number(wide(72)),estimated_general_scan:number(wide(80)),workspace_bytes:number(wide(88))}:null;
 return {run:u(8),state:states[u(4)],incumbent:u(12),upper:u(16),representation:u(20)?'budget-envelope':'exact-load',representation_switched:!!u(24),switch_strategy:u(24)?'restart-query':null,completed_layers:u(28),applied_epoch:wide(32),work_units:wide(40),surface_updates:wide(48),representation_shape:shape,result:u(4)===1?{kind:'schedule',scheduled:u(12),complete:true,target_met:u(12)>=target,assignment,total_loads:total.map(String)}:null};
}

// decode must invoke the registered common Rust reader, natively or in WASM.
// No controller result, pending receipt map or baseline answer is an input.
export async function replayAllocationRun(bytes,originalBytes,request,decode){
 const expected=prepareAllocationRun(originalBytes,request),envelope=await decode(bytes,expected.source);
 if(envelope.format!==ALLOCATION_RUN_FORMAT||envelope.authority!=='none'||envelope.source_identity!==expected.source)throw Error('Allocation dense source binding mismatch');
 const p=envelope.payload;
 if(p.model_digest!==expected.modelDigest||p.spec_digest!==expected.specDigest||p.target!==expected.target||p.families!==expected.model.families.length||JSON.stringify(p.capacities)!==JSON.stringify(expected.model.capacities)||JSON.stringify(p.x)!==JSON.stringify(expected.x)||JSON.stringify(p.y)!==JSON.stringify(expected.y)||JSON.stringify(p.grid)!==JSON.stringify(expected.grid.flat()))throw Error('Allocation dense request mismatch');
 const raw={model:expected.model,target:expected.target,spec_sha256:expected.specDigest,grid:{x:expected.x,y:expected.y,fixed:expected.model.capacities[2]},live_evidence:[],evidence:[],representation_adoptions:[],witness_evidence:[],region_evidence:[],closure_evidence:[],queries:[],inferred_queries:[]};
 const receipts=[],answers=[];let structures=0,representations=0;
 const receipt=body=>{const full={spec_sha256:expected.specDigest,...body};return {...full,sha256:hashValue(full)};};
 for(const [i,e] of p.events.entries()){
  let r;
  if(e.tag===0||e.tag===1){
   const proposal=e.tag===0?{weights:e.weights,required:number(e.required)}:{kind:'partition-resource-cover.v1',genome:e.genome,groups:e.groups.map(g=>({...g,terms:g.terms.map(([resource,quantum])=>({resource,quantum}))}))};
   r=receipt({target:raw.target,proposal,role:'original-job-count-upper-bound'});raw.live_evidence.push(r);
  }else if(e.tag===2){
   r=receipt({proposal:{kind:'additive-choice-structure.v1',removals:e.removals.map(([block,option,replacement])=>({block,option,replacement})),classes:e.classes}});
   // All structure admissions are independently checked, including unused ones.
   const {admitStructure}=await import('./structural-discovery.mjs');
   admitStructure({families:raw.model.families,dimensions:3,readout:'max-cardinality'},r.proposal);structures++;
  }else if(e.tag===3){
   const shape=Object.fromEntries(Object.entries(e.shape).map(([key,value])=>[key,number(value)]));
   r=receipt({query_index:e.query_index,proposal:{kind:'allocation-budget-surface.v1'},source_reduction:e.structure===NONE?null:receipts[e.structure].sha256,shape,strategy:'restart-query',prior_general_work:String(e.prior_general_work)});
   // The legacy checker accepts one named structure per invocation.
   const view={...raw,live_evidence:[],representation_adoptions:[r],structure_evidence:e.structure===NONE?null:receipts[e.structure],witness_evidence:[],region_evidence:[],closure_evidence:[],queries:[],evidence:[]};
   verifyCapacityCertificates(view);representations++;
  }else if(e.tag===4){
   r=receipt({query_index:e.query_index,scheduled:e.scheduled,assignment:e.assignment,loads:e.total_loads.map(number)});
   raw.witness_evidence.push(r);raw.queries.push({query_index:e.query_index,scheduled:e.scheduled});answers[e.query_index]=e.scheduled;
  }else if(e.tag===5){
   const premise=receipts[e.bound];
   r=receipt({target:raw.target,rule:p.events[e.bound].tag===0?'target-cheapest-resource-weight-bound.v1':'partition-resource-cover.v1',...(p.events[e.bound].tag===0?premise.proposal:{proposal:premise.proposal}),excluded_indices:e.indices});raw.evidence.push(r);
  }else if(e.tag===6){
   r=receipt({proposal:{kind:'capacity-plateau.v1',lower:p.events[e.lower].query_index,upper:p.events[e.upper].query_index},scheduled:e.scheduled});raw.region_evidence.push(r);
  }else if(e.tag===7){
   const region=receipts[e.region],bound=admitRegion(raw.model,expected.grid,answers,region.proposal);
   if(!bound.contains(expected.grid[e.query_index])||bound.scheduled!==e.scheduled)throw Error('Unproved dense region outcome');
   r=region;raw.inferred_queries.push({query_index:e.query_index,scheduled:e.scheduled,evidence:r.sha256,method:'equal-endpoint-region'});
  }else if(e.tag===8){
   r=receipt({query_index:e.query_index,scheduled:e.scheduled,witness:receipts[e.witness].sha256,upper:e.upper===NONE?null:receipts[e.upper].sha256,...(e.witness_prefix===NONE?{}:{witness_prefix:e.witness_prefix}),rule:e.witness_prefix!==NONE?'checked-witness-prefix-upper-bound':e.upper===NONE?'source-job-count':'checked-source-upper-bound'});
   raw.closure_evidence.push(r);raw.inferred_queries.push({query_index:e.query_index,scheduled:e.scheduled,evidence:r.sha256,method:'witness-and-source-bound'});
  }else throw Error('Unknown dense allocation event');
  receipts[i]=r;
 }
 const verified=verifyCapacityCertificates(raw);
 return {...verified,count:verified.count+structures+representations,claims:[...verified.claims.slice(0,-1),`${structures} structure proposals checked against original source options`,`${representations} representation applicability checks replayed; table optimality still relies on the exact executor`],state:p.state,arm:p.arm,trace:raw};
}
