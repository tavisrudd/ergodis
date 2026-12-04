import {raceResultRow,createRaceViewScope,createRacePanels} from './race-ui.mjs';
import {abortable} from './application-client.js';
import {renderCertificatePanel,renderCompilationPanel} from './proof-certificates.mjs';
import {runRepairChoiceRace} from './live-fit-view.mjs';
import {inspectReduction} from './reduction-inspector.mjs';
import {runReductionComparison} from './evolve-runner.mjs';
import {scheduleChartPaint,readTrace,discoveryData,plot,formatElapsedTime,formatProblemSetup} from './evolve-progress.mjs';
const $=id=>document.getElementById(id);let imported=false,revision='',controller=null,lastComparison=null,lastPaint=0,activeTrace=null,selectedEvidence=null,inspectedKey=null,inspectedRun=null,pendingKnowledge=null;
let capacityHistory=[],pendingCompiled=false,currentCapacityKind='evolved';
const viewScope=createRaceViewScope();
// Resolve the placeholder dynamically: retiring a domain view replaces its root.
const racePanels=createRacePanels({get results(){return $('grid-race');},get placeholder(){return $('choice-race');},get history(){return $('proposal-history');}});
function clearRunDetails(){const legend=$('fleet-history-legend');if(legend){legend.replaceChildren();legend.hidden=true;}$('remaining').parentElement.querySelector('h2').hidden=false;capacityHistory=[];racePanels.reset();imported=true;for(const id of ['grid-summary','metrics','remaining','coverage','processing','discovery','selected','cascade','payoff','status'])$(id).replaceChildren();$('context').textContent='Ready to race';$('comparison-legend').hidden=true;document.querySelectorAll('[data-warm-summary]').forEach(e=>e.remove());selectedEvidence=null;inspectedKey=null;inspectedRun=null;refreshHistory([]);$('trace').value='';renderCompilationPanel($('compilation-details'),null);renderCertificatePanel($('proof-certificates'),null);$('save-evolve').hidden=true;$('warm-evolve').hidden=true;$('compiled-evolve').hidden=true;lastComparison=null;pendingKnowledge=null;activeTrace=null;if(window.evolveComparison)window.evolveComparison.trace=null;}
function setRunningControls(running){
 $('start-evolve').disabled=running;
 $('compiled-evolve').disabled=running;
 if(running)$('start-evolve').setAttribute('aria-busy','true');else $('start-evolve').removeAttribute('aria-busy');
 $('start-evolve').textContent=running?'Running…':$('evolve-workload').value==='hadamard-sweep'?'Run size sweep':$('evolve-workload').value.startsWith('parameterization-')?'Start discovery':'Start race';
 $('stop-evolve').hidden=!running;
 for(const id of ['trace','campaign','evolve-target','css-radius','css-direction'])$(id).disabled=running;
 $('evolve-workload').disabled=false;
}
const missing='Not recorded for this campaign. Candidate accuracy and behavior classes do not establish solver-state elimination.';
function renderGridSummary(raw){
 const rows=[['evolved',raw],['baseline',raw.baseline],['specialized',raw.specialized]].filter(([,r])=>r);
 $('grid-summary').replaceChildren(...rows.map(([arm,r])=>{
  const {row,result,detail:details}=raceResultRow(document,arm,raw.warm_start?'Learned rules · discovery off':null);
  const seconds=r.solve_elapsed_s??r.samples?.at(-1)?.elapsed_s??0;
  result.textContent=`${r.solve_complete||r.complete?'Finished':'Elapsed'} · ${formatElapsedTime(seconds)}`;
  if(arm==='specialized')details.title='Exact source-derived capacity table. Table construction, query execution and witness replay are included in this race time. This is not a discovered reduction.';
  details.textContent=arm==='specialized'?`${r.answers?.length??r.completed_queries??0} capacity queries · ${Number(r.transitions??0).toLocaleString()} table transitions`:`${r.queries?.length??0} capacity queries solved${r.inferred_queries?.length?' · '+r.inferred_queries.length+' inferred':''}`;
  if(r.query_domain){
   details.replaceChildren();
   const build=document.createElement('div'),queries=document.createElement('div');
   build.textContent=`${r.query_domain.table_layout==='count-resource'?'Count/resource table':'Capacity table'} · ${formatElapsedTime(r.query_domain.build_ms/1000)} · ${Number(r.query_domain.surface_updates).toLocaleString()} transitions`;
   if(r.query_domain.parallel_workers>1)build.textContent+=` · ${r.query_domain.parallel_workers} threads`;
   queries.textContent=`${r.queries?.length??0} table lookups${r.inferred_queries?.length?' · '+r.inferred_queries.length+' inferred':''}`;
   if(r.query_domain.family_substitution){const c=r.query_domain.family_substitution;build.textContent+=` · ${c.original_families} → ${c.retained_families} jobs`;}
   if(r.query_domain.readout_calls!==undefined)queries.title=`${r.query_domain.readout_calls} batched provider readouts`;
   details.append(build,queries);
   details.title='Both arms build the same exact capacity table. Its construction is included in race time. Checked reductions currently save subsequent lookups, not table construction.';
  }
  if(arm==='baseline'&&r.complete&&Number.isInteger(raw.target)&&Array.isArray(r.queries)){
   const feasible=document.createElement('div');
   feasible.textContent=`${r.queries.filter(q=>q.scheduled>=raw.target).length} of ${r.queries.length} configurations meet target ${raw.target}`;
   details.append(feasible);
  }
  return row;
 }));
}
function metric(label,value){const e=document.createElement('div');e.className='metric';const strong=document.createElement('strong');strong.textContent=value;const span=document.createElement('span');span.textContent=label;e.append(strong,span);$('metrics').append(e);}
function select(s,scroll=true,source=activeTrace){selectedEvidence=s.reduction.evidence;if(inspectedKey!==selectedEvidence||inspectedRun!==source.run_id){inspectReduction($('selected'),source,s);inspectedKey=selectedEvidence;inspectedRun=source.run_id;}if(scroll){const box=$('selection').getBoundingClientRect();if(box.top<0||box.bottom>innerHeight)$('selection').scrollIntoView({behavior:'smooth',block:'start'});}}

