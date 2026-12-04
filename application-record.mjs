import {BundleClient} from '/ergodis/core/bundle-client.js';
import {applicationFor} from '/ergodis/application-client.js';
const encoder=new TextEncoder();
const formats={model:'ergodis.application-model.json.v1',query:'ergodis.application-query.json.v1',representation:'ergodis.application-representation.json.v1',semantics:'ergodis.application-semantics.json.v1',source:'ergodis.application-source.json.v1',result:'ergodis.application-result.json.v1',package:'ergodis.application-package.json.v1'};
const json=(format,value)=>({format,bytes:encoder.encode(JSON.stringify(value))});
export function newRunId(){
 const bytes=crypto.getRandomValues(new Uint8Array(16));let now=BigInt(Date.now());
 for(let i=5;i>=0;i--){bytes[i]=Number(now&255n);now>>=8n;}
 bytes[6]=(bytes[6]&15)|0x70;bytes[8]=(bytes[8]&63)|0x80;
 const hex=[...bytes].map(b=>b.toString(16).padStart(2,'0')).join('');
 return `${hex.slice(0,8)}-${hex.slice(8,12)}-${hex.slice(12,16)}-${hex.slice(16,20)}-${hex.slice(20)}`;
}
export async function captureApplicationRun(capture,runId=newRunId(),{parentBundle=null,parentRecord=null}={}){
 if(!capture?.result||!capture.input)throw Error('No completed application run to record');
 const {input,result,descriptor}=capture,{dense_artifacts,...reported}=result;
 // Snapshots are reported answers. Keep the separate byte stream out of JSON index maps.
 const snapshot=dense_artifacts?{...reported,dense_artifact_count:dense_artifacts.length,dense_artifacts_included:false}:result;
 const domain={lrc:'recovery',qec:'qec',scheduling:'scheduling'}[result.family];
 if(!domain)throw Error('No application record adapter for this family');
 // Logical package identity belongs to the spec. Target payload/instance facts
 // belong to source provenance, so a different target can replay the same spec.
 const representation={family:result.family,schema:result.schema};
 return new BundleClient().capture({runId,mode:'Heuristic',
  model:json(formats.model,{domain,input}),query:json(formats.query,result.query),
  representation:json(formats.representation,representation),
  semantics:json(formats.semantics,{scope:result.scope,authority:'reported-result; not independently certified'}),
  sourceState:json(formats.source,{input_sha256:result.input_sha256,payload_sha256:result.payload_sha256,host_generation:result.host_generation,plan_handle:result.plan_handle,implementation_revision:descriptor?.implementation_revision}),
  snapshot:json(formats.result,snapshot),
  packages:[json(formats.package,{capability:descriptor?.capability??result.family,schema:result.schema})],evidence:[],parentBundle,parentRecord,
 });
}
export function applicationRecordChoices(view){
 const specifications=new Map((view?.specifications??[]).map(spec=>[spec.id,spec]));
 return (view?.records??[]).filter(record=>{
  const spec=specifications.get(record.spec_id);
  return spec?.model?.format===formats.model&&spec.query?.format===formats.query&&spec.representation?.format===formats.representation;
 });
}
export async function inspectApplicationRun(file,view=null,recordId=null){
 const client=new BundleClient();view??=await client.inspect(file);
 if(!Array.isArray(view.records))throw Error('Application bundle records are malformed');
 let record;
 if(view.records.length===1){
  if(recordId!==null&&recordId!==view.records[0].record_id)throw Error('Selected application record is not in this bundle');
  record=view.records[0];
 }else{
  if(recordId===null)return null;
  record=view.records.find(candidate=>candidate.record_id===recordId);
  if(!record)throw Error('Selected application record is not in this bundle');
 }
 const spec=view.specifications.find(s=>s.id===record.spec_id);
 if(spec?.model?.format!==formats.model)return null;
 if(spec.query?.format!==formats.query||spec.representation?.format!==formats.representation)throw Error('Application record formats disagree');
 const snapshot=record.evidence.find(r=>r.format===formats.result);if(!snapshot)throw Error('Application record has no result snapshot');
 const sourceRef=record.source_state;
 const refs=[spec.model,spec.query,spec.representation,snapshot,sourceRef];
 if(refs.slice(0,4).some(ref=>!ref?.included))throw Error('Application record content is missing');
 if(!sourceRef?.included)throw Error('Application source state is missing');
 const content=await client.contentMany(file,refs.map(ref=>ref.id));
 const decode=bytes=>JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(bytes));
 const model=decode(content[0]),query=decode(content[1]),representation=decode(content[2]);
 const result=decode(content[3]);
 if(!result||typeof result!=='object'||!result.answer||typeof result.answer!=='object'||Array.isArray(result.answer)||!query||typeof query!=='object'||Array.isArray(query))throw Error('Application record is malformed');
 const family={recovery:'lrc',qec:'qec',scheduling:'scheduling'}[model.domain];
 if(!family||family!==representation.family||result.family!==family||result.schema!==representation.schema||JSON.stringify(result.query)!==JSON.stringify(query))throw Error('Application record identity mismatch');
 if(sourceRef.format!==formats.source)throw Error('Unsupported application source-state format');
 const source=decode(content[4]);
 const requiredSourceFields=['host_generation','input_sha256','payload_sha256','plan_handle'];
 const allowedSourceFields=new Set([...requiredSourceFields,'implementation_revision']);
 const sourceFields=Object.keys(source??{}).sort(),requiredSorted=[...requiredSourceFields].sort();
 if(!source||typeof source!=='object'||Array.isArray(source)||
    requiredSorted.some(field=>!Object.hasOwn(source,field))||
    sourceFields.some(field=>!allowedSourceFields.has(field)))throw Error('Application source state is malformed');
 const digest=value=>typeof value==='string'&&/^[0-9a-f]{64}$/.test(value);
 const validHostGeneration=(typeof source.host_generation==='string'&&source.host_generation.length>0&&source.host_generation.length<=128)||
  (Number.isSafeInteger(source.host_generation)&&source.host_generation>=0);
 if(!digest(source.input_sha256)||!digest(source.payload_sha256)||
    source.input_sha256!==result.input_sha256||source.payload_sha256!==result.payload_sha256||
    !validHostGeneration||source.host_generation!==result.host_generation||source.plan_handle!==result.plan_handle||
    typeof source.plan_handle!=='string'||!/^\d{1,20}$/.test(source.plan_handle)||
    (Object.hasOwn(source,'implementation_revision')&&(!Number.isSafeInteger(source.implementation_revision)||source.implementation_revision<0)))
   throw Error('Application source state identity mismatch');
 let application;
 try{application=applicationFor(model.domain,model.input);}catch{throw Error('Application model is invalid');}
 if(!application)throw Error('Unsupported application model');
 const modelBytes=application.modelBytes(application.input);
 const actualInputHash=[...new Uint8Array(await crypto.subtle.digest('SHA-256',modelBytes))].map(v=>v.toString(16).padStart(2,'0')).join('');
 if(!digest(result.input_sha256)||result.input_sha256!==actualInputHash)throw Error('Recorded result does not match its application input');
 const isWord=v=>Number.isSafeInteger(v)&&v>=0&&v<=0xffffffff;
 const fields=family==='qec'?['syndrome']:family==='lrc'?['extra','target','mode']:['target','mode','weight_x','weight_y'];
 if(Object.keys(query).some(k=>!fields.includes(k)))throw Error('Unsupported recorded query field');
 if(family==='qec'){
  if(!Array.isArray(query.syndrome)||query.syndrome.length>65536||!query.syndrome.every(isWord)||new Set(query.syndrome).size!==query.syndrome.length)throw Error('Invalid recorded syndrome');
 }else if(!isWord(query.target)||!['evaluate','design','optimize',...(family==='scheduling'?['explore',...(model.input?.kind==='gpu-checkpoint'?['helpers']:[])]:[])].includes(query.mode)||Object.entries(query).some(([k,v])=>k!=='mode'&&!isWord(v))||(family==='lrc'&&!isWord(query.extra)))throw Error('Invalid recorded capacity query');

 return {domain:model.domain,input:model.input,query,result,view,record,spec,file};
}
