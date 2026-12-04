import {CampaignSessionClient} from '/ergodis/core/session-client.js';
import {BundleClient} from '/ergodis/core/bundle-client.js';
import {applicationFor,qecInput} from '/ergodis/application-client.js';
import {applicationRecordChoices,captureApplicationRun,inspectApplicationRun} from '/ergodis/application-record.mjs';
const $=id=>document.getElementById(id), lab=window.inputQueryLab;
$('workload-cards').after($('lab-controls'));
$('workflow').after(document.querySelector('.query'));
let client, campaignId, busy=false, sourceRevision=0, queryRevision=0, result, checkpoint;
let application,recordedApplication,snapshotRequested=false,pendingParent=null,inspectionBundle=null;
let signature='', bundle=false, portableSpec=null, pendingCheckpoint=null, events=[];
const text=(id,value)=>{const node=$(id);node.textContent=value;if(id==='execution-result'){node.className='';node.removeAttribute('role');node.removeAttribute('tabindex');node.removeAttribute('aria-label');}};
function makeSpec(){if(!portableSpec)throw Error('No portable CampaignSpec');return structuredClone(portableSpec);}
function invalidate(reason){
 recordedApplication=null;snapshotRequested=false;pendingParent=null;inspectionBundle=null;
 $('bundle-record-picker').hidden=true;$('bundle-record-choice').replaceChildren();
 application?.close();application=undefined;
 client?.close();client=undefined;campaignId=undefined;result=undefined;checkpoint=undefined;
 queryRevision++;lab.setWitness(null);text('execution-result',reason);text('execution-contract','');$('execution-details').hidden=true;events=[];renderEvents();
}
function renderEvents(){
 $('execution-events').replaceChildren(...events.map(e=>{const li=document.createElement('li');li.textContent=e;return li}));
}
const resourceNames=['Data 0','Data 1','Data 2','Data 3','Data 4','Data 5','Local parity','Global parity 0','Global parity 1'];
function capacityMapPlot(map,target,demand){
 const tick=n=>n>9999?n.toExponential(1):n;
 const width=540/map.floors.length,height=220/map.totals.length;
 let svg='<svg viewBox="0 0 680 360" aria-label="Capacity map: data capacity floor versus total global parity, colored by achievable repairs">';
 svg+='<g transform="translate(20 155) rotate(-90)"><text class="axis-title" text-anchor="middle">Global-parity capacity<tspan x="0" dy="17">G0 + G1, capacity units</tspan></text></g>';
 for(const [index,cell] of map.cells.entries()){
  const ix=map.floors.indexOf(cell.floor),iy=map.totals.indexOf(cell.total);
  const x=85+ix*width,y=45+(map.totals.length-1-iy)*height;
  const caption=`Data floor ${cell.floor}, total global parity ${cell.total}: ${cell.repaired} repairs`;
  svg+=`<g data-capacity-cell="${index}" role="button" tabindex="0" aria-label="${caption}"><title>${caption}</title><rect x="${x}" y="${y}" width="${width}" height="${height}" fill="color-mix(in srgb,var(--eg-d1) ${Math.round(8+cell.repaired/Math.max(1,demand)*92)}%,var(--eg-surface))" stroke="${cell.repaired>=target?'var(--eg-d1)':'var(--eg-surface-2)'}" stroke-width="${cell.repaired>=target?1.5:.5}"/>${map.floors.length<=7&&map.totals.length<=10?`<text x="${x+width/2}" y="${y+height/2+4}" text-anchor="middle" style="fill:${cell.repaired>demand/2?'var(--eg-surface)':'var(--eg-text-2)'}">${cell.repaired}</text>`:''}</g>`;
 }
 for(const index of (map.floors.at(-1)<=12?map.floors.map((_,i)=>i):[...new Set([0,Math.floor((map.floors.length-1)/2),map.floors.length-1])]))svg+=`<text x="${85+(index+.5)*width}" y="290" text-anchor="middle">${tick(map.floors[index])}</text>`;
 for(const index of (map.totals.at(-1)<=12?map.totals.map((_,i)=>i):[...new Set([0,Math.floor((map.totals.length-1)/2),map.totals.length-1])]))svg+=`<text x="75" y="${49+(map.totals.length-index-.5)*height}" text-anchor="end">${tick(map.totals[index])}</text>`;
 svg+='<text class="axis-title" x="355" y="325" text-anchor="middle">Minimum capacity per data domain<tspan x="355" dy="19">Capacity units</tspan></text></svg>';
 return `<div class="parity-chart capacity-map"><h3>Explore data and parity together</h3>${svg}<div class="map-key"><span>0 repairs</span><i></i><span>${demand} repairs</span></div><p class="result-note">Outlined cells meet target ${target}. Select a cell to inspect its configuration.${map.sampled?' Axes are sampled; each cell is an exact WASM result.':''}</p><div class="map-selection" aria-live="polite"></div><p class="result-note" title="Each data domain keeps its input capacity or rises to the selected floor. Local parity is fixed. Total global parity is redistributed evenly between the two global domains, replacing their input capacities.">X: raise smaller data capacities to this minimum. Y: combined global parity, split evenly. Local parity stays fixed. ⓘ</p></div>`;
}
function applyConfiguration(capacities){
 application.pendingCapacities=[...capacities];if(application.family==='lrc')application.query.extra=0;application.query.mode='evaluate';queryChanged();$('run-query').click();
}
function bindCapacityMap(output,result){
 const map=result.answer.capacity_map;
 for(const node of output.querySelectorAll('[data-capacity-cell]')){
  const select=()=>{
   output.querySelectorAll('[data-capacity-cell]').forEach(n=>n.classList.toggle('selected',n===node));
   const cell=map.cells[Number(node.dataset.capacityCell)],selection=output.querySelector('.map-selection');
   const capacities=application.input.capacities.map((c,i)=>i<6?Math.max(c,cell.floor):i===6?c:i===7?Math.ceil(cell.total/2):Math.floor(cell.total/2));
   selection.replaceChildren();const text=document.createElement('p');text.textContent=`${cell.repaired} repairs · data floor ${cell.floor} · global parity ${cell.total}`;selection.append(text);
   const button=document.createElement('button');button.className='apply-configuration';button.textContent='Apply and run';button.hidden=lab.mode!=='live';button.onclick=()=>applyConfiguration(capacities);selection.append(button);
  };
  node.onclick=select;node.onkeydown=event=>{if(event.key==='Enter'||event.key===' '){event.preventDefault();select();}};
 }
}
function parityPlot(frontier,query,demand){
 const points=frontier.points,finite=points.filter(p=>p.extra!==null);
 const xmax=Math.max(1,demand,query.target),ymax=Math.max(1,...finite.map(p=>p.extra));
 const x=n=>64+n/xmax*666,y=n=>242-n/ymax*140;
 const impossible=points.some(p=>p.extra===null);
 let svg=`<svg viewBox="0 ${impossible?0:45} 760 ${impossible?305:260}" role="img" aria-labelledby="parity-plot-title parity-plot-desc"><title id="parity-plot-title">Required parity versus desired repairs</title><desc id="parity-plot-desc">Minimum extra global-parity capacity for each plotted repair target. Crosses indicate unattainable targets. Hover or focus a point for exact values.</desc>`;
 svg+='<text x="64" y="85">Extra global-parity capacity</text>';
 for(const value of [...new Set([0,Math.ceil(ymax/2),ymax])])svg+=`<path d="M64 ${y(value)} H730" stroke="var(--eg-border)"/><text x="52" y="${y(value)+4}" text-anchor="end">${value}</text>`;
 for(const value of [...new Set([0,Math.ceil(xmax/2),xmax])])svg+=`<text x="${x(value)}" y="267" text-anchor="middle">${value}</text>`;
 svg+='<text x="397" y="294" text-anchor="middle">Desired repairs</text>';
 if(query.extra<=ymax)svg+=`<path d="M64 ${y(query.extra)} H730" stroke="var(--eg-accent)" stroke-dasharray="5 5"><title>Current extra capacity: ${query.extra}</title></path>`;
 if(!frontier.sampled&&finite.length>1)svg+=`<path d="${finite.map((p,i)=>`${i?'H'+x(p.repairs)+' V':'M'+x(p.repairs)+' '}${y(p.extra)}`).join(' ')}" fill="none" stroke="var(--eg-d1)" stroke-width="2"/>`;
 if(points.some(p=>p.extra===null))svg+='<path d="M64 44 H730" stroke="color-mix(in srgb,var(--eg-d2) 45%,var(--eg-surface))" stroke-dasharray="3 6"/><text x="64" y="32" style="fill:var(--eg-d2)">× Unattainable</text>';
 for(const p of points){const px=x(p.repairs),py=p.extra===null?44:y(p.extra),caption=`${p.repairs} desired repairs: ${p.extra===null?'unattainable with this parity split':p.extra+' extra capacity required'}`;
 svg+=`<g tabindex="0" aria-label="${caption}"><title>${caption}</title>${p.extra===null?`<path d="M${px-4} ${py-4} l8 8 m-8 0 l8 -8" stroke="var(--eg-d2)" stroke-width="2"/>`:`<circle cx="${px}" cy="${py}" r="4" fill="var(--eg-d1)"/>`}${p.repairs===query.target?`<circle cx="${px}" cy="${py}" r="9" fill="none" stroke="var(--eg-accent)" stroke-width="2"/>`:''}</g>`;
 }
 return `<div class="parity-chart"><h3>Required parity vs desired repairs</h3>${svg}</svg><div class="result-legend"><span>○ Selected target</span><span title="Extra capacity in the current query">${query.extra<=ymax?'Dashed blue: current budget '+query.extra:'Current budget '+query.extra+' (above plot)'}</span></div><p class="result-note">${frontier.sampled?'Sampled targets; each point is exact. ':''}${frontier.ceiling<demand?(frontier.parity_saturated?`At most ${frontier.ceiling} ${frontier.ceiling===1?'repair':'repairs'}: data/local resources limit further repairs, even with sufficient global parity.`:`At most ${frontier.ceiling} repairs within the admitted capacity range for this split.`):'Each point is the smallest extra budget that meets that target.'}</p><p class="result-note" title="All other capacities and the loaded demand are held fixed. Extra capacity is split evenly; an odd unit goes to global parity 0. This is not optimization over arbitrary parity allocations.">Fixed input capacities · balanced global-parity top-up <span aria-hidden="true">ⓘ</span></p></div>`;
}
function showSweep(answer){
 const output=$('execution-result');output.className='answer-card';output.setAttribute('role','region');output.setAttribute('aria-label','Capacity surface');
 const n=answer.cells.length,best=n?Math.max(...answer.cells.map(c=>c.scheduled)):0;
 const weights=answer.weights||[1,1],eligible=answer.cells.filter(c=>c.scheduled>=answer.target),cost=c=>weights[0]*answer.x[c.x]+weights[1]*answer.y[c.y];
 const winner=eligible.reduce((best,c)=>!best||cost(c)<cost(best)?c:best,null);
 const heading=document.createElement('h2');heading.textContent='Capacity surface';
 const status=document.createElement('p');status.setAttribute('role','status');status.textContent=`${n} / ${answer.total} configurations solved · best observed ${best} / ${application.demands} jobs${answer.complete?' · sweep complete':busy?'':' · stopped; partial surface'}`;
 const objective=document.createElement('p');objective.className='answer-insight';objective.textContent=winner?`Lowest observed weighted capacity meeting target ${answer.target}: ${cost(winner)} · ${answer.labels[0]} ${answer.x[winner.x]}, ${answer.labels[1]} ${answer.y[winner.y]}`:`No computed configuration meets target ${answer.target} yet.`;
 const progress=document.createElement('progress');progress.max=answer.total;progress.value=n;progress.setAttribute('aria-label','Configurations solved');progress.style.width='100%';
 const stop=document.createElement('button');stop.id='stop-sweep';stop.textContent='Stop sweep';stop.hidden=!busy||answer.complete;const stopping=()=>{stop.disabled=true;stop.textContent='Stopping after current solve…';};stop.onclick=()=>{application.stopRequested=true;stopping();};if(application.stopRequested&&busy)stopping();
 const chart=document.createElement('div');chart.className='parity-chart';
 const width=640,height=300,left=65,top=35,cw=width/answer.x.length,ch=height/answer.y.length;
 let svg=`<svg viewBox="0 0 770 430" role="img" aria-label="Computed scheduling capacity surface"><rect x="${left}" y="${top}" width="${width}" height="${height}" fill="var(--eg-bg)" stroke="var(--eg-border-2)"/>`;
 for(const c of answer.cells){const opacity=.15+.85*c.scheduled/Math.max(1,application.demands);svg+=`<g><rect x="${left+c.x*cw}" y="${top+(answer.y.length-1-c.y)*ch}" width="${cw-1}" height="${ch-1}" fill="var(--eg-d1)" fill-opacity="${opacity}" stroke="${winner===c?'var(--eg-accent)':'none'}" stroke-width="3"/><text x="${left+(c.x+.5)*cw}" y="${top+(answer.y.length-c.y-.5)*ch+4}" text-anchor="middle" fill="var(--eg-text)" font-size="12">${c.scheduled}</text><title>${answer.x[c.x]} × ${answer.y[c.y]} capacity: ${c.scheduled} jobs</title></g>`;}
 answer.x.forEach((v,i)=>svg+=`<text x="${left+(i+.5)*cw}" y="360" text-anchor="middle" fill="var(--eg-text-2)" font-size="12">${v}</text>`);
 answer.y.forEach((v,i)=>svg+=`<text x="52" y="${top+(answer.y.length-i-.5)*ch+4}" text-anchor="end" fill="var(--eg-text-2)" font-size="12">${v}</text>`);
 svg+='</svg>';chart.innerHTML=svg;
 const svgRoot=chart.querySelector('svg');
 for(const [label,x,y,rotation] of [[answer.labels[0],385,399,null],[answer.labels[1],14,185,'rotate(-90 14 185)']]){const node=document.createElementNS('http://www.w3.org/2000/svg','text');node.textContent=label;node.setAttribute('x',x);node.setAttribute('y',y);node.setAttribute('text-anchor','middle');node.setAttribute('fill','var(--eg-text-2)');node.setAttribute('font-size','14');if(rotation)node.setAttribute('transform',rotation);svgRoot.append(node);}

 const labels=document.createElement('p');labels.textContent=`X: ${answer.labels[0]} · Y: ${answer.labels[1]} · cell value: jobs scheduled`;
 const note=document.createElement('p');note.className='note';note.textContent=`Blank cells are unsolved. Other resource capacities stay fixed (${answer.fixed_capacities.join(', ')}). Best observed applies only to computed grid points.`;
 const parts=[heading,status,progress,stop,objective,labels,chart,note],kept=$('stop-sweep');
 // Progress replaces the parts around Stop sweep but keeps the button itself, so a press
 // that spans an update still ends in a click on the same element.
 if(kept?.parentElement===output&&output.children.length===parts.length&&!stop.hidden){
  kept.hidden=false;kept.disabled=stop.disabled;kept.textContent=stop.textContent;
  [...output.children].forEach((node,i)=>{if(node!==kept)node.replaceWith(parts[i]);});
 }else output.replaceChildren(...parts);
}
function showRecordedResult(recorded){
 const output=$('execution-result');output.replaceChildren();output.className='answer-panel';
 const title=document.createElement('h2');title.textContent='Recorded result';output.append(title);
 const note=document.createElement('p');note.textContent='Saved output · not independently verified';output.append(note);
 const details=document.createElement('details'),summary=document.createElement('summary'),data=document.createElement('pre');
 summary.textContent='Inspect recorded answer';data.textContent=JSON.stringify(recorded.answer,null,2);details.append(summary,data);output.append(details);
}
function showApplicationResult(result){
 if(result.answer.kind==='sweep'){showSweep(result.answer);return;}
 // An applied configuration reports the search result; the evaluation of it verifies the claim.
 const output=$('execution-result'),a=result.applied??result.answer,checked=result.applied?result.answer:null;
 output.className='answer-panel';
 output.setAttribute('role','region');output.setAttribute('aria-label','Result');output.tabIndex=-1;
 const scheduling=result.family==='scheduling',recovery=result.family==='lrc',design=a.kind==='design',warning=design?(!a.feasible||a.optimal===false):(recovery||scheduling)?!a.target_met:a.overflow;
 const label=design?(checked?'Configuration applied':a.optimal===false?'Search budget reached':a.feasible?'Configuration found':'No feasible configuration'):(recovery||scheduling)?(a.target_met?'Target met':'Target not met'):(a.overflow?'Capacity exceeded':'Decoded');
 output.dataset.outcome=warning?'limited':'complete';
 output.innerHTML=`<div class="answer-heading"><h2>Result</h2><span class="answer-status">${label}</span></div>`;
 const metric=document.createElement('div');metric.className='answer-metric';
 if(design){
  metric.innerHTML=a.feasible?(a.objective==='minimum-total-capacity'?`<strong>${a.total_capacity}</strong><span>${a.optimal===false?'proposed':'minimum'} total capacity</span>`:`<strong>+${a.added}</strong><span>${a.optimal===false?'proposed':'minimum'} added capacity</span>`):a.optimal===false?'<strong>No configuration yet</strong>':'<strong>No configuration</strong>';
 }else if(scheduling){
  metric.innerHTML=`<strong>${a.scheduled}<small> / ${application.demands}</small></strong><span>demands scheduled</span>`;
 }else if(recovery){
  metric.innerHTML=`<strong>${a.repaired}<small> / ${application.input.demand}</small></strong><span>repairs possible</span>`;
 }else{
  metric.innerHTML=a.overflow?'<strong>No exact result</strong>':`<strong>${a.weight}</strong><span>minimum matching weight</span>`;
  metric.title='Integer matching edge weights use log odds scaled by 32; this is not a probability.';
 }
 output.append(metric);
 const detail=document.createElement('p');detail.className='answer-detail';
 detail.textContent=design?`Target ${result.query.target} · ${a.objective==='minimum-total-capacity'?'increases and reductions allowed':'existing capacity retained'} · equal cost per unit${a.feasible?' · +'+a.added+' added / −'+(a.removed||'0')+' removed':''}${a.optimal===false?' · optimality not established':''}`:recovery?`Requested ${result.query.target} · extra parity capacity ${result.query.extra}`:
  scheduling?`Target ${result.query.target} · simultaneous batch · ${a.unmatched_demands.length} deferred`:a.overflow?'The decoder exceeded its workspace capacity.':`Logical parity ${a.observable} · ${a.defects} detector events`;
 output.append(detail);
 if(design){
  if(a.feasible){
   const changes=document.createElement('div');changes.className='capacity-changes';
   const insight=document.createElement('p');insight.className='answer-insight';
   if(checked)insight.textContent=`Applied to the capacities below. Evaluated: ${scheduling?checked.scheduled+' / '+application.demands+' demands scheduled':checked.repaired+' / '+application.input.demand+' repairs'}${checked.target_met?' · target met':' · target not met'}.`;
   else{insight.textContent=`Supports ${scheduling?a.scheduled:a.repaired} ${scheduling?'scheduled demands':'repairs'}. Proposed changes are marked on the resource bars below.`;
    const apply=document.createElement('button');apply.id='apply-design';apply.className='apply-configuration';apply.textContent='Apply configuration and run';apply.onclick=()=>applyConfiguration(a.capacities);changes.append(apply);}
   changes.prepend(insight);output.append(changes);
  }
 }else if(recovery){
  const frontier=a.parity_frontier,required=frontier.points.find(p=>p.repairs===result.query.target).extra;
  const insight=document.createElement('p');insight.className='answer-insight';
  insight.textContent=required===null?`Target ${result.query.target} cannot be met ${frontier.parity_saturated?'by adding global parity alone':'within the admitted top-up range'}.`:
   `Target ${result.query.target} needs ${required} extra parity capacity${required>result.query.extra?' · '+(required-result.query.extra)+' more than the current budget':''}.`;
  output.append(insight);
 }

 else if(!scheduling){const costs=document.createElement('p');costs.className='result-note';costs.textContent=a.classes_available?`Logical-class costs: ${a.class_weights.join(' / ')}`:'Logical-class costs unavailable';output.append(costs);}
 if(recovery&&(checked??a).capacity_map){output.insertAdjacentHTML('beforeend',capacityMapPlot((checked??a).capacity_map,result.query.target,application.input.demand));bindCapacityMap(output,result);}
}
function toggleDetector(id){
 if(busy||lab.mode!=='live'||application?.family!=='qec'||!application.input.detectors.some(d=>d.id===id))return;
 const fired=new Set(application.query.syndrome);fired.has(id)?fired.delete(id):fired.add(id);application.query.syndrome=[...fired].sort((a,b)=>a-b);syncQuery();queryChanged();
}
addEventListener('detector-toggle',event=>toggleDetector(event.detail.id));
addEventListener('capacity-change',event=>{
 if(busy||lab.mode!=='live'||!application?.input.capacities)return;
 const {index,value}=event.detail;if(!Number.isInteger(index)||index<0||index>=application.input.capacities.length||!Number.isInteger(value)||value<0||value>0xffffffff)return;
 application.pendingCapacities=[...(application.pendingCapacities||application.input.capacities)];application.pendingCapacities[index]=value;queryChanged();
});
function queryChanged(){
 lab.setCapacityDraft(application?.pendingCapacities??null);
 result=undefined;checkpoint=undefined;queryRevision++;
 text('execution-result','');text('execution-contract','');$('execution-details').hidden=true;
 lab.setApplicationResult(null);text('lab-status','');update();
}
function renderBits(){
 const root=$('query-bits');root.replaceChildren();
 if(bundle)return;
 if(portableSpec){const p=document.createElement('p');p.className='note';p.textContent=`Loaded CampaignSpec · ${portableSpec.problem.blocks?.length ?? '?'} blocks`;root.append(p);return;}
 if(!application||lab.mode!=='live')return;
 const label=document.createElement('p');label.className='query-label';root.append(label);
 if(application.family==='qec'){
  label.id='detector-parities-label';label.textContent='Detector parities';
  const controls=document.createElement('div');controls.setAttribute('role','group');controls.setAttribute('aria-labelledby',label.id);root.append(controls);
  const fired=new Set(application.query.syndrome), round=lab.domains.qec.detectors[lab.selected].coords[2];
  for(const d of lab.domains.qec.detectors.filter(d=>d.coords[2]===round)){
   const button=document.createElement('button');button.className='parity-toggle';button.dataset.detector=d.id;
   button.innerHTML=`<span class=detector-id>D${d.id}</span><strong>${Number(fired.has(d.id))}</strong>`;
   button.setAttribute('aria-label',`Detector D${d.id} parity ${Number(fired.has(d.id))}`);button.setAttribute('aria-pressed',String(fired.has(d.id)));button.disabled=busy;
   button.title='Toggle this detector event. The query still includes every round.';
   button.onclick=()=>toggleDetector(d.id);controls.append(button);
  }
  const hint=document.createElement('p');hint.className='projection-summary';hint.textContent=`Round ${round} shown · ${application.query.syndrome.length} events across all ${lab.domains.qec.detectors.length} detectors`;root.append(hint);
 }else{
  label.remove();
  const controls=document.createElement('div');controls.className='repair-query';root.append(controls);
  {
  const modeField=document.createElement('label');modeField.textContent='Query';const mode=document.createElement('select');mode.id='repair-mode';mode.innerHTML='<option value="evaluate">Evaluate capacities</option><option value="design">Fit target</option><option value="optimize">Optimize capacity</option>';if(application.family==='scheduling'&&application.input.kind==='gpu-checkpoint'){const option=document.createElement('option');option.value='helpers';option.textContent='Choose original helper shards';mode.append(option);}if(application.family==='scheduling'&&application.input.kind==='resource-allocation'){const option=document.createElement('option');option.value='explore';option.textContent='Explore capacity surface';mode.append(option);}mode.value=application.query.mode;mode.title='Fit target keeps existing capacity and minimizes additions. Optimize capacity allows reductions and minimizes total capacity. Each capacity unit has equal cost. Helper mode returns original shard IDs for GPU checkpoint sources.';mode.disabled=busy;mode.onchange=()=>{application.query.mode=mode.value;queryChanged();};modeField.className='visually-hidden';modeField.append(mode);controls.append(modeField);
  }
  for(const [key,title] of (application.family==='scheduling'?[['target',application.input.kind==='gpu-checkpoint'?'Target rebuilds':'Target jobs'],...(application.query.mode==='explore'?[['weight_x','CPU capacity weight'],['weight_y','GPU capacity weight']]:[])]:[['extra','Extra global-parity capacity'],['target','Target repairs']])){
   if(key==='extra'&&application.query.mode!=='evaluate')continue;
   const field=document.createElement('label');field.textContent=title;const input=document.createElement('input');input.id='repair-'+key;input.type='number';input.min='0';input.max='4294967295';input.step='1';input.value=application.query[key]??1;input.disabled=busy;
   input.onchange=()=>{const value=Number(input.value);if(!Number.isInteger(value)||value<0||value>0xffffffff){input.value=application.query[key];text('lab-status','Enter a whole number from 0 to 4294967295.');return;}application.query[key]=value;queryChanged();};if(key==='target'){
    const group=document.createElement('span');group.className='target-control';const slider=document.createElement('input');slider.type='range';slider.id='repair-target-slider';slider.min='0';slider.max=String(Math.max(1,application.family==='lrc'?application.input.demand:application.demands,application.query.target));slider.step='1';slider.value=application.query.target;slider.disabled=busy;slider.setAttribute('aria-label',title);slider.title='Drag to set the desired count; arrow keys change one.';
    slider.oninput=()=>{input.value=slider.value;};slider.onchange=()=>{application.query.target=Number(slider.value);queryChanged();};group.append(slider,input);field.append(group);
   }else field.append(input);controls.append(field);
  }
 }
}
const MODE_LABELS={optimize:'Optimize capacity',design:'Fit target',evaluate:'Evaluate capacities',helpers:'Find helper shards',explore:'Explore capacity surface'};
const MODE_ORDER=['optimize','design','evaluate','helpers','explore'];
// The workload last loaded in each domain; the built-in inputs start loaded.
const loadedWorkload={qec:'original-qec',scheduling:'original-scheduling',recovery:'original-recovery'};
let workloadCatalog=[];
// Workloads that differ only in size form one family card with a chip per size.
function workloadFamily(workload){
 const profiles=workload.title.match(/^(\d+) inference jobs · (\d+) execution profiles per job$/);
 if(profiles)return {family:'Inference with execution profiles',size:`${profiles[1]} jobs × ${profiles[2]}`};
 const [family,...rest]=workload.title.split(' · ');
 const names={QEC:'Surface-code memory',Recovery:'Repair planning'};
 return {family:names[family]??family,size:rest.join(' · ')||family};
}
function renderWorkloads(){
 const grid=$('workload-grid');if(!grid)return;
 const domain=lab.active, list=workloadCatalog.filter(w=>w.domain===domain);
 $('workload-cards').toggleAttribute('data-empty',!list.length);
 const key=list.map(w=>w.id).join()+'|'+loadedWorkload[domain]+'|'+busy;
 if(grid.dataset.key===key)return;grid.dataset.key=key;
 const families=new Map();
 for(const workload of list){const {family,size}=workloadFamily(workload);if(!families.has(family))families.set(family,[]);families.get(family).push({workload,size});}
 const choose=workload=>{if(busy||loadedWorkload[domain]===workload.id)return;$('workload-select').value=workload.id;$('workload-select').dispatchEvent(new Event('change'));};
 grid.replaceChildren(...[...families].map(([family,members])=>{
  const current=members.find(m=>m.workload.id===loadedWorkload[domain]);
  const card=document.createElement('div');card.className='workload-card';card.dataset.family=family;card.setAttribute('aria-current',String(Boolean(current)));
  const name=document.createElement('strong');name.textContent=family;
  const about=document.createElement('span');about.className='workload-about';about.textContent=(current??members[0]).workload.description;
  const sizes=document.createElement('div');sizes.className='workload-sizes';sizes.setAttribute('role','group');sizes.setAttribute('aria-label',family+' sizes');
  // Words every size shares become one unit label after the chips.
  const words=members.map(m=>m.size.split(' '));let shared=0;
  if(members.length>1)while(shared<Math.min(...words.map(w=>w.length))-1&&words.every(w=>w.at(-1-shared)===words[0].at(-1-shared)))shared++;
  const unit=shared?words[0].slice(-shared).join(' '):'';
  for(const {workload,size} of members){
   const chip=document.createElement('button');chip.type='button';chip.dataset.workload=workload.id;chip.textContent=(shared?size.split(' ').slice(0,-shared).join(' '):size).replace(/^surface code /,'').replace(/^./,c=>c.toUpperCase());chip.title=`${workload.title}: ${workload.description}`;chip.setAttribute('aria-label',workload.title);
   chip.setAttribute('aria-pressed',String(workload.id===loadedWorkload[domain]));chip.disabled=busy;
   chip.onclick=()=>choose(workload);sizes.append(chip);
  }
  if(unit){const label=document.createElement('span');label.className='workload-unit';label.textContent=unit;sizes.append(label);}
  card.append(name,about,sizes);
  // A single-size family is chosen by clicking anywhere on its card.
  if(members.length===1&&!current){card.classList.add('single');card.onclick=event=>{if(event.target===card||!event.target.closest('button'))choose(members[0].workload);};}
  return card;
 }));
}
// The same queries the hidden #repair-mode select offers once a session is live.
function queryModes(){
 const kind=application.input.kind;
 return ['evaluate','design','optimize',...(application.family==='scheduling'&&kind==='gpu-checkpoint'?['helpers']:[]),...(application.family==='scheduling'&&kind==='resource-allocation'?['explore']:[])];
}
function renderAlternatives(){
 let box=$('query-alternatives');
 const modes=application&&['lrc','scheduling'].includes(application.family)&&!recordedApplication&&!snapshotRequested?queryModes():[];
 const others=MODE_ORDER.filter(m=>modes.includes(m)&&m!==application.query.mode);
 if(!others.length||$('run-query').hidden){box?.remove();return;}
 if(!box){box=document.createElement('span');box.id='query-alternatives';box.className='query-alternatives';$('run-query').after(box);}
 const key=others.join()+'|'+busy;if(box.dataset.key===key)return;box.dataset.key=key;
 box.replaceChildren(document.createTextNode('or'),...others.map(mode=>{
  const link=document.createElement('button');link.type='button';link.textContent=MODE_LABELS[mode].replace(/^./,c=>c.toLowerCase());link.disabled=busy;link.dataset.mode=mode;
  link.title=`Run ${MODE_LABELS[mode].toLowerCase()} instead.`;
  link.onclick=()=>{if(busy)return;application.query.mode=mode;queryChanged();$('run-query').click();};
  return link;
 }));
}
function syncQuery(){if(application?.family==='qec'){const fired=new Set(application.query.syndrome);lab.setProjection({detectors:application.input.detectors.map(d=>d.id),target:application.input.detectors.map(d=>Number(fired.has(d.id)))});}}
function update(){
 const runnable=!bundle&&Boolean(portableSpec||application), live=lab.mode==='live',directRun=runnable&&Boolean(application)&&!snapshotRequested;
 const snapshot=result?.response?.response.transition.snapshot, admitted=snapshot?.evidence==='Admitted', completed=Boolean(application?result?.answer:snapshot?.result);
 $('lab-controls').dataset.mode=lab.mode;$('workload-select').disabled=busy;renderWorkloads();
 const stage=completed?'result':live||directRun?'run':runnable?'prepare':'inspect';
 if(application?.query.mode==='explore'){text('query-title','Which CPU/GPU capacity balance meets the job target at lowest weighted capacity?');text('query-description','Live sampled surface · weighted CPU + GPU capacity · transfer capacity held fixed');}
 if(application&&['lrc','scheduling'].includes(application.family)&&['design','optimize'].includes(application.query.mode)){const noun=application.family==='lrc'?'repairs':application.input.kind==='gpu-checkpoint'?'rebuilds':'demands';text('query-title',application.query.mode==='design'?`What extra capacity is needed for ${application.query.target} ${noun}?`:`What is the minimum capacity for ${application.query.target} ${noun}?`);text('query-description',application.query.mode==='design'?'Existing capacity retained · equal cost per added unit':'Capacity may increase or decrease · equal cost per unit');}
 for(const item of $('workflow').children){item.hidden=directRun&&item.dataset.stage==='prepare';const steps=directRun?{inspect:'1 · Inspect input',run:'2 · Run query',result:'3 · Review result'}:{inspect:'1 · Inspect input',prepare:'2 · Create session',run:'3 · Run query',result:'4 · Review result'};if(steps[item.dataset.stage])item.textContent=steps[item.dataset.stage];if(item.dataset.stage===stage)item.setAttribute('aria-current','step');else item.removeAttribute('aria-current');}
 text('next-action',busy?'Working in browser WASM…':recordedApplication||snapshotRequested?'Recorded result · not independently verified. Run recorded input to execute a fresh query.':!runnable?'Explore the input below. This input has no runnable WASM adapter.':!live&&!directRun?'Create a session to enable query edits and execution.':'');
 text('context-state',live?'RUNNABLE SESSION':directRun?'READY TO RUN':'SNAPSHOT · read-only');
 text('context-description','');
 $('start-session').hidden=live||!runnable||directRun||Boolean(application);$('start-session').disabled=busy||!runnable;
 $('start-session').textContent=pendingCheckpoint?'Restore runnable session':'Create runnable session';
 $('view-snapshot').hidden=!live;$('view-snapshot').disabled=busy;
 for(const id of ['check-step','execute-step','run-query'])$(id).disabled=busy||!live||!runnable;
 $('run-query').disabled=busy||!runnable||(!live&&!directRun);
 $('run-query').hidden=(!live&&!directRun)||!runnable;
 $('run-query').title=application?'Admit and solve this query using the retained compilation.':'Check the reduction, then solve if admitted.';text('run-help',$('run-query').title+((application?.family==='lrc'||application?.family==='scheduling'&&['design','optimize'].includes(application.query.mode))?' Timing includes complete result and witness output; JSON conversion and independent checking are separate.':application?.family==='scheduling'?' Timing: clock includes JSON.':''));
 $('run-query').setAttribute('aria-describedby','run-help');
 $('run-query').textContent=busy?'Running…':MODE_LABELS[application?.query.mode]?(completed&&!['optimize','design','helpers'].includes(application.query.mode)?MODE_LABELS[application.query.mode]+' again':MODE_LABELS[application.query.mode]):completed?'Run again':'Run';
 renderAlternatives();
 // A running sweep keeps its result live: it holds the Stop sweep button.
 $('execution-result').inert=busy&&application?.query.mode!=='explore';
 for(const button of $('execution-result').querySelectorAll('.apply-configuration'))button.hidden=!live;
 $('step-controls').hidden=!live||!portableSpec;
 $('execute-step').hidden=!admitted;
 $('execute-step').disabled=busy||!live||!admitted;
 text('step-guidance',admitted?'Reduction admitted. Solve is available.':'Solve becomes available after the reduction is admitted.');
 $('save-checkpoint').hidden=!checkpoint;
 $('save-input').hidden=bundle||(!portableSpec&&!['qec','scheduling','recovery'].includes(lab.active));
 $('save-checkpoint').disabled=busy||!checkpoint;$('save-input').disabled=busy||bundle;
 $('save-run').hidden=!result||!application?.lastCapture||Boolean(recordedApplication);$('save-run').disabled=busy;
 $('run-recorded').hidden=!recordedApplication&&!snapshotRequested;$('run-recorded').disabled=busy;
 $('load-input').disabled=busy;
 $('bundle-record-choice').disabled=busy;$('open-recorded-boundary').disabled=busy||!$('bundle-record-choice').value;
 for(const e of document.querySelectorAll('.tabs,.layout'))e.inert=busy;
 renderBits();
 if(!runnable&&!bundle&&!$('lab-status').textContent)text('lab-status','Snapshot inspection only. This application has no matching executable module in this workspace.');
}
function changed(){
 if((recordedApplication&&recordedApplication.domain!==lab.active)||(pendingParent&&pendingParent.domain!==lab.active)){
  invalidate('Recorded application context cleared after changing domain.');bundle=false;visibility(false);$('bundle-details').hidden=true;
 }
 if(bundle||portableSpec){update();return;}
 const next=`${lab.active}:${sourceRevision}`;
 if(next!==signature){
  signature=next;client?.close();client=undefined;campaignId=undefined;application?.close();
  application=applicationFor(lab.active,lab.domains[lab.active]);
  if(application&&['lrc','scheduling'].includes(application.family)&&!lab.domains[lab.active].query?.mode)application.query.mode='optimize';
  result=undefined;checkpoint=undefined;queryRevision++;lab.setCapacityDraft(null);lab.setProjection(null);syncQuery();
  text('execution-result','');text('execution-contract','');$('execution-details').hidden=true;events=[];renderEvents();
  text('projection-details',application?.scope||'');text('lab-status','');
  lab.setApplicationResult(null);if(lab.mode==='live')lab.setMode('snapshot');
 }
 update();
}
addEventListener('lab-render',changed);
// Hash routes (#qec, #recovery, …) select a domain after load too.
addEventListener('hashchange',()=>{const view=location.hash.slice(1);if(document.querySelector(`[data-view="${CSS.escape(view)}"]`)&&lab.active!==view)lab.selectView(view);});
async function bundleFailureMessage(error){
 const message=error?.message??String(error);
 if(message==='Engine download failed (409)')return 'This page has been updated. Reload it before reopening the saved run.';
 if(!['Bundle inspection worker failed','Bundle module loading:','Bundle engine module loading:'].some(prefix=>message.startsWith(prefix)))return message;
 const controller=new AbortController(),timer=setTimeout(()=>controller.abort(),1500);
 try{
  // Probe only after a startup failure; never mix asset revisions or retry work.
  const response=await fetch(new URL('./core/bundle-worker.js',import.meta.url),
   {cache:'no-store',signal:controller.signal});
  response.body?.cancel().catch(()=>{});
  if(response.status===409)return 'This page has been updated. Reload it before reopening the saved run.';
 }catch{
  // An unavailable diagnostic does not change the original failure's meaning.
 }finally{clearTimeout(timer);}
 return message;
}
async function perform(work,showElapsed=false){
 if(busy)return;busy=true;update();
 let timer;
 if(showElapsed){
  const started=performance.now(),status=$('run-progress');
  const paint=()=>{status.textContent=`Running · ${Math.floor((performance.now()-started)/1000)} s elapsed`;};
  status.hidden=false;paint();timer=setInterval(paint,1000);
 }
 try{await work();}
 catch(error){const message=await bundleFailureMessage(error);text('lab-status',`Rejected: ${message}`);events.push(`Rejected · ${message}`);renderEvents();}
 finally{if(timer!==undefined){clearInterval(timer);$('run-progress').hidden=true;text('run-progress','');}busy=false;update();if(application&&!recordedApplication&&result?.answer?.kind==='sweep')showSweep(result.answer);}
}
async function ensureSession(){
 if(application){if(!application.session){await application.prepare();events.push('Compiled model · prepared query workspace');renderEvents();}return;}
 if(campaignId)return;
 const spec=makeSpec();client=new CampaignSessionClient();await client.ready();
 const id=`campaign-${crypto.randomUUID()}`;
 try{const r=pendingCheckpoint?await client.restore(id,pendingCheckpoint):await client.create(id,spec);campaignId=id;events.push(`Created · runtime revision ${r.response.revision}`);renderEvents();}
 catch(error){client.close();client=undefined;throw error;}
}
async function step(command){
 await ensureSession();text('lab-status',`${command.command} in WASM…`);
 const response=await client.apply(campaignId,command), snapshot=response.response.transition.snapshot;
 result={input_revision:sourceRevision,query_revision:queryRevision,scope:'Imported portable CampaignSpec',response};
 events.push(`${response.response.transition.outcome} · runtime revision ${response.response.revision} · ${snapshot.spent_assignments} assignments · ${snapshot.executions} executions`);renderEvents();
 const output=$('execution-result');output.replaceChildren();
 const p=document.createElement('p');p.textContent=snapshot.result?`Result: ${snapshot.result.cost===null?'unreachable':`minimum cost ${snapshot.result.cost}`} · imported finite problem`:`${response.response.transition.outcome} · no completed execution`;output.append(p);
 text('execution-contract',JSON.stringify(result,null,2));$('execution-details').hidden=false;
 checkpoint=(await client.checkpoint(campaignId)).response.checkpoint;
 text('lab-status','');return response;
}
const check=()=>{const limits=makeSpec().limits;return step({command:'Check',budget:{max_assignments:Math.min(256,limits.max_check_assignments),max_cell_updates:Math.min(1000000,limits.max_check_cell_updates)}})};
$('start-session').onclick=()=>perform(async()=>{await ensureSession();snapshotRequested=false;lab.setMode('live');text('lab-status','');});
$('view-snapshot').onclick=()=>{snapshotRequested=Boolean(application);application?.close();client?.close();client=undefined;campaignId=undefined;lab.setMode('snapshot');text('lab-status','Snapshot view. Completed results remain recorded; execution controls are hidden.');};
$('check-step').onclick=()=>perform(check);
$('execute-step').onclick=()=>perform(()=>step({command:'Execute'}));
$('run-query').onclick=()=>perform(async()=>{
 if(application){
  await ensureSession();lab.setMode('live');
  if(await application.applyPendingCapacities()){sourceRevision++;signature=`${lab.active}:${sourceRevision}`;events.push('Capacity inputs changed · compiled replacement model');}
  lab.setCapacityDraft(null);application.onProgress=answer=>showSweep(answer);result=await application.run();
  // A found configuration is applied at once and evaluated, so the bars show it without a separate step.
  let found=null;
  if(result.answer.kind==='design'&&result.answer.feasible){
   found=result;const mode=application.query.mode;
   application.pendingCapacities=[...found.answer.capacities];if(application.family==='lrc')application.query.extra=0;application.query.mode='evaluate';
   try{
    if(await application.applyPendingCapacities()){sourceRevision++;signature=`${lab.active}:${sourceRevision}`;events.push('Applied the found configuration · compiled replacement model');}
    result=await application.run();
   }finally{application.query.mode=mode;}
   result.applied=found.answer;
  }
  result.input_revision=sourceRevision;result.query_revision=queryRevision;
  showApplicationResult(result);events.push('Query completed · reused compiled model');renderEvents();
  text('execution-contract',JSON.stringify(result,null,2));$('execution-details').hidden=false;lab.setApplicationResult(result);text('lab-status','');
  $('execution-result').inert=false;return;
 }
 const r=await check();if(r.response.transition.snapshot.evidence==='Admitted')await step({command:'Execute'});
},true);
function download(value,name,type='application/json'){const url=URL.createObjectURL(new Blob([value],{type})),a=document.createElement('a');a.href=url;a.download=name;a.click();setTimeout(()=>URL.revokeObjectURL(url),1000);}
$('save-run').onclick=()=>perform(async()=>{
 const parent=pendingParent&&pendingParent.domain===lab.active?pendingParent:null;
 const bytes=await captureApplicationRun(application.lastCapture,undefined,parent?{parentBundle:parent.file,parentRecord:parent.record_id}:{});
 download(bytes,'application-run.bundle','application/octet-stream');
 text('lab-status',parent?'Child run saved under the selected recorded boundary. The reported answer remains unverified.':'Run bundle saved with source, query and reported result. No verification authority is inherited.');
});
$('run-recorded').onclick=()=>{
 if(busy||(!recordedApplication&&!snapshotRequested))return;
 if(recordedApplication)pendingParent={file:recordedApplication.file,record_id:recordedApplication.record.record_id,domain:recordedApplication.domain};
 bundle=false;recordedApplication=null;snapshotRequested=false;result=undefined;update();$('run-query').click();
};
$('save-checkpoint').onclick=()=>download(checkpoint,'campaign.checkpoint.json');
$('save-input').onclick=()=>{
 const domain=lab.active==='qec'?'qec':lab.active==='scheduling'?'scheduling':lab.active==='recovery'?'recovery':null;
 if(portableSpec)download(JSON.stringify(portableSpec,null,2),'campaign-spec.json');
 else if(domain){const input=structuredClone(lab.domains[domain]);if(application?.family==='qec')input.syndrome=[...application.query.syndrome];if(application?.input.capacities){input.query={...application.query};if(application.pendingCapacities)input.capacities=[...application.pendingCapacities];}download(JSON.stringify({[domain]:input},null,2),`${domain}.json`);}
 else text('lab-status','Use the committed Hadamard corpus for this input; domain JSON import currently supports QEC, scheduling and recovery.');
};
function require(ok,message){if(!ok)throw new Error(message);}
const uint=(v,max)=>Number.isInteger(v)&&v>=0&&v<=max;
function validate(key,d){
 require(d&&typeof d==='object','Missing domain data');
 if(key==='qec'){qecInput(d); }else if(key==='scheduling'){
  if(d.schema==='scheduling.v1'){applicationFor('scheduling',d);return;}
  require(Array.isArray(d.jobs)&&d.jobs.length===10&&d.jobs.every(j=>Array.isArray(j)&&j.length===10&&new Set(j.map(o=>o.machine)).size===10&&j.every(o=>uint(o.machine,9)&&uint(o.duration,1000000)&&o.duration>0)),'This view supports 10 jobs × 10 machines, one operation per machine');
 }else{
  require(d.schema==='lrc-budget.v1','This recovery runner needs the LRC capacity model, not a GF(256) matrix');applicationFor('recovery',d);
 }
}
function visibility(hidden){for(const e of document.querySelectorAll('.tabs,#workload-cards,.layout,.query,.contract:not(#bundle-record-picker),#domain-label,main>h1,main>p'))e.hidden=hidden;}
function showRecordedApplication(saved){
 if(saved.domain==='qec')qecInput({...saved.input,syndrome:saved.query.syndrome});
 loadApplicationInput(saved.domain,structuredClone(saved.input));application.query=structuredClone(saved.query);
 recordedApplication=saved;bundle=true;result=saved.result;syncQuery();showRecordedResult(result);lab.setApplicationResult(null);
 text('execution-contract',JSON.stringify({record_id:saved.record.record_id,run_id:saved.record.run_id,result},null,2));$('execution-details').hidden=false;
 text('lab-status','Opened recorded result · unverified · no solver or provider was started.');
}
function showRecordPicker(file,view,choices){
 inspectionBundle={file,view};
 const select=$('bundle-record-choice');select.replaceChildren();
 const placeholder=document.createElement('option');placeholder.value='';placeholder.textContent='Choose a saved run…';select.append(placeholder);
 for(const record of choices){const option=document.createElement('option');option.value=record.record_id;
  const kind=record.kind==='Start'?'Original run':record.kind==='Fork'?'Derived run':'Later step';
  option.textContent=`${kind} · sequence ${record.sequence} · run …${record.run_id.slice(-8)}`;select.append(option);}
 $('bundle-record-picker').hidden=false;$('open-recorded-boundary').disabled=!select.value;
 text('bundle-record-status',`${choices.length} supported application records found. Choose a saved run to inspect; no provider will start.`);
}
$('bundle-record-choice').onchange=()=>{$('open-recorded-boundary').disabled=busy||!$('bundle-record-choice').value;};
$('open-recorded-boundary').onclick=()=>perform(async()=>{
 if(!inspectionBundle)throw Error('No inspected application bundle is available');
 const saved=await inspectApplicationRun(inspectionBundle.file,inspectionBundle.view,$('bundle-record-choice').value);
 if(!saved)throw Error('Selected boundary is not a supported application record');
 showRecordedApplication(saved);
});
function loadApplicationInput(key,input){
 validate(key,input);if(key in loadedWorkload)loadedWorkload[key]=null;if(key==='qec')input=qecInput(input);
 invalidate('');bundle=false;portableSpec=null;pendingCheckpoint=null;sourceRevision++;
 lab.setMode('snapshot');visibility(false);$('bundle-details').hidden=true;signature='';lab.loadDomain(key,input);
}
const workloads=[
 ...['qec','scheduling','recovery'].map(key=>({id:'original-'+key,title:{qec:'QEC · surface code distance 5',scheduling:'Checkpoint rebuild · 12 GPUs',recovery:'Recovery · 6 pending repairs'}[key],description:lab.domains[key].source||'Generated noisy surface-code memory experiment; full supplied model.',domain:key,input:structuredClone(lab.domains[key])})),
 ...window.applicationWorkloads];