let historyEvents=[],historyRendered=null,historyLength=0,historyFrame=null;
function refreshHistory(events=historyEvents){
 historyEvents=events;
 if(!$('proposal-history').open){
  if(historyFrame!==null)cancelAnimationFrame(historyFrame);
  historyFrame=null;
  if($('diversity').childElementCount)$('diversity').replaceChildren();
  historyRendered=null;historyLength=0;return;
 }
 if(historyRendered!==events||historyLength>events.length){
  if(historyFrame!==null)cancelAnimationFrame(historyFrame);
  historyFrame=null;historyRendered=events;historyLength=0;$('diversity').replaceChildren();
 }
 if(historyFrame!==null||historyLength===events.length)return;
 historyFrame=requestAnimationFrame(()=>{
  historyFrame=null;
  if(!$('proposal-history').open)return;
  const fragment=document.createDocumentFragment(),end=Math.min(historyLength+128,historyEvents.length);
  for(;historyLength<end;historyLength++){
   const event=historyEvents[historyLength],p=document.createElement('p');
   p.textContent=`g${event.generation} · ${event.status} · ${event.formula||event.reason||(Array.isArray(event.genome)?'Resource weights ['+event.genome.join(', ')+']':'No proposal description recorded')}${event.counterexample?' · load ['+event.counterexample.load.join(', ')+']':''}`;
   fragment.append(p);
  }
  $('diversity').append(fragment);refreshHistory();
 });
}
$('proposal-history').addEventListener('toggle',()=>refreshHistory());

