import {ALLOCATION_RUN_FORMAT} from './allocation-run-dense.mjs';
import {abortable,workerProgressRate} from './application-client.js';

// Capability selection depends on source/query shape, never a workload identity.
export function supportsAllocationSurface(model,maxima){
 const f=model.families,d=model.capacities.length;
 if(!f?.length||f.length>4096||d<1||d>16||maxima.length!==d)return false;
 if(f.some(family=>!family.length||family.length>255||family.some(o=>o.length!==d)))return false;
 const varying=[];
 for(let r=0;r<d;r++)if(!f.every(family=>family.every(o=>o[r]===f[0][0][r])))varying.push(r);
 if(varying.length>2)return false;
 const cells=varying.reduce((n,r)=>n*(maxima[r]+1),1);
 return Number.isSafeInteger(cells)&&cells<=2000000&&cells*f.length<=32000000;
}
export async function runAllocationSpecialization(model,{maxima=null,capacities=null,signal,raceGate,onProgress=()=>{},reportProgress=true,publish=null,onTiming=()=>{}}){
 let client,timer,started;const samples=[];
 const emit=p=>{const sample={...p,elapsed_s:p.at===undefined?0:Math.max(0,(p.at-performance.timeOrigin-started)/1000)};delete sample.at;samples.push(sample);onProgress(sample);};
 try{
  const deadline=new Promise((_,reject)=>{timer=setTimeout(()=>reject(Error('Specialized client loading timed out')),30000);});
  const {AllocationClient}=await abortable(Promise.race([import('/ergodis/core/allocation-client.js'),deadline]),signal);
  clearTimeout(timer);
  client=new AllocationClient({signal,progressHz:workerProgressRate(),onProgress:reportProgress?emit:undefined});
  const setup=await client.prepare({dimensions:model.capacities.length,families:model.families,maxima});
  started=await raceGate.ready(client);onTiming(true);
  emit({phase:capacities?'build':'solve',completed_jobs:0,total_jobs:model.families.length,completed_queries:0,total_queries:capacities?.length??0,work_units:0});
  const response=capacities?await client.surface(capacities):await client.independent();
  const assignment=choices=>choices.flatMap((choice,demand)=>choice===0xffffffff?[]:[{demand,loads:model.families[demand][choice].slice()}]);
  let denseAnswers;
  if(publish&&capacities){if(!response.result.witnesses_verified)throw Error('Specialized witness replay missing');denseAnswers=response.result.answers.map(r=>({scheduled:r.scheduled,assignment:assignment(r.choices)}));await publish(denseAnswers);}
  const completed=performance.now(),elapsed_s=Math.max(0,(completed-started)/1000);onTiming(false);
  await raceGate.outputReady?.(client);
  const finish=()=>emit({phase:'complete',completed_jobs:model.families.length,total_jobs:model.families.length,completed_queries:capacities?.length??0,total_queries:capacities?.length??0,work_units:response.result.work_units??response.result.answers?.[0]?.work_units??0,at:publish?performance.timeOrigin+completed:response.at});
  if(!capacities){const r=response.result,witness=assignment(r.choices);finish();return {cost:r.cost,options_scanned:r.work_units,assignment:witness,elapsed_s,setup_ms:setup.preparation_ms,compilation_ms:setup.compilation_ms,other_setup_ms:setup.other_setup_ms,engine:'ergodis-wasm',algorithm:'independent-choice-minimum',samples};}
  if(!response.result.witnesses_verified)throw Error('Specialized witness replay missing');
  const answers=denseAnswers??response.result.answers.map(r=>({scheduled:r.scheduled,assignment:assignment(r.choices)}));
  finish();
  return {...(publish?{result_format:ALLOCATION_RUN_FORMAT}:{}),complete:true,solve_complete:true,elapsed_s,solve_elapsed_s:elapsed_s,setup_ms:setup.preparation_ms,compilation_ms:setup.compilation_ms,other_setup_ms:setup.other_setup_ms,engine:'ergodis-wasm',algorithm:'two-resource-capacity-surface',samples,progress_messages:response.result.progress_messages,progress_post_ms:response.result.progress_post_ms,query_output_ms:response.result.query_output_ms,build_ms:response.result.build_ms,verification_ms:response.result.verification_ms,transitions:response.result.answers[0]?.work_units??0,workspace_bytes:response.result.answers[0]?.workspace_bytes??0,answers};
 }catch(error){raceGate.fail(error);throw error;}finally{onTiming(false);clearTimeout(timer);client?.close();}
}
