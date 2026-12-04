import {symmetricCorrelationSource} from './hadamard-source.mjs';
import {chartUpdateRate} from './application-client.js';
export {chartUpdateRate} from './application-client.js';
import {verifyIndependentChoices} from './direct-choice.mjs';
// Cold presentation accounting; this module never grants mathematical admission.
const count = (x, name) => {
 if(typeof x!=='string'||!/^\d{1,78}$/.test(x))throw Error(`${name} must be an unsigned decimal string`);
 return BigInt(x);
};
export function readTrace(raw){
 if(raw.schema!=='ergodis.progress.v1'||typeof raw.run_id!=='string'||typeof raw.scope!=='string'||!Array.isArray(raw.samples)||raw.samples.length>10000)throw Error('Invalid bounded progress trace');
 const total=count(raw.initial_states,'initial_states');let previous=null;
 const samples=raw.samples.map(s=>{
  if(!Number.isFinite(s.elapsed_s)||s.elapsed_s<0)throw Error('Invalid elapsed time');
  if(s.sequence!==undefined&&(!Number.isSafeInteger(s.sequence)||s.sequence<0))throw Error('Invalid event sequence');
  if(previous?.sequence!==undefined&&s.sequence!==undefined&&s.sequence<=previous.sequence)throw Error('Nonmonotone event sequence');
  const visited=count(s.visited,'visited'),eliminated=count(s.eliminated,'eliminated'),remaining=count(s.remaining,'remaining'),processed=count(s.processed,'processed');
  if(visited+eliminated+remaining!==total)throw Error('Coverage must partition the original state space without overlap');
  if(previous&&(s.elapsed_s<previous.elapsed_s||(s.elapsed_s===previous.elapsed_s&&!(Number.isSafeInteger(s.sequence)&&Number.isSafeInteger(previous.sequence)&&s.sequence>previous.sequence))||visited<previous.visited||eliminated<previous.eliminated||processed<previous.processed))throw Error('Nonmonotone progress; start a new trace for a restart or changed scope');
  const dt=previous?s.elapsed_s-previous.elapsed_s:0;
  const item={...s,visited,eliminated,remaining,processed,covered:visited+eliminated,
   rate:dt?Number(visited+eliminated-previous.covered)/dt:null,
   processing_rate:dt?Number(processed-previous.processed)/dt:null,
   newly_eliminated:previous?eliminated-previous.eliminated:eliminated};
  if(item.newly_eliminated>0n&&(!s.reduction||typeof s.reduction.id!=='string'||typeof s.reduction.evidence!=='string'||s.reduction.status!=='admitted'))throw Error('Eliminated states need a reported admitted reduction and evidence reference');
  previous=item;return item;
 });
 return {...raw,total,samples};
}
export function discoveryData(payload){
 const samples=(payload.progress||[]).map(p=>({...p,...p.summary,...p.progress})).filter(p=>Number.isFinite(p.wall_clock)&&Number.isSafeInteger(p.tested)&&p.tested>=0);
 const t0=samples[0]?.wall_clock;let prev;
 const timed=samples.map(s=>{const dt=prev?s.wall_clock-prev.wall_clock:0;const rate=dt>0&&s.tested>=prev.tested?(s.tested-prev.tested)/dt:null;prev=s;return {x:s.wall_clock-t0,y:s.tested,rate};});
 return {timed,classes:(payload.discovery||[]).filter(p=>Number.isSafeInteger(p.tested)&&Number.isSafeInteger(p.classes)).map(p=>({x:p.tested,y:p.classes})),run:payload.run_id||'Unknown run',live:payload.live===true};
}
export function formatElapsedTime(seconds){
 return seconds<0.75?`${(seconds*1000).toLocaleString(undefined,{maximumFractionDigits:1})} ms`:`${seconds.toFixed(2)} s`;
}
// Expand in fixed decades. Values below the adaptive floor share the left edge.
export function timeAxisMaximum(seconds){return 10**Math.ceil(Math.log10(Math.max(0.01,seconds)));}
export function timeAxisMinimum(seconds){return Math.max(0.0005,10**(Math.floor(Math.log10(Math.max(0.001,seconds)))-3));}
// Keep tick marks even when their labels do not fit. Bounds account for anchoring.
export function spacedAxisLabels(candidates,gap=8){
 let right=-Infinity;
 return candidates.filter(c=>{const left=c.x-(c.anchor==='end'?c.width:c.anchor==='middle'?c.width/2:0);if(left<right+gap)return false;right=left+c.width;return true;});
}
let axisTextContext;
// Long traces exceed the engine's argument limit, so maxima avoid spread arguments.
const largest=(seed,values)=>{let m=Math.max(...seed);for(const v of values)if(v>m)m=v;return m;};
const seriesColor=arm=>arm?.startsWith('compiled')||arm==='specialized'?'var(--eg-d3)':arm?.startsWith('learned')?'var(--eg-d4)':arm==='baseline'?'var(--eg-muted)':'var(--eg-d1)';
export function plot(series,{xLabel,yLabel,yScale='linear',yMax=null,yTicks=null,interpolation='linear',timeAxis=false,xMax=null,xMin=0,xTicks=null,xOrigin=0,minXMax=1,width=760,finishes=[],showFinishLabels=true,showYLabel=true,formatY=x=>x.toLocaleString(undefined,{maximumFractionDigits:0})}){
 if(timeAxis&&xOrigin){
  series=series.map(p=>({...p,x:p.x-xOrigin}));
  finishes=finishes.map(f=>({...f,seconds:f.seconds-xOrigin,...(f.x===undefined?{}:{x:f.x-xOrigin})}));
 }
 const extent=largest([0,...finishes.map(f=>f.x??f.seconds)],series.filter(p=>Number.isFinite(p.x)).map(p=>p.x));
 if(timeAxis)xLabel='Elapsed time · logarithmic scale';
 const ns='http://www.w3.org/2000/svg',svg=document.createElementNS(ns,'svg');svg.setAttribute('viewBox',`0 0 ${width} ${300+16*(showFinishLabels?finishes.length:0)}`);svg.setAttribute('role','img');svg.setAttribute('aria-label',`${yLabel} by ${xLabel}`);
 const points=series.filter(p=>Number.isFinite(p.x)&&Number.isFinite(p.y));
 if(!points.length){const p=document.createElement('p');p.textContent='Not recorded for this run.';return p;}
 // Time coordinates stay in seconds; only presentation changes units. Fit the
 // observed race in fixed steps, with a nonzero range before progress arrives.
 const xmax=timeAxis?Math.max(.001,xMax??timeAxisMaximum(extent)):(xMax??Math.max(minXMax,extent)),rawYmax=largest([1],points.map(p=>p.y)),ymax=Number.isFinite(yMax)&&yMax>0?Math.max(yMax,rawYmax):yScale==='log'?10**Math.ceil(Math.log10(rawYmax)):rawYmax,plotWidth=width-120;
 const evolved=points.filter(p=>(p.arm||'evolved')==='evolved'),evolvedFinishes=finishes.filter(f=>f.arm==='evolved');
 const focusExtent=evolved.length?largest([0,...evolvedFinishes.map(f=>f.x??f.seconds)],evolved.map(p=>p.x)):extent;
 const xmin=Math.min(xmax/2,timeAxisMinimum(focusExtent));
 const scaleX=timeAxis?value=>Math.log10(Math.max(xmin,value)/xmin)/Math.log10(xmax/xmin):value=>(value-xMin)/(xmax-xMin);
 const scaleY=yScale==='log'?value=>Math.log10(1+Math.max(0,value))/Math.log10(1+ymax):value=>value/ymax;
 const ticks=Array.isArray(yTicks)?yTicks.filter(v=>Number.isFinite(v)&&v>=0&&v<=ymax):yScale==='log'?(()=>{const top=Math.ceil(Math.log10(1+ymax)),stride=Math.max(1,Math.ceil(top/5)),values=[0];for(let exponent=stride;exponent<top;exponent+=stride)values.push(10**exponent);return [...values,ymax];})():Array.from({length:5},(_,i)=>ymax*i/4);
 const node=(name,attrs,text)=>{const e=document.createElementNS(ns,name);for(const [k,v]of Object.entries(attrs))e.setAttribute(k,v);if(text!==undefined)e.textContent=text;svg.append(e);return e;};
 const labelledY=new Set(spacedAxisLabels([...ticks].sort((a,b)=>b-a).map(value=>({value,x:240-scaleY(value)*200,width:11,anchor:'middle'})),3).map(label=>label.value));
 for(const value of ticks){const y=240-scaleY(value)*200;node('line',{x1:90,x2:width-30,y1:y,y2:y,stroke:'var(--eg-border)'});if(labelledY.has(value))node('text',{x:80,y:y+4,'text-anchor':'end',fill:'var(--eg-muted)','font-size':11},formatY(value));}
 if(timeAxis){
  const timeTicks=[xmin];for(let exponent=Math.floor(Math.log10(xmin));exponent<=Math.ceil(Math.log10(xmax));exponent++){for(let multiple=1;multiple<=9;multiple++){const t=multiple*10**exponent;if(t<xmin||t>xmax)continue;const x=90+scaleX(t)*plotWidth;node('line',{x1:x,x2:x,y1:240,y2:multiple===1?246:243,stroke:'var(--eg-muted)','stroke-width':0.7,'data-time-tick':t});if(multiple===1&&t>xmin&&scaleX(t)*plotWidth>=40)timeTicks.push(t);}}
  axisTextContext??=document.createElement('canvas').getContext('2d');
  axisTextContext.font=`11px ${getComputedStyle(document.body).fontFamily}`;
  const labels=timeTicks.map(t=>{const text=`${t===xmin?'≤ ':''}${t<1?(t*1000).toLocaleString(undefined,{maximumFractionDigits:1})+' ms':t.toLocaleString()+' s'}`;return {t,text,x:90+scaleX(t)*plotWidth,anchor:t===xmin?'start':t===xmax?'end':'middle',width:axisTextContext.measureText(text).width};});
  for(const label of spacedAxisLabels(labels))node('text',{x:label.x,y:262,'text-anchor':label.anchor,fill:'var(--eg-muted)','font-size':11,'data-time-label':label.t},label.text);
  const note=document.createElementNS(ns,'title');note.textContent=`Time is logarithmic above ${(xmin*1000).toLocaleString()} ms. Earlier times, including zero, share the left edge. The floor changes in fixed steps with the Evolve duration; the full trace and exact finish times are retained. Slopes do not indicate a constant rate.`;svg.append(note);
 }else for(const tick of new Set(xTicks??Array.from({length:5},(_,i)=>Math.round(xMin+(xmax-xMin)*i/4))))node('text',{x:90+scaleX(tick)*plotWidth,y:262,'text-anchor':'middle',fill:'var(--eg-muted)','font-size':11},tick.toLocaleString());
 for(const arm of new Set(points.map(p=>p.arm||'evolved'))){const samples=points.filter(p=>(p.arm||'evolved')===arm),line=interpolation==='step-after'||samples[0]?.stepAfter?samples.flatMap((p,i)=>i?[{x:p.x,y:samples[i-1].y},p]:[p]):samples;node('polyline',{points:line.map(p=>`${90+scaleX(p.x)*plotWidth},${240-scaleY(p.y)*200}`).join(' '),fill:'none','data-series':arm,stroke:seriesColor(arm),opacity:samples[0]?.opacity??1,'stroke-width':1.25,'vector-effect':'non-scaling-stroke','stroke-dasharray':line[0]?.dash??(arm==='specialized'?'3 3':arm==='baseline'?'6 5':'none')});}
 for(const p of points){
  if(!p.select&&!p.endLabel&&!p.timeMarker&&points.length>2)continue;
  const cx=90+scaleX(p.x)*plotWidth,cy=240-scaleY(p.y)*200;
  const e=node('circle',{cx,cy,r:p.select?14:p.endLabel?5:3,opacity:p.opacity??1,fill:p.select?'transparent':seriesColor(p.arm),tabindex:0,role:p.select?'button':'img','aria-label':p.endLabel||p.label||`${yLabel}: ${formatY(p.y)}`});
  if(p.endLabel)node('text',{x:Math.min(cx+12,width-170),y:cy-12,fill:'var(--eg-d1)','font-size':12},p.endLabel);
  if(p.select)node('circle',{cx,cy,r:p.markerRadius??2.5,opacity:p.opacity??1,fill:p.markerColor||'var(--eg-d2)','pointer-events':'none'});
  const title=document.createElementNS(ns,'title');title.textContent=`${p.label||''} · ${xLabel}: ${timeAxis?formatElapsedTime(p.x):p.x}; ${yLabel}: ${formatY(p.y)}`;e.append(title);
  if(p.select){e.style.cursor='pointer';e.onclick=p.select;e.onkeydown=event=>{if(event.key==='Enter'||event.key===' '){event.preventDefault();p.select();}};}
 }

 finishes.forEach((finish,i)=>{const cx=90+scaleX(finish.x??finish.seconds)*plotWidth,color=seriesColor(finish.arm),name=finish.label??(finish.arm==='baseline'?'Search without Evolve':'Evolve');
  node('line',{x1:cx,x2:cx,y1:40,y2:246,stroke:color,'stroke-width':0.4,'vector-effect':'non-scaling-stroke',opacity:0.65*(finish.opacity??1),'data-finish':finish.arm});
  if(!showFinishLabels)return;
  const text=`${name} ${finish.stopped?'stopped':'done'} · ${formatElapsedTime(finish.seconds)}`;
  axisTextContext??=document.createElement('canvas').getContext('2d');axisTextContext.font=`11px ${getComputedStyle(document.body).fontFamily}`;
  const textWidth=axisTextContext.measureText(text).width,left=Math.max(8,Math.min(cx-(cx>width/2?textWidth:0),width-8-textWidth));
  node('text',{x:left,y:278+16*i,'text-anchor':'start',fill:color,opacity:finish.opacity??1,'font-size':11,'data-finish-label':finish.arm},text);
 });
 node('text',{x:90+plotWidth/2,y:291+16*(showFinishLabels?finishes.length:0),'text-anchor':'middle',fill:'var(--eg-text)','font-size':12},xLabel);if(showYLabel)node('text',{x:width<500?15:90,y:20,fill:'var(--eg-text)','font-size':12},yLabel);
 return svg;
}