function renderTrace(raw){
 activeTrace=raw;renderGridSummary(raw);const t=readTrace(raw),base=raw.baseline?readTrace(raw.baseline):null;document.querySelector('#comparison-legend .specialized').hidden=!raw.specialized;
 if(base&&(!/^[a-f0-9]{64}$/.test(t.spec_sha256||'')||base.spec_sha256!==t.spec_sha256||base.scope!==t.scope||base.total!==t.total))throw Error('Baseline must use the same scope and original state count');
 racePanels.showResults();
 document.querySelectorAll('[data-warm-summary]').forEach(e=>e.remove());imported=true;$('comparison-legend').hidden=!base;document.querySelector('#comparison-legend .evolved').textContent=raw.warm_start?'Learned rules · discovery off':'Evolve';document.querySelector('#comparison-legend .control').textContent=raw.warm_start?'No learned rules':'Search without Evolve';$('context').textContent='Recorded solve trace · read-only · reported admissions';$('status').textContent=t.scope;$('metrics').replaceChildren();
 if(raw.timing_scope==='ready-worker'){const setup=document.createElement('p');setup.dataset.warmSummary='';setup.className='muted';setup.style.fontSize='0.85rem';setup.textContent=formatProblemSetup([raw,raw.baseline,raw.specialized].filter(Boolean).reduce((a,b)=>(a.setup_ms??0)>=(b.setup_ms??0)?a:b)); $('metrics').after(setup);}
 const last=t.samples.at(-1);if(t.unit==='capacity configurations'){$('remaining').parentElement.querySelector('h2').textContent='Configurations remaining';document.querySelector('#coverage').previousElementSibling.textContent='Configurations covered per second';document.querySelector('#processing').previousElementSibling.textContent='Completed capacity queries per second';}metric(t.unit==='capacity configurations'?'Configurations':'States',t.total.toLocaleString());metric('Unresolved · Evolve',last?.remaining.toLocaleString()??'—');metric('Excluded by reductions',last?.eliminated.toLocaleString()??'—');if(raw.inferred_queries?.length)metric('Inferred answers',raw.inferred_queries.length.toLocaleString());
 const points=(samples,key,arm,source=raw)=>{
  let windowStart=0;
  return samples.map((s,i)=>{
   let value=s[key];
   if(key==='rate'||key==='processing_rate'){
    while(windowStart+1<i&&samples[windowStart+1].elapsed_s<=s.elapsed_s-1)windowStart++;
    const anchor=samples[windowStart],dt=s.elapsed_s-anchor.elapsed_s;
    value=dt>0?Number((key==='rate'?s.covered-anchor.covered:s.processed-anchor.processed))/dt:null;
   }
   return {x:s.elapsed_s,y:value===null?NaN:Number(value),arm,stepAfter:arm==='specialized'&&key==='remaining',markerRadius:s.reduction?.kind==='answer-reuse'?1.6:undefined,markerColor:s.reduction?.kind==='answer-reuse'?'var(--eg-muted)':undefined,label:s.reduction?.id,select:s.reduction?()=>select(s,true,source):undefined};
  }).filter(p=>Number.isFinite(p.y));
 };
 const history=t.unit==='capacity configurations'?capacityHistory.filter(h=>h.raw.run_id!==raw.run_id&&h.kind!==currentCapacityKind):[];
 const series=history.length?[{raw:history[0].raw.baseline,arm:'baseline',label:'Search without Evolve',opacity:.33},...history.map((h,i)=>({raw:h.raw,arm:h.kind+i,label:h.kind==='evolved'?'First Evolve race':h.kind==='compiled'?'Compiled reductions':'Learned reductions',opacity:.33})),{raw,arm:currentCapacityKind,label:currentCapacityKind==='compiled'?'Compiled reductions':'Learned reductions',opacity:1}]:[{raw:raw.baseline,arm:'baseline',label:'Search without Evolve',opacity:1},{raw,arm:currentCapacityKind,label:currentCapacityKind==='compiled'?'Compiled reductions':currentCapacityKind==='learned'?'Learned reductions':'First Evolve race',opacity:1}];
 const plotPoints=key=>series.flatMap(s=>s.raw?points(readTrace(s.raw).samples,key,s.arm,s.raw).map(p=>({...p,opacity:s.opacity})):[]);
 const finishes=series.filter(s=>s.raw?.complete).map(s=>({arm:s.arm,label:s.label,opacity:s.opacity,seconds:s.raw.solve_elapsed_s??s.raw.samples.at(-1).elapsed_s}));
 let legend=$('fleet-history-legend');if(!legend){legend=document.createElement('div');legend.id='fleet-history-legend';$('remaining').before(legend);}
 legend.hidden=t.unit!=='capacity configurations';
 $('remaining').parentElement.querySelector('h2').hidden=t.unit==='capacity configurations';
 if(!legend.hidden){
  $('comparison-legend').hidden=true;
  legend.replaceChildren(...series.flatMap(s=>{
   const label=document.createElement('span'),swatch=document.createElement('span'),name=document.createElement('span'),time=document.createElement('span');
   const color=s.arm.startsWith('compiled')?'var(--eg-d3)':s.arm.startsWith('learned')?'var(--eg-d4)':s.arm==='baseline'?'var(--eg-muted)':'var(--eg-d1)';
   label.className='fleet-legend-label';label.dataset.arm=s.arm;label.style.color=color;label.style.opacity=s.opacity;
   swatch.className='fleet-legend-swatch';swatch.setAttribute('aria-hidden','true');if(s.arm==='baseline')swatch.style.borderTopStyle='dashed';
   name.textContent=s.label;label.append(swatch,name);
   const seconds=s.raw?.solve_elapsed_s??s.raw?.samples.at(-1)?.elapsed_s;
   time.className='fleet-legend-time';time.style.opacity=s.opacity;time.textContent=Number.isFinite(seconds)?`${formatElapsedTime(seconds)} · ${s.raw.complete?'done':'searching'}`:'Preparing…';
   return [label,time];
  }));
 }
 if(history.length&&raw.complete&&raw.baseline?.complete){const p=document.createElement('p');p.dataset.warmSummary='';const original=history[0].raw.baseline.solve_elapsed_s,control=raw.baseline.solve_elapsed_s,learned=[...history].reverse().find(h=>h.kind==='learned');p.textContent=`Original search control rerun: ${formatElapsedTime(control)}; first run ${formatElapsedTime(original)} (${((control/original-1)*100).toFixed(1)}% drift).`;
 if(raw.compilation){p.textContent=`Compiled reductions: ${formatElapsedTime(raw.solve_elapsed_s)}${learned?`; learned rerun ${formatElapsedTime(learned.raw.solve_elapsed_s)}; ${raw.solve_elapsed_s>learned.raw.solve_elapsed_s?'slower':'faster'} by ${formatElapsedTime(Math.abs(raw.solve_elapsed_s-learned.raw.solve_elapsed_s))}`:''}. Kernel emission and loading finished before the race. Retained proof checks finish before the race. Table construction, witness checks and browser first-use costs are included. `+p.textContent;const evidence=document.createElement('details');evidence.dataset.warmSummary='';const title=document.createElement('summary');title.textContent='Compiled kernel evidence';const pre=document.createElement('pre');pre.textContent=JSON.stringify(raw.compilation,null,2);evidence.append(title,pre);$('metrics').after(evidence);}
 $('metrics').after(p);}
 const specializedSamples=(raw.specialized?.samples??[]).map(s=>({...s,remaining:BigInt((s.total_queries??0)-(s.completed_queries??0)),covered:BigInt(s.completed_queries??0),processed:BigInt(s.completed_queries??0)}));
 if(raw.specialized?.complete)finishes.push({arm:'specialized',label:'Specialized Solver',seconds:raw.specialized.elapsed_s});
 $('remaining').replaceChildren(plot([...plotPoints('remaining'),...points(specializedSamples,'remaining','specialized')],{width:Math.max(320,$('remaining').clientWidth),finishes,showFinishLabels:t.unit!=='capacity configurations',showYLabel:t.unit!=='capacity configurations',timeAxis:true,xLabel:raw.timing_scope==='ready-worker'?'Elapsed seconds · ready workers':raw.warm_start?'Elapsed seconds, including preparation and rechecking':'Elapsed seconds, including discovery and preparation',yLabel:t.unit==='capacity configurations'?'Configurations remaining':'States remaining'}));
 $('coverage').replaceChildren(plot([...plotPoints('rate'),...points(specializedSamples,'rate','specialized')],{width:Math.max(320,$('coverage').clientWidth),finishes,showFinishLabels:t.unit!=='capacity configurations',timeAxis:true,xLabel:'Elapsed seconds',yLabel:t.unit==='capacity configurations'?'Configurations covered / second':'Original states covered / second'}));
 $('processing').replaceChildren(plot([...plotPoints('processing_rate'),...points(specializedSamples,'processing_rate','specialized')],{width:Math.max(320,$('processing').clientWidth),finishes,showFinishLabels:t.unit!=='capacity configurations',timeAxis:true,xLabel:'Elapsed seconds',yLabel:t.unit==='capacity configurations'?'Configuration solves / second':'States actually processed / second'}));
 if(raw.warm_start){const p=document.createElement('p');p.className='muted';p.textContent=`Warm start · discovery off. ${raw.warm_start.rechecked_rules} retained rules rechecked before solving.`;$('metrics').after(p);p.dataset.warmSummary='true';}
 $('discovery').textContent=raw.discovery?.length?`${raw.discovery.length} ${raw.warm_start?'retained rules':'reduction proposals'} · ${raw.discovery.filter(e=>e.status==='rejected').length} rejected · ${raw.discovery.filter(e=>e.status==='admitted').length} useful checked rules`:'Separate discovery counters were not supplied in this solve trace.';

 if(raw.discovery?.length){
  const summary=$('discovery').textContent+(raw.discovery_elapsed_s!==undefined?` · Discovery finished at ${formatElapsedTime(raw.discovery_elapsed_s)}`:(raw.warm_start?' · Discovery is off':' · Discovery runs independently of solve'));$('discovery').replaceChildren();const p=document.createElement('p');p.textContent=summary;$('discovery').append(p);
  $('discovery').append(plot(series.filter(run=>run.arm!=='baseline').flatMap(run=>readTrace(run.raw).samples.filter(s=>s.reduction&&s.reduction.kind!=='answer-reuse'&&s.reduction.kind!=='representation-switch').map(s=>({x:run.raw.discovery.find(e=>e.evidence===s.reduction.evidence)?.generation||0,y:Number(s.eliminated),arm:run.arm,opacity:run.opacity,label:s.reduction.id,select:()=>select(s,true,run.raw)}))),{width:Math.max(320,$('discovery').clientWidth),xLabel:'Discovery round',yLabel:'Configurations excluded by checked rules'}));
 }
 if(raw.structure_evidence){const e=raw.structure_evidence,p=document.createElement('p');p.className='muted';p.textContent=`Checked source structure: ${e.distinct_blocks} distinct choice-block classes; ${e.removed_options} dominated or duplicate alternatives removed from subsequent queries.`;$('discovery').append(p);}
 if(raw.inferred_queries?.length){const p=document.createElement('p');p.className='muted';p.textContent=`${raw.inferred_queries.length} capacity answers reused from checked witnesses/bounds or equally solved endpoints.`;$('discovery').append(p);}
 $('history-title').textContent='Proposal history';$('history-summary').textContent=`${raw.discovery?.length??0} recorded proposals · checks and refinements`;
 refreshHistory(raw.discovery||[]);
 const pinned=t.samples.find(s=>s.reduction?.evidence===selectedEvidence);
 if(pinned)select(pinned,false);else{inspectedKey=null;inspectedRun=null;$('selected').textContent='Click or tap a reduction marker to inspect the theorem, its assumptions and proof.';}

 $('cascade').replaceChildren();const table=document.createElement('table');const head=document.createElement('tr');for(const title of ['Reduction','Additional eliminated','Remaining','Elapsed']){const th=document.createElement('th');th.textContent=title;head.append(th);}table.append(head);
 for(const s of t.samples.filter(s=>s.newly_eliminated>0n)){const tr=document.createElement('tr');for(const value of [s.reduction.id,s.newly_eliminated.toLocaleString(),s.remaining.toLocaleString(),formatElapsedTime(s.elapsed_s)]){const td=document.createElement('td');td.textContent=value;tr.append(td);}tr.tabIndex=0;tr.onclick=()=>select(s);tr.onkeydown=e=>{if(e.key==='Enter')select(s)};table.append(tr);}
 $('cascade').append(table);if(table.rows.length===1)$('cascade').textContent='No state eliminations recorded.';
 const b=base?.samples.at(-1),baselineSeconds=raw.baseline?.solve_elapsed_s??b?.elapsed_s,solveSeconds=raw.solve_elapsed_s??last?.elapsed_s,payoff=$('payoff');
 payoff.replaceChildren();
 if(last&&b&&last.remaining===0n&&b.remaining===0n&&Number.isFinite(baselineSeconds)&&Number.isFinite(solveSeconds)&&baselineSeconds>0&&solveSeconds>0){
  const ratio=baselineSeconds/solveSeconds,headline=document.createElement('strong');headline.className='payoff-headline';headline.textContent=ratio>=1?`${ratio.toFixed(2)}× faster with ${raw.warm_start?'learned rules':'Evolve'}`:`${(1/ratio).toFixed(2)}× slower with ${raw.warm_start?'learned rules':'Evolve'}`;payoff.append(headline);
  const times=document.createElement('div');times.className='payoff-times';
  for(const [label,time,kind] of [[raw.warm_start?'Learned rules · discovery off':'Evolve',solveSeconds,'evolved'],[raw.warm_start?'No learned rules':'Search without Evolve',baselineSeconds,'control']]){const item=document.createElement('span'),key=document.createElement('span'),value=document.createElement('strong');key.className='race-key '+kind;key.textContent=label;value.textContent=formatElapsedTime(time);item.append(key,value);times.append(item);}payoff.append(times);
  const note=document.createElement('small');note.className='muted';note.textContent=raw.timing_scope==='ready-worker'?'Solve time · setup excluded · single comparison':'Time to completion · setup included · single comparison';note.title=(raw.timing_scope==='ready-worker'?'Worker startup, WASM loading and problem setup are excluded.':'Includes preparation, browser orchestration and rendering through solve completion.')+' Background discovery time is reported separately. This is one comparison, not a repeated benchmark.';payoff.append(note);
 }else{payoff.textContent=raw.baseline?'Waiting for both searches to finish.':'No comparison recorded.';payoff.title='A speed comparison requires completed searches over the same scope. No finish time is extrapolated.';}

 $('source').title=`Run ${t.run_id}. ${base?'Green: Evolve; dashed blue: search without Evolve.':'No matched baseline supplied.'} Rates use a trailing one-second window (from run start until that window is available). Each capacity query can require different work; Evolve often removes the cheapest queries. ${raw.timing_scope==='ready-worker'?'Times include discovery, checking and solving after the ready-worker gate; problem setup is separate.':'Times include discovery, checking, compilation and solving.'} Partition accounting is checked; evidence references are not replayed.`;
 $('source').textContent=`${base?'Matched search comparison':'Recorded search · no matched comparison'} · ${raw.timing_scope==='ready-worker'?'setup excluded':'setup included'}`;
}
async function refresh(){if(imported)return;try{const response=await fetch('/ergodis/evolve-data.json',{cache:'no-store'});if(!response.ok)throw Error('Campaign telemetry is unavailable');const raw=await response.json();if(imported)return;const key=JSON.stringify(raw);if(key===revision)return;revision=key;const d=discoveryData(raw);$('comparison-legend').hidden=true;$('selected').textContent='No admitted solver reductions were recorded for this campaign.';$('context').textContent='Native campaign telemetry · observation only';$('status').textContent='Discovery measurements are available. This run has no admitted-reduction solve trace; state-space gains and useful solve rates are unavailable.';$('metrics').replaceChildren();metric('Candidates evaluated',d.timed.at(-1)?.y.toLocaleString()??'—');metric('Behavior classes',d.classes.at(-1)?.y.toLocaleString()??'—');metric('Timed samples',d.timed.length.toString());for(const id of ['remaining','coverage','processing','cascade'])$(id).textContent=missing;$('discovery').replaceChildren(plot(d.timed.filter(p=>p.rate!==null).map(p=>({x:p.x,y:p.rate})),{width:Math.max(320,$('discovery').clientWidth),xLabel:'Seconds since first recorded sample',yLabel:'Candidates evaluated / second'}));$('diversity').replaceChildren(plot(d.classes,{width:Math.max(320,$('diversity').clientWidth),xLabel:'Candidates evaluated',yLabel:'Behavior classes discovered'}));$('payoff').textContent='No matched baseline solve or discovery-to-solve cost accounting was recorded.';$('source').textContent='Native telemetry · observation only';$('source').title=`Campaign ${d.run}. Refreshed every two seconds. Historical samples remain recorded observations. ${d.timed.length} timing samples; discovery rates are interval averages.`;$('history-title').textContent='Discovery diversity';$('history-summary').textContent=`${d.classes.at(-1)?.y.toLocaleString()??'—'} behavior classes · ${d.classes.at(-1)?.x.toLocaleString()??'—'} candidates evaluated`;$('history-summary').title='Behavior classes distinguish candidate behavior; they are not counts of proved reductions or eliminated solver states.';}catch(e){if(!imported)$('status').textContent=e.message;}}
$('trace').onchange=async()=>{
 if(controller)return;
 const importEpoch=viewScope.next(),file=$('trace').files[0];
 if(!file)return;
 imported=true;
 try{
  if(file.size>4*1024*1024)throw Error('Trace exceeds 4 MiB');
  const raw=JSON.parse(await file.text());if(importEpoch!==viewScope.current)return;
  let show;
  if(raw.kind==='css-distance-race')show=(await import('./css-view.mjs')).showCssTrace;
  else if(raw.kind==='hadamard-size-sweep')show=(await import('./hadamard-sweep.mjs')).showHadamardSweepTrace;
  else if(raw.kind==='hadamard-race')show=(await import('./hadamard-view.mjs')).showHadamardTrace;
  else if(raw.kind==='repair-helper-race')show=(await import('./live-fit-view.mjs')).showRepairTrace;
  else if(raw.schema!=='ergodis.progress.v1')throw Error('Unsupported trace kind');
  if(importEpoch!==viewScope.current)return;
  clearRunDetails();
  if(show){
   const previous=$('choice-race'),root=previous.cloneNode(false);previous.choiceDispose?.();previous.choiceResize?.disconnect();previous.choiceCancelPaint?.();previous.replaceWith(root);
   await show(root,raw);if(importEpoch!==viewScope.current)return;
   racePanels.showResults('family');
  }else{renderTrace(raw);}
  lastComparison=raw;window.evolveComparison.trace=raw;$('warm-evolve').hidden=true;$('compiled-evolve').hidden=true;$('save-evolve').hidden=false;
  $('context').textContent='Recorded snapshot · read-only · reported evidence';$('status').textContent='Imported trace. Certificate verification is a separate action.';
  renderCertificatePanel($('proof-certificates'),raw.kind==='hadamard-size-sweep'?null:raw);renderCompilationPanel($('compilation-details'),raw.kind==='hadamard-size-sweep'?null:raw);
 }catch(e){if(importEpoch===viewScope.current)$('status').textContent=`Trace rejected: ${e.message}`;}
 finally{if(importEpoch===viewScope.current)$('trace').value='';}
};
$('campaign').onclick=()=>{viewScope.next();imported=false;revision='';refresh();};
imported=true;setInterval(refresh,2000);