workloadCatalog=workloads;
for(const workload of workloads){const option=document.createElement('option');option.value=workload.id;option.textContent=workload.title;$('workload-select').append(option);}
$('workload-select').onchange=()=>perform(async()=>{
 const workload=workloads.find(w=>w.id===$('workload-select').value);if(!workload)return;
 loadApplicationInput(workload.domain,structuredClone(workload.input));
 loadedWorkload[workload.domain]=workload.id;
 const url=new URL(location.href);url.searchParams.set('workload',workload.id);url.hash=workload.domain;history.replaceState(null,'',url);
 text('workload-description',workload.description);text('lab-status','');renderWorkloads();
});
// Deep link: /applications?workload=ID opens that workload.
{
 const requested=new URLSearchParams(location.search).get('workload');
 if(requested&&workloads.some(w=>w.id===requested)&&!requested.startsWith('original-')){$('workload-select').value=requested;$('workload-select').dispatchEvent(new Event('change'));}
}
renderWorkloads();
$('load-input').onchange=()=>{const file=$('load-input').files[0];$('load-input').value='';if(!file)return;perform(async()=>{
 require(file.size<=16*1024*1024,'Input exceeds 16 MiB');
 if(file.name.endsWith('.bundle')){
  const view=await new BundleClient().inspect(file);
  const saved=view.records.length===1?await inspectApplicationRun(file,view):null;
  if(saved){
   showRecordedApplication(saved);return;
  }
  const choices=applicationRecordChoices(view);
  if(view.records.length>1&&choices.length){
   showRecordPicker(file,view,choices);
   text('lab-status',`${file.name}: choose an application record to open explicitly.`);return;
  }
  invalidate('');bundle=true;portableSpec=null;lab.setMode('snapshot');visibility(true);$('bundle-details').hidden=false;text('bundle-details',JSON.stringify(view,null,2));
  text('lab-status',`${file.name}: ${view.manifest.records} recorded boundaries. Inspect-only bundle; no automatic domain or executable-session conversion.`);return;
 }
 const raw=await file.text();const data=file.name.endsWith('.dem')?{qec:qecInput({dem:raw,syndrome:[]})}:JSON.parse(raw);
 const restoredSpec=data.spec?.schema===1&&Array.isArray(data.records)?data.spec:null;
 const importedSpec=restoredSpec||(data.schema===1&&data.problem&&data.initial_candidate?data:null);
 if(importedSpec){
  require(Array.isArray(importedSpec.problem.blocks)&&importedSpec.problem.blocks.length<=8,'Portable runtime supports up to eight blocks');
  invalidate('');bundle=false;portableSpec=importedSpec;pendingCheckpoint=restoredSpec?JSON.stringify(data):null;sourceRevision++;lab.setMode('snapshot');visibility(true);$('bundle-details').hidden=false;text('bundle-details',JSON.stringify(data,null,2));
  text('lab-status',`${file.name}: imported ${restoredSpec?'checkpoint':'CampaignSpec'} snapshot. Create a session for runtime admission or replay.`);return;
 }
 const key=['qec','scheduling','recovery'].find(k=>data[k]);require(key,'Expected QEC, scheduling or recovery domain JSON, CampaignSpec, or a .bundle file');validate(key,data[key]);if(key==='qec')data[key]=qecInput(data[key]);
 // Validate before replacing any accepted input/context.
 invalidate('');bundle=false;portableSpec=null;pendingCheckpoint=null;sourceRevision++;lab.setMode('snapshot');visibility(false);$('bundle-details').hidden=true;signature='';lab.loadDomain(key,data[key]);
 text('lab-status',`${file.name} loaded as an input snapshot. ${application?'Create a session to compile the model.':'Snapshot inspection is available.'}`);
 });};
addEventListener('pagehide',()=>{client?.close();application?.close();});
window.applicationWorkspace={get result(){return result},get application(){return application},get busy(){return busy}};
changed();