export function formatProblemSetup(timing){
 if(!Number.isFinite(timing?.compilation_ms)||!Number.isFinite(timing?.other_setup_ms))return `Problem setup: ${formatElapsedTime((timing?.setup_ms??0)/1000)} · excluded from race times`;
 return `Problem setup: ${formatElapsedTime(timing.setup_ms/1000)} (compilation: ${timing.compilation_reused?'reused':formatElapsedTime(timing.compilation_ms/1000)}; other: ${formatElapsedTime(timing.other_setup_ms/1000)}) · excluded from race times`;
}

// Charts depend on width. Their own height changes must not trigger redraws.
export function observeChartWidth(root,paint){
 let width=-1,frame=null,disposed=false;
 const observer=new ResizeObserver(entries=>{
  const next=Math.round(entries[0].contentRect.width);
  if(next===width||disposed)return;
  width=next;
  if(frame===null)frame=requestAnimationFrame(()=>{frame=null;if(!disposed)paint();});
 });
 observer.observe(root);
 return {disconnect(){disposed=true;observer.disconnect();if(frame!==null)cancelAnimationFrame(frame);}};
}

// Coalesce paints, not evidence: callers retain every sample before requesting paint.
export function scheduleChartPaint(draw,{signal}={}){
 let timer=null,frame=null,last=-Infinity,latest;
 const run=()=>{
  frame=null;
  const delay=1000/chartUpdateRate()-(performance.now()-last);
  if(delay>0){timer=setTimeout(queueFrame,Math.ceil(delay));return;}
  last=performance.now();const args=latest;latest=undefined;draw(...args);
 };
 const queueFrame=()=>{timer=null;frame=requestAnimationFrame(run);};
 const paint=(...args)=>{
  if(signal?.aborted)return;
  latest=args;
  if(timer===null&&frame===null)timer=setTimeout(queueFrame,Math.max(0,Math.ceil(1000/chartUpdateRate()-(performance.now()-last))));
 };
 paint.cancel=()=>{clearTimeout(timer);if(frame!==null)cancelAnimationFrame(frame);timer=null;frame=null;latest=undefined;};
 // Terminal state must reach the DOM before successful race cleanup aborts
 // the owned signal. Ongoing progress remains frame scheduled and throttled.
 paint.flush=(...args)=>{
  const pending=args.length?args:latest;paint.cancel();
  if(signal?.aborted||pending===undefined)return;
  last=performance.now();draw(...pending);
 };
 signal?.addEventListener('abort',paint.cancel,{once:true});
 return paint;
}