function validateQueryControls(report=false){
 const id=$('evolve-workload').value,input=id.startsWith('css-')?$('css-radius'):racePresets[id]?$('evolve-target'):null;
 let message='';
 if(input){
  const value=input.valueAsNumber,min=Number(input.min),max=Number(input.max);
  if(!Number.isInteger(value)||value<min||value>max)message=input.id==='css-radius'?`Search radius must be a whole number from ${min} to ${max}.`:`Target jobs must be a whole number from ${min} to ${max} for this workload.`;
  input.setCustomValidity(message);
 }
 $('query-control-error').textContent=message;$('query-control-error').hidden=!message;
 if(message&&report){input.focus();input.reportValidity();}
 return !message;
}
const racePresets={'profiles-256-32':[256,24,true],'profiles-192-64':[192,8,true],'profiles-128-124':[128,6,true],'discovery-192':[192,160,true],'compute-144':[144,72,false],'compute-216':[216,108,false],'affinity-192':[192,160,true],'inference-288':[288,240,true]};
$('evolve-workload').onchange=()=>{viewScope.next();stopRace();setRunningControls(false);const previous=$('choice-race'),replacement=previous.cloneNode(false);previous.choiceDispose?.();previous.choiceResize?.disconnect();previous.choiceCancelPaint?.();previous.replaceWith(replacement);clearRunDetails();const id=$('evolve-workload').value,choice=id.startsWith('parameterization-')||id.startsWith('ceph-choices-')||id.startsWith('hadamard-')||id.startsWith('css-');$('evolve-target').parentElement.hidden=choice;$('target-hint').hidden=choice;$('css-radius-label').hidden=!id.startsWith('css-');$('css-direction-label').hidden=!id.startsWith('css-qdist-');
 if(id.startsWith('parameterization-')){$('start-evolve').textContent='Start discovery';racePanels.pending('Discover a checked signed-sharing representation from the original constraints.');}else if(id.startsWith('css-')){racePanels.pending('Find the minimum logical-error support and discover source symmetries. Click Start race.');}else if(id.startsWith('hadamard-')){racePanels.pending('Construct and verify a full Hadamard matrix. Click Start race.');}else if(choice){racePanels.pending('Find the cheapest valid repair support. Both arms search the same helper choices; checked cost bounds are applied as discovery produces them. Click Start race.');}
 else{racePanels.pending('Choose the target, then Start race.');const [n,target]=racePresets[id];$('evolve-target').max=n;$('evolve-target').value=target;$('target-hint').textContent=`Minimum jobs each capacity configuration must schedule. The selected workload contains ${n} jobs.`;}
 validateQueryControls();
};
$('start-evolve').onclick=async()=>{
 if(controller||!validateQueryControls(true))return;
 const raceEpoch=viewScope.next();
 const acceptResult=result=>viewScope.publish(raceEpoch,()=>{lastComparison=result;});
 const priorKnowledge=pendingKnowledge,compiled=pendingCompiled;pendingKnowledge=null;pendingCompiled=false;
 if(!priorKnowledge)capacityHistory=[];currentCapacityKind=compiled?'compiled':priorKnowledge?'learned':'evolved';
 const runController=new AbortController();controller=runController;const signal=runController.signal;
 const raceRoot=$('choice-race'),id=$('evolve-workload').value,direction=$('css-direction').value,radius=Number($('css-radius').value),target=Number($('evolve-target').value);
 const loadModule=path=>abortable(import(path),signal),loadJson=async path=>{const response=await fetch(path,{signal});if(!response.ok)throw Error(`Unable to load ${path}`);return response.json();};
 imported=true;lastComparison=null;window.evolveComparison.trace=null;lastPaint=0;selectedEvidence=null;
 $('proof-certificates').hidden=true;$('compilation-details').hidden=true;$('warm-evolve').hidden=true;$('compiled-evolve').hidden=true;setRunningControls(true);$('save-evolve').hidden=true;
 try{
  if(id.startsWith('css-qdist-')){const catalog=await loadJson('/ergodis/published-benchmarks.json'),benchmark=catalog.benchmarks.find(b=>b.id===id),{showCssRace}=await loadModule('./css-view.mjs');const {directSumSources}=await loadModule('./css-discovery.mjs'),input=direction==='both'?directSumSources(benchmark.inputs.map(i=>i.model)):benchmark.inputs[Number(direction)].model;const benchmarkContext={...benchmark,inputs:benchmark.inputs.map(({model,...rest})=>rest),selected_direction:direction==='both'?'both Pauli directions (direct sum of Hx/Gz and Hz/Gx)':benchmark.inputs[Number(direction)].direction,license:catalog.license,license_text:catalog.license_text,notice_text:catalog.notice_text,notice_url:catalog.notice_url,license_url:catalog.license_url};acceptResult(await showCssRace(raceRoot,input,{radius,priorKnowledge,signal,benchmark:benchmarkContext}));return;}
  if(id.startsWith('css-toric-')){const {toricSource}=await loadModule('./css-discovery.mjs'),{showCssRace}=await loadModule('./css-view.mjs');const size=Number(id.split('-')[2]);acceptResult(await showCssRace(raceRoot,toricSource(size),{radius:radius,priorKnowledge,signal}));return;}
  if(id.startsWith('parameterization-')){raceRoot.choiceDispose?.();const {showParameterization}=await loadModule('./parameterization-view.mjs');acceptResult(await showParameterization(raceRoot,{signal,kind:id.slice('parameterization-'.length)}));return;}
  if(id==='hadamard-sweep'){const {showHadamardSweep}=await loadModule('./hadamard-sweep.mjs');acceptResult(await showHadamardSweep(raceRoot,{signal}));return;}
  if(id.startsWith('hadamard-')){const {showHadamardRace}=await loadModule('./hadamard-view.mjs');acceptResult(await showHadamardRace(raceRoot,Number(id.split('-')[1])/4,{signal,priorKnowledge}));return;}
  if(id.startsWith('ceph-choices-')){const workload=(await loadJson('/ergodis/workloads.json')).find(w=>w.id===id);acceptResult(await runRepairChoiceRace(raceRoot,workload,{signal,priorKnowledge}));return;}
  const structural=racePresets[id][2];
  const model=(await loadJson('/ergodis/workloads.json')).find(w=>w.id===id).input;
  if(!Number.isInteger(target)||target<0||target>model.families.length)throw Error('Target must be a whole number within the pending job count');
  const paintProgress=scheduleChartPaint(draw=>{if(raceEpoch===viewScope.current)draw();});
  signal.addEventListener('abort',paintProgress.cancel,{once:true});
  const finishedComparison=await runReductionComparison(model,{target,steps:structural||model.families.length>=216?25:17,structural,priorKnowledge,compiled,signal,onPreparation:message=>{if(raceEpoch!==viewScope.current)return;$('status').textContent=message;racePanels.pending(message);},onProgress:({trace,baseline,phase,evidence})=>{
   if(raceEpoch!==viewScope.current)return;
   lastComparison={...trace,baseline,evidence};window.evolveComparison.trace=lastComparison;
   paintProgress(()=>{if(!controller)return;renderTrace(lastComparison);$('context').textContent=priorKnowledge?'RUNNING · Learned rules · discovery off':'RUNNING · Evolve + checked reductions';$('status').textContent=trace.scope;});
  }});
  if(raceEpoch!==viewScope.current)return;
  acceptResult(finishedComparison);
  capacityHistory=[...capacityHistory.filter(h=>h.kind!==currentCapacityKind),{raw:finishedComparison,kind:currentCapacityKind}];
  const completedComparison=lastComparison;paintProgress.flush(()=>{
  renderTrace(completedComparison);$('context').textContent=completedComparison.warm_start?'COMPLETED · Learned rules · discovery off':'COMPLETED · Evolve + checked reductions';$('status').textContent=`${completedComparison.candidate_count} reduction proposals checked. Retained rules removed ${completedComparison.evidence.filter(e=>e.origin==='retained').reduce((n,e)=>n+e.excluded_indices.length,0)} configurations. Seed rules removed ${completedComparison.evidence.filter(e=>e.origin==='seed').reduce((n,e)=>n+e.excluded_indices.length,0)} configurations; Evolve removed ${completedComparison.evidence.filter(e=>e.origin==='evolved').reduce((n,e)=>n+e.excluded_indices.length,0)} more. All remaining answers agree with the full-grid control.`;
  });
 }catch(e){if(raceEpoch!==viewScope.current)return;if(lastComparison&&lastComparison.kind!=='repair-helper-race')renderTrace(lastComparison);$('context').textContent=e.name==='AbortError'?'STOPPED · partial comparison':'Comparison failed';$('status').textContent=e.message;racePanels.pending(e.name==='AbortError'?'Stopped':`Comparison failed: ${e.message}`);}
 finally{if(controller!==runController)return;if(raceEpoch!==viewScope.current)lastComparison=null;controller=null;setRunningControls(false);$('save-evolve').hidden=!lastComparison||lastComparison.kind==='parameterization-discovery';window.evolveComparison.trace=lastComparison;renderCertificatePanel($('proof-certificates'),['hadamard-size-sweep','parameterization-discovery'].includes(lastComparison?.kind)?null:lastComparison);renderCompilationPanel($('compilation-details'),['hadamard-size-sweep','parameterization-discovery'].includes(lastComparison?.kind)?null:lastComparison);$('warm-evolve').hidden=!(lastComparison?.complete&&lastComparison.live_evidence?.length||['css-distance-race','hadamard-race'].includes(lastComparison?.kind)&&(lastComparison.results.some(r=>r.events.length)||lastComparison.late_knowledge?.length)||lastComparison?.kind==='repair-helper-race'&&lastComparison.results[1].discoveries.length);$('compiled-evolve').hidden=!(lastComparison?.complete&&lastComparison.live_evidence?.length&&racePresets[$('evolve-workload').value]);}
};
$('warm-evolve').onclick=()=>{if(!validateQueryControls(true)||!lastComparison||controller||(!lastComparison.complete&&!['css-distance-race','hadamard-race','repair-helper-race'].includes(lastComparison.kind)))return;pendingKnowledge=lastComparison;$('start-evolve').click();};
$('compiled-evolve').onclick=()=>{
 if(controller||!lastComparison?.complete||!validateQueryControls(true)||!racePresets[$('evolve-workload').value])return;
 pendingKnowledge=lastComparison;pendingCompiled=true;$('start-evolve').click();
};
$('css-direction').addEventListener('change',()=>{$('warm-evolve').hidden=true;$('compiled-evolve').hidden=true;});
// Coordinate symmetries are source-bound and remain valid at a new radius.
$('css-radius').addEventListener('input',()=>{validateQueryControls();});
$('evolve-target').addEventListener('input',()=>{$('warm-evolve').hidden=true;$('compiled-evolve').hidden=true;validateQueryControls();});
function stopRace(){
 const stopped=controller;if(!stopped)return;
 // Retire this generation before abort callbacks can settle. Cleanup must not
 // hold the controls or let an old continuation paint over the next race.
 controller=null;viewScope.next();
 $('choice-race').choiceCancelPaint?.();
 $('context').textContent='STOPPED · partial comparison';$('status').textContent='Stopped';racePanels.pending('Stopped');
 setRunningControls(false);
 $('save-evolve').hidden=!lastComparison||lastComparison.kind==='parameterization-discovery';window.evolveComparison.trace=lastComparison;
 stopped.abort();
}
$('stop-evolve').style.touchAction='manipulation';
$('stop-evolve').onpointerdown=event=>{if(event.button===0&&event.isPrimary!==false){event.preventDefault();stopRace();}};
$('stop-evolve').onclick=stopRace;
$('save-evolve').onclick=()=>{if(!lastComparison)return;const url=URL.createObjectURL(new Blob([JSON.stringify(lastComparison,null,2)],{type:'application/json'}));const a=document.createElement('a');a.href=url;a.download=`ergodis-${({'hadamard-race':'hadamard','repair-helper-race':'repair','css-distance-race':'css-distance'})[lastComparison.kind]||'capacity'}-trace.json`;a.click();setTimeout(()=>URL.revokeObjectURL(url),1000);};
window.evolveComparison={get busy(){return Boolean(controller)},trace:null};


$('evolve-workload').onchange();

let resizeFrame;window.addEventListener('resize',()=>{cancelAnimationFrame(resizeFrame);resizeFrame=requestAnimationFrame(()=>{if(!$('choice-race').hidden)return;if(imported&&activeTrace){const context=$('context').textContent,status=$('status').textContent;renderTrace(activeTrace);$('context').textContent=context;$('status').textContent=status;}else{revision='';refresh();}});});

// Begin in the selected workload, never an unrelated saved comparison.
$('evolve-workload').dispatchEvent(new Event('change'));
