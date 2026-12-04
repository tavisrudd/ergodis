import {raceResultRow} from './race-ui.mjs';
import {runIndependentChoices,verifyIndependentChoices} from './direct-choice.mjs';
import {runAbortableRace,readyWorkerRace} from './application-client.js';
import {FIT_RUN_FORMAT} from './fit-dense.mjs';
import {runLiveFit} from './live-fit-runner.mjs';
import {readChoiceRace,scheduleChartPaint,observeChartWidth,plot,formatElapsedTime,formatProblemSetup} from './evolve-progress.mjs';
export function checkRepairChoices(workload){
 const {repair:r,input:model}=workload,n=r.levels;
 if(!Number.isInteger(n)||n<1||n>160||r.coordinate_count!==3*n+1||r.target!==n-1||r.common!==n||r.minimal_supports!==(1n<<BigInt(n)).toString())throw Error('Invalid repair topology');
 if(JSON.stringify(r.unavailable)!==JSON.stringify(Array.from({length:n},(_,i)=>i)))throw Error('Invalid unavailable coordinates');
 const expected=Array.from({length:n},(_,level)=>[0,1].map(branch=>({parity:level,data:[level===0?n:level-1,n+1+2*level+branch]}))).flat();
 if(JSON.stringify(r.layers)!==JSON.stringify(expected)||model.families.length!==n+1||model.capacities.some(x=>x!==0))throw Error('Repair compilation mismatch');
 // An independent GF(2) interpretation: common=e0, pair i=e(i+1),
 // parity i=e0+...+e(i+1). Every layer must XOR to zero. The target
 // needs every basis coordinate, so each minimal support contains the
 // common helper and exactly one member of every pair.
 const vectors=Array.from({length:r.coordinate_count},(_,i)=>i<n?(1n<<BigInt(i+2))-1n:i===n?1n:1n<<BigInt(1+Math.floor((i-n-1)/2)));
 if(r.layers.some(l=>l.data.reduce((x,i)=>x^vectors[i],vectors[l.parity])!==0n))throw Error('XOR source interpretation failed');
 if(model.families[0].length!==1||model.families.slice(1).some(f=>f.length!==2))throw Error('Helper-choice multiplicity mismatch');
 const optimum=model.families.reduce((sum,f)=>sum+Math.min(...f.map(load=>load.reduce((a,b)=>a+b,0))),0);
 if(optimum!==r.independent_minimum_cost)throw Error('Repair cost oracle mismatch');
 return optimum;
}