// Display admission only: these checks never verify a matrix, bound or optimum.
export function readChoiceRace(raw,kind){
 if(raw?.kind!==kind||!Array.isArray(raw.results)||raw.results.length!==(kind==='hadamard-race'&&raw.bridge_comparison?3:2))throw Error('Invalid race trace');
 const time=x=>{if(!Number.isFinite(x)||x<0)throw Error('Invalid recorded time');};
 const integer=x=>Number.isSafeInteger(x)&&x>=0;
 const counter=x=>{if(!(typeof x==='string'&&/^\d{1,20}$/.test(x))&&!integer(x))throw Error('Invalid recorded counter');};
 const array=x=>{if(!Array.isArray(x)||x.length>10000)throw Error('Invalid bounded race history');};
 if(raw.warm_start!=null&&raw.warm_start.discovery_enabled!==false)throw Error('Invalid learned-only marker');
 if(raw.setup_ms!==undefined)time(raw.setup_ms);
 if(kind==='hadamard-race'){
  if(!integer(raw.block_order)||raw.block_order<3||raw.block_order>30||raw.order!==4*raw.block_order)throw Error('Hadamard source order mismatch');
  const arms=raw.bridge_comparison?['baseline','evolved','specialized']:['baseline','evolved'];
  if(new Set(raw.results.map(r=>r.arm)).size!==arms.length||raw.results.some(r=>!arms.includes(r.arm)))throw Error('Invalid race arms');
  for(const r of raw.results){time(r.seconds);array(r.samples);array(r.events);
   const state=s=>{if(s?.order!==raw.order||!['running','found','exhausted','cancelled','unfinished'].includes(s.state))throw Error('Hadamard state/source mismatch');counter(s.tested);counter(s.pruned);if(s.matrix!=null&&(!Array.isArray(s.matrix)||s.matrix.length!==raw.order**2||s.matrix.some(x=>x!==1&&x!==-1)))throw Error('Invalid recorded matrix');};
   state(r.state);if(r.state.state==='found'&&!r.state.matrix)throw Error('Missing recorded matrix');
   let previous=0;for(const p of r.samples){time(p.seconds);if(p.arm!==r.arm||p.seconds<previous||p.seconds>r.seconds)throw Error('Invalid sample timeline');previous=p.seconds;state(p.state);}
   previous=0;for(const e of r.events){time(e.seconds);if(e.kind==='additive-pair-join.v1'){if(r.arm!=='evolved'||e.sourceRows!==symmetricCorrelationSource(raw.block_order).rows.length||e.seconds<previous||e.seconds>r.seconds||!integer(e.epoch)||typeof e.formula!=='string')throw Error('Invalid recorded join');previous=e.seconds;continue;}if(e.seconds<previous||e.seconds>r.seconds||!integer(e.epoch)||e.sourceRows!==2**Math.floor(raw.block_order/2)||e.target!==2||JSON.stringify(e.predictors)!=='[0,1]'||!Array.isArray(e.coefficients)||e.coefficients.length!==2||e.coefficients.some(x=>!Number.isInteger(x)||Math.abs(x)>4)||typeof e.formula!=='string')throw Error('Invalid recorded relation');counter(e.tested);previous=e.seconds;}
  }
 }else if(kind==='repair-helper-race'){
  if(raw.specialized)verifyIndependentChoices(raw.model,raw.specialized);
  const model=raw.model,n=raw.repair?.levels,d=model?.capacities?.length;
  if(!integer(n)||n<1||n>80||!integer(d)||d<1||d>16||!Array.isArray(model.families)||model.families.length!==n+1||model.capacities.some(x=>!integer(x))||model.families.some(f=>!Array.isArray(f)||f.length<1||f.length>2||f.some(o=>!Array.isArray(o)||o.length!==d||o.some(x=>!integer(x)))))throw Error('Invalid repair source');
  for(const r of raw.results){time(r.elapsed_s);array(r.samples);array(r.discoveries);
   if(!['yielded','complete','budget-exhausted','cancelled'].includes(r.state?.state)||typeof r.state.result?.feasible!=='boolean'||typeof r.state.result?.optimal!=='boolean')throw Error('Invalid repair state');
   const result=r.state.result;counter(result.nodes);counter(result.total_capacity);array(result.assignment);
   if(result.assignment.some(a=>!integer(a.demand)||a.demand>=model.families.length||!Array.isArray(a.loads)||a.loads.length!==d||a.loads.some(x=>!integer(x))))throw Error('Invalid repair assignment');
   let previous=0;for(const p of r.samples){time(p.seconds);counter(p.nodes);if(p.seconds<previous||p.seconds>r.elapsed_s)throw Error('Invalid sample timeline');previous=p.seconds;}
   previous=0;for(const e of r.discoveries){time(e.seconds);counter(e.nodes);counter(e.epoch);if(e.seconds<previous||e.seconds>r.elapsed_s||!Array.isArray(e.charges)||e.charges.length!==n+1||e.charges.some(x=>!integer(x))||!Array.isArray(e.point)||e.point.length!==d||e.point.some(x=>!integer(x)))throw Error('Invalid recorded helper bound');previous=e.seconds;}
  }
 }else throw Error('Unsupported race trace');
 return raw;
}