async function runRepairChoiceRaceOwned(root,workload,{signal,displaySignal=null,onProgress=()=>{},priorKnowledge=null,recorded=null}={}){
 const raceGate=readyWorkerRace(recorded?2:3);
 const retainedLabel=priorKnowledge?.results?.[1]?.state?.representation_certificate?'Rechecked representation':'Learned bounds';
 if(priorKnowledge&&(priorKnowledge.kind!=='repair-helper-race'||JSON.stringify(priorKnowledge.model)!==JSON.stringify(workload.input)||JSON.stringify(priorKnowledge.repair)!==JSON.stringify(workload.repair)))throw Error('Learned helper bounds do not match the loaded source');
 const optimum=checkRepairChoices(workload),{input:model,repair}=workload;root.choiceResize?.disconnect();root.choiceCancelPaint?.();
 root.innerHTML='<section class="card"><span class="tag" hidden></span><h2></h2><div class="metrics"><div class="metric"><strong class="choice-space"></strong><span>Valid minimal repair supports</span></div><div class="metric"><strong class="choice-optimum">Searching…</strong><span>Transfer cost · lower is better</span></div></div><div class="choice-status" role="status"></div><p class="choice-setup muted" style="font-size:0.85rem">Preparing workers…</p></section><section class="card"><h2>Full race · logarithmic decision scale</h2><p class="muted"><span class="race-key control">Search without Evolve</span><span class="race-key evolved">Evolve</span><span class="race-key specialized">Specialized Solver</span></p><div class="choice-chart"></div></section><section class="card"><h2>Evolve · first milliseconds</h2><p class="muted">Logarithmic time scale. Checked bounds and representation selection are explained below.</p><div class="choice-detail"></div></section><section class="card"><h2>Checked reductions</h2><div class="choice-events"></div><pre class="choice-proof" style="white-space:pre-wrap;overflow-wrap:anywhere"></pre></section><section class="card"><h2>Selected repair support</h2><p class="choice-witness"></p></section><section class="card"><h2>Workload and comparison scope</h2><p class="choice-source muted"></p><p>Both arms use the same helper choices and up-front source checks. When the objective separates, both can select the independent-choice minimum kernel. Otherwise the blue arm uses general branch-and-bound, while Evolve can add separately discovered cost bounds. Learned-only reruns recheck retained bounds with discovery off. A work-limited search remains an unfinished control. The purple arm scans each independent helper group for its cheapest option in <span class="choice-backend"></span>. All three workers are ready before the race starts. Specialized solver work is reported as options scanned, not search decisions.</p><p>The XOR structure and support count are compiled from the supplied diamond topology. Evolve checks representation applicability or discovers cost bounds; it does not discover this topology. Search decisions and pruned branches are not counts of distinct repair supports.</p></section>';
 const $=name=>root.querySelector('.choice-'+name),points=[{x:0,y:0,arm:'baseline'},{x:0,y:0,arm:'evolved'}],states={},completed={},finished={};
 const discoveryNotice=document.createElement('p');discoveryNotice.className='choice-discovery-status';discoveryNotice.setAttribute('role','status');discoveryNotice.hidden=true;$('status').after(discoveryNotice);
 const reportDiscovery=error=>{if(!error)return;discoveryNotice.hidden=false;discoveryNotice.textContent=`${recorded?'Recorded: ':''}Discovery stopped; exact search continues with any already checked bounds.`;discoveryNotice.title=String(error);};
 root.querySelector('.choice-backend').textContent=recorded?.specialized&&!recorded.specialized.engine?'a recorded JavaScript worker run':'the canonical Ergodis WASM kernel, in its own worker';
 if(recorded&&!recorded.specialized)root.querySelector('.race-key.specialized')?.remove();
 if(recorded){root.querySelector('.tag').textContent='Recorded snapshot · read-only · reported evidence';root.querySelector('.tag').hidden=false;$('optimum').textContent='No optimum reported';for(const heading of root.querySelectorAll('h2'))if(heading.textContent==='Checked reductions')heading.textContent='Recorded reductions';}root.querySelector('h2').textContent=workload.title;$('source').textContent=model.source+(recorded&&!recorded.results.every(r=>r.result_format===FIT_RUN_FORMAT)?' · Recorded clock includes JSON':' · Fit clock includes dense output and caller receipt; JSON and independent checking follow');$('space').textContent=`2^${repair.levels ?? Math.round(Math.log2(Number(repair.minimal_supports)))}`;$('space').title=BigInt(repair.minimal_supports).toLocaleString();
 if(priorKnowledge){root.querySelector('.race-key.evolved').textContent=retainedLabel+' · discovery off';root.querySelectorAll('h2')[2].textContent=retainedLabel+' · first milliseconds';}
 const inspect=e=>{$('proof').textContent=`${recorded?'Recorded lower bound':'Checked lower bound'}: transfer cost ≥ ${e.charges.reduce((n,x)=>n+x,0)} units.\nEach required helper-choice group contributes at least its minimum selected-resource cost. ${recorded?'The trace reports provider checking; use Verify certificates below to check independently.':'The provider checked every alternative before applying this bound.'}\nEpoch ${e.epoch} applied after ${Number(e.nodes).toLocaleString()} decisions.\nSelected resource mask: ${e.point.join(', ')}.`;};
 const paint=scheduleChartPaint(()=>{
  status();const evolved=points.filter(p=>p.arm==='evolved');
  $('chart').replaceChildren(plot(points,{timeAxis:true,xLabel:'Elapsed seconds',yLabel:'Search decisions / option scans · logarithmic scale',yScale:'log',finishes:Object.values(finished),width:Math.max(320,$('chart').clientWidth)}));
  $('detail').replaceChildren(plot(evolved,{timeAxis:true,xLabel:'Elapsed seconds',yLabel:'Evolve decisions / option scans · linear scale',finishes:finished.evolved?[finished.evolved]:[],width:Math.max(320,$('detail').clientWidth)}));
 },{signal:displaySignal});
 root.choiceCancelPaint=paint.cancel;
 root.choiceResize=observeChartWidth(root,paint);
 const status=()=>{$('status').replaceChildren(...['evolved','baseline',...(!recorded||recorded.specialized?['specialized']:[])].map(arm=>{const {row,result,detail:detail}=raceResultRow(document,arm,priorKnowledge?retainedLabel+' · discovery off':null);result.textContent=completed[arm]??'Running…';detail.textContent=arm==='specialized'?Number(states.specialized?.options_scanned??0).toLocaleString()+' options scanned':states[arm]?.representation_certificate?Number(states[arm].representation_certificate.options_scanned).toLocaleString()+' compiled options scanned · checked independent choices':Number(states[arm]?.result.nodes??0).toLocaleString()+' decisions';return row;}));};
 const direct=async()=>{
  if(recorded&&!recorded.specialized)return null;
  const result=recorded?verifyIndependentChoices(model,recorded.specialized):await runIndependentChoices(model,{signal,raceGate,onProgress:s=>{points.push({x:s.elapsed_s,y:s.work_units,arm:'specialized'});paint();}});
  if(signal?.aborted)throw new DOMException('Stopped','AbortError');
  if(recorded)for(const sample of result.samples??[])points.push({x:sample.elapsed_s,y:sample.work_units,arm:'specialized'});
  states.specialized=result;$('setup').textContent=formatProblemSetup(result);finished.specialized={arm:'specialized',label:'Specialized Solver',seconds:result.elapsed_s};
  completed.specialized=`${recorded?'reported optimum':'optimum proved'} in ${formatElapsedTime(result.elapsed_s)}`;paint();paint.flush();return result;
 };
 const [specialized,results]=await Promise.all([direct(),Promise.all([false,true].map(async evolve=>{
  const arm=evolve?'evolved':'baseline';
  const report=s=>{
   if(signal?.aborted)return;
   for(const h of s.history_samples??[])points.push({x:h.seconds,y:Number(h.nodes)+Number(h.options_scanned??0),arm});
   $('setup').textContent=formatProblemSetup((states.specialized?.setup_ms??0)>(s.setup_ms??0)?states.specialized:s);if(evolve)reportDiscovery(s.discoveryError);states[arm]=s;points.push({x:s.seconds,y:Number(s.result.nodes)+Number(s.representation_certificate?.options_scanned??0),arm,label:s.promotion?(recorded?'Recorded cost bound':'Checked cost bound'):undefined,select:s.promotion?()=>inspect(s.promotion):undefined});
   if(s.representation_certificate){const c=s.representation_certificate;$('proof').textContent=`Checked independent choices: all ${c.family_minima.length} groups are required, and the source-derived coordinate bounds meet the base capacities. Sum of family minima = ${c.minimum_total}. The core minimum scan returned a feasible witness at this bound. Inspect and verify the certificate below.`;}
   if(s.promotion){const b=document.createElement('button');b.textContent=`Cost ≥ ${s.promotion.charges.reduce((a,b)=>a+b,0)}`;b.onclick=()=>inspect(s.promotion);$('events').append(b);}
   points.sort((a,b)=>a.x-b.x);paint();onProgress({arm,state:s});
  };
  let result;
  if(recorded){result=recorded.results[evolve?1:0];const timeline=[...result.samples.map(p=>({seconds:p.seconds,state:p.state,result:{...result.state.result,nodes:p.nodes}})),...result.discoveries.map(e=>({seconds:e.seconds,state:result.state.state,result:{...result.state.result,nodes:e.nodes},promotion:e}))].sort((a,b)=>a.seconds-b.seconds);for(const p of timeline)report({...recorded,...result,...p});report({...recorded,...result,...result.state,seconds:result.elapsed_s});}
  else result=await runLiveFit(model,{target:model.families.length,evolve,retainedProposals:evolve&&priorKnowledge?priorKnowledge.results[1].discoveries:null,stride:65536,budget:1000000000,raceGate,signal,onPreparation:message=>{$('setup').textContent=message;},onProgress:report});
  finished[arm]={arm,label:priorKnowledge&&evolve?retainedLabel:undefined,seconds:result.elapsed_s,stopped:result.state.state!=='complete'};
  if(evolve){reportDiscovery(result.discoveryError);if(result.discoveryError)discoveryNotice.textContent=`${recorded?'Recorded: ':''}Discovery stopped; the result uses exact search and any already checked bounds.`;}
  completed[arm]=result.state.state==='complete'?`${recorded?'reported optimum':'optimum proved'} in ${formatElapsedTime(result.elapsed_s)}`:result.state.state==='budget-exhausted'?'work limit reached · unproved':result.state.state;
  if(!recorded&&result.state.result.optimal&&Number(result.state.result.total_capacity)!==optimum)throw Error('Independent repair optimum mismatch');
  if(evolve&&result.state.result.optimal){$('optimum').textContent=`${result.state.result.total_capacity} units · ${recorded?'reported':'proved'}`;
   $('witness').textContent=result.state.result.assignment.map(({demand,loads})=>demand===0?`Common helper H${repair.common}`:`H${repair.levels+1+2*(demand-1)+(loads[1]>0?1:0)}`).join(' · ');
  }
  paint();paint.flush();return result;
 }))]);
 return {specialized,kind:'repair-helper-race',timing_scope:'ready-worker',setup_ms:Math.max(specialized?.setup_ms??0,...results.map(r=>r.setup_ms)),model,repair,results,warm_start:priorKnowledge?{discovery_enabled:false}:null};
}
export function mountLiveFit(root){
const $=id=>root.querySelector('#fit-'+id);let controller=null,previousPaint=null;
window.liveFit={busy:false,result:null};
$('stop').onclick=()=>controller?.abort();
$('start').onclick=async()=>{
 if(controller)return;previousPaint?.cancel();
 controller=new AbortController();window.liveFit.busy=true;$('start').disabled=true;$('stop').hidden=false;$('result').hidden=true;$('proof').replaceChildren();
 const points=[],finishes=[];
 const inspect=event=>{
  const text=document.createElement('pre');text.textContent=`Applied epoch ${event.epoch} after ${Number(event.nodes).toLocaleString()} decisions\nResource mask: [${event.point.join(', ')}]\n${event.formula}\nChecked minimum charges: [${event.charges.join(', ')}]\nPublication → adoption: ${event.latency_ms.toFixed(2)} ms`;
  $('proof').replaceChildren(text);
 };
 const redraw=scheduleChartPaint(()=>{$('chart').replaceChildren(plot(points,{timeAxis:true,xLabel:'Elapsed seconds',yLabel:'Best capacity · resource units',finishes,width:Math.max(320,$('chart').clientWidth)}));});
 previousPaint=redraw;
 try {
  const source=await(await fetch('/ergodis/discovery-workload.json',{signal:controller.signal})).json();
  const model={...source,capacities:[0,0,0],families:[...source.families.slice(0,8),...source.families.slice(32,40),...source.families.slice(56,72)]};
  const raceGate=readyWorkerRace(),progress={};
  const results=await runAbortableRace(controller.signal,signal=>Promise.all([false,true].map(async evolve=>{
   const arm=evolve?'evolved':'baseline';$('mode').textContent='Running';
   const result=await runLiveFit(model,{target:28,budget:200000000,evolve,raceGate,signal,onProgress:s=>{
    progress[arm]=`${evolve?'Evolve + solve':'Search without Evolve'}: ${Number(s.result.nodes).toLocaleString()} decisions`;
    $('status').textContent=Object.values(progress).join(' · ');
    for(const h of s.history_samples??[])if(h.cost!==null)points.push({x:h.seconds,y:Number(h.cost),arm});
    if(s.result.feasible)points.push({x:s.seconds,y:Number(s.result.total_capacity),arm,label:s.promotion?'Epoch '+s.applied_epoch:undefined,select:s.promotion?()=>inspect(s.promotion):undefined});
    if(s.promotion){const button=document.createElement('button');button.textContent='Epoch '+s.applied_epoch;button.onclick=()=>inspect(s.promotion);$('proof').append(button);}
    points.sort((a,b)=>a.x-b.x);redraw();
   }});finishes.push({arm,seconds:result.elapsed_s,stopped:result.state.state!=='complete'});redraw();return result;
  })));
  window.liveFit.result={model,results};
  const last=results.at(-1);if(!last)return;
  const complete=results.length===2&&results.every(r=>r.state.state==='complete');
  if(complete){for(const key of ['total_capacity','added','assignment'])if(JSON.stringify(results[0].state.result[key])!==JSON.stringify(results[1].state.result[key]))throw Error('Comparison mismatch: '+key);}
  $('mode').textContent=complete?'Completed':'Stopped · partial search';
  $('result').hidden=false;$('answer').textContent=last.state.result.feasible?`${last.state.result.total_capacity} resource units${complete?' · optimum proved':' · best found'}`:'No feasible incumbent found';
  $('comparison').title='scheduling-fit-run.le.v1 · solve, witness, dense write/flush and caller receipt; JSON and independent checking excluded';
  $('comparison').textContent=results.map((r,i)=>`${i?'Evolve':'Search without Evolve'}: ${r.elapsed_s.toFixed(3)} s / ${Number(r.state.result.nodes).toLocaleString()} decisions`).join(' · ');
  $('status').textContent=complete?'Identical optimum and witness. Select a bound marker or epoch to inspect its bound.':'The search stopped without an optimality claim.';
  redraw.flush();
 }catch(e){$('mode').textContent='Run failed';$('status').textContent=e.message;}
 finally{window.liveFit.busy=false;controller=null;$('start').disabled=false;$('stop').hidden=true;}
};

}
if(location.pathname==='/ergodis/live-fit'&&document.getElementById('fit-start'))mountLiveFit(document.querySelector('main'));

export function runRepairChoiceRace(root,workload,options={}){return runAbortableRace(options.signal,signal=>runRepairChoiceRaceOwned(root,workload,{...options,signal,displaySignal:options.signal??null}));}

export function showRepairTrace(root,raw){readChoiceRace(raw,'repair-helper-race');return runRepairChoiceRaceOwned(root,{input:raw.model,repair:raw.repair,title:`XOR repair · 2^${raw.repair.levels} helper selections`},{recorded:raw,priorKnowledge:raw.warm_start?raw:null});}
