const CLOCK_SCOPE='clock includes JSON';
import {validateFaultSearch,validateFaultExclusion,validateFaultCompletion,validateFaultProgress} from './fault-result.mjs';
import {ModuleSession,readyWorkerRace,problemSetupTimings} from './application-client.js';
import {createRaceViewScope,raceResultRow} from './race-ui.mjs';
import {plot,scheduleChartPaint,formatElapsedTime,formatProblemSetup} from './evolve-progress.mjs';
const $=id=>document.getElementById(id),encode=new TextEncoder(),decode=new TextDecoder(),bytes=v=>encode.encode(JSON.stringify(v));
const scope=createRaceViewScope();let controller,sessions=[],last=null;
const sourcePromise=fetch('/ergodis/circuit-source.json').then(r=>{if(!r.ok)throw Error('Circuit source unavailable');return r.text();});sourcePromise.catch(()=>{});
const call=(session,name,q={},run)=>session.executeReadout(name,bytes(q),1,run,name==='discover-retraction'?8*1024*1024:4096).then(b=>JSON.parse(decode.decode(b)));
/**
 * This run's arms beside the recorded native solvers, and a verdict counted
 * from both: which solvers resolved the radius-5 question within their limits.
 */
function renderComparison(states,radius){
 const body=$('comparison-rows');for(const row of body.querySelectorAll('tr[data-source=run]'))row.remove();for(const row of body.querySelectorAll('tr[data-first]'))delete row.dataset.first;
 const label={evolved:'Ergodis · checked retraction + search',baseline:'Ergodis · unreduced search'},runs=['evolved','baseline'].filter(arm=>states[arm]).map(arm=>({arm,...states[arm],resolved:/^(Excluded|Witness)/.test(states[arm].status),terminal:!/^Searching/.test(states[arm].status)}));
 const ordered=[...runs].sort((a,b)=>(b.resolved-a.resolved)||(a.resolved?a.seconds-b.seconds:0));
 for(const r of ordered.reverse()){const tr=document.createElement('tr');tr.dataset.source='run';if(r.resolved&&r===ordered.at(-1))tr.dataset.first='';for(const value of [label[r.arm]+(r.resolved?' ✓':''),`This run, in your browser · ${CLOCK_SCOPE}`,r.terminal?r.status+' · '+formatElapsedTime(r.seconds):r.status]){const td=document.createElement('td');td.textContent=value;tr.append(td);}body.prepend(tr);}
 const recorded=[...body.querySelectorAll('tr[data-solver]')],names=[...new Set(recorded.map(r=>r.dataset.solver))],limit=Math.max(...recorded.map(r=>Number(r.dataset.limit)));
 const list=items=>items.length<2?items.join(''):`${items.slice(0,-1).join(', ')} and ${items.at(-1)}`;
 const best=runs.filter(r=>r.resolved).sort((a,b)=>a.seconds-b.seconds)[0];
 const proof=$('comparison-proof'),reduced=best?.arm==='evolved';proof.hidden=!reduced;proof.textContent=reduced?`✓ Ergodis also returns the checked retraction behind its ${best.status.startsWith('Excluded')?'exclusion':'witness'}. Verify reduction and exclusion below repeats the result with an independent checker, outside the race. The recorded solvers returned no answer within their limit.`:'';
 $('comparison-verdict').textContent=best?`Only Ergodis resolved this question: its ${label[best.arm].slice(10)} arm ${best.status.startsWith('Excluded')?`excluded every undetected logical error of up to ${radius} faults`:`found an undetected logical error (${best.status.toLowerCase()})`} in ${formatElapsedTime(best.seconds)}${best.arm==='evolved'?', a time that includes discovering and checking the retraction it used':''}; ${list(names)} were each unresolved at ${limit} s.`:`${list(names)} were each unresolved at ${limit} s${runs.length&&runs.every(r=>r.terminal)?'; this run did not resolve it either':runs.length?'; this run is still searching':''}.`;
}
function close(){controller?.abort();for(const s of sessions)s.close();sessions=[];}
function reset(){scope.next();close();last=null;$('verify').disabled=false;for(const id of ['results','charts','proof'])$(id).hidden=true;$('stop').hidden=true;$('run').disabled=false;$('run').removeAttribute('aria-busy');$('question').textContent=`Can up to ${$('radius').value} faults cause an undetected logical error?`;$('status').textContent='Ready to compare the selected query.';}
for(const id of ['radius','limit'])$(id).onchange=reset;
$('stop').onclick=()=>{scope.next();close();$('stop').hidden=true;$('run').disabled=false;$('run').removeAttribute('aria-busy');for(const row of $('rows').children){const result=row.querySelector('strong');if(result?.textContent.startsWith('Searching')){result.textContent='Stopped · incomplete';row.lastChild.textContent='In-flight check count unavailable';}}$('status').textContent='Stopped. Partial coverage is not exclusion.';};
$('run').onclick=async()=>{
 reset();const token=scope.current;controller=new AbortController();const signal=controller.signal;
 const radius=Number($('radius').value),seconds=Number($('limit').value);
 if(!Number.isInteger(radius)||radius<1||radius>8||!Number.isInteger(seconds)||seconds<1||seconds>120){$('status').textContent='Use radius 1–8 and time limit 1–120 seconds.';return;}
 $('run').disabled=true;$('run').setAttribute('aria-busy','true');$('stop').hidden=false;
 const states={},points=[],finishes=[],rows={};let origin=0,receipt=null,red=null;
 const paint=scheduleChartPaint(()=>{
  if(!scope.accepts(token))return;
  $('workchart').replaceChildren(plot(points.filter(p=>p.work!=null).map(p=>({...p,y:p.work})),{timeAxis:true,width:Math.max(320,$('workchart').clientWidth),yLabel:'Candidate checks · logarithmic scale',yScale:'log',finishes}));
  $('chart').replaceChildren(plot(points,{timeAxis:true,interpolation:'step-after',width:Math.max(320,$('chart').clientWidth),yLabel:'Unchecked roots · logarithmic scale',yScale:'log',yMax:Math.max(1,...points.map(p=>p.y)),yTicks:[0,1,10,100,1000,Math.max(1,...points.map(p=>p.y))],finishes}));
 },{signal});
 function emit(arm,remaining,status,work,terminal=false,at=null){
  if(!scope.accepts(token))return;
  const elapsed=at==null?(performance.now()-origin)/1000:at;
  states[arm]={remaining,status,work,seconds:elapsed,clock_scope:CLOCK_SCOPE};points.push({arm,x:elapsed,y:remaining,work});
  if(points.length>1024){const kept=points.filter((_,i)=>i<8||i%2===0||i>points.length-8);points.splice(0,points.length,...kept);}
  rows[arm].result.textContent=status+(terminal?' · '+formatElapsedTime(elapsed):'');rows[arm].detail.textContent=status.startsWith('Time limit')?(work?work.toLocaleString()+' reported checks · in-flight count unavailable':'In-flight check count unavailable'):work.toLocaleString()+' candidate checks';
  if(radius===5)renderComparison(states,radius);
  if(terminal)finishes.push({arm,seconds:elapsed,stopped:!status.startsWith('Excluded'),label:arm==='evolved'?'Retraction search':'Unreduced search'});
  paint();if(terminal)paint.flush();
 }
 try{
  const raw=await sourcePromise;if(!scope.accepts(token))return;const original=JSON.parse(raw),n=original.faults.length;
  for(let i=0;i<2;i++){const s=new ModuleSession('fault','sparse-fault-source.v1',{onPreparation:m=>{if(scope.accepts(token))$('status').textContent=m;}});s.bindAbort(signal);sessions.push(s);}
  const owned=[...sessions];await Promise.all(owned.map(async s=>{await s.prepare(encode.encode(raw),8*1024*1024);const start=performance.now();await call(s,'start-search',{radius,shard:0,shards:1,run:1});s.problemPreparationMs+=performance.now()-start;}));
  if(!scope.accepts(token))return;const gate=readyWorkerRace(2);origin=(await Promise.all(owned.map(s=>gate.ready(s))))[0];
  $('rows').replaceChildren();for(const arm of ['evolved','baseline']){rows[arm]=raceResultRow(document,arm,'Checked retraction + search');rows[arm].row.firstChild.textContent=arm==='evolved'?'Checked retraction + search':'Unreduced search';$('rows').append(rows[arm].row);}
  $('setup').textContent=formatProblemSetup(problemSetupTimings(owned));$('results').hidden=false;$('charts').hidden=false;$('comparison').hidden=radius!==5;$('status').textContent='Searching in ready workers…';
  for(const arm of ['baseline','evolved']){points.push({arm,x:0,y:n,work:0});emit(arm,n,'Searching…',0);}
  await Promise.all(owned.map(async(s,index)=>{
   const arm=index?'evolved':'baseline';let remaining=n,work=0;
   const timer=setTimeout(()=>s.close(new DOMException('Time limit reached','TimeoutError')),seconds*1000);
   const solve=async(model,run)=>{
    remaining=model.faults.length;emit(arm,remaining,'Searching…',work);
    if(run)await call(s,'start-search',{radius,shard:0,shards:1,run:1},run);
    const input=new Uint8Array(12),v=new DataView(input.buffer);v.setUint32(0,6,true);v.setUint32(4,1,true);v.setUint32(8,256,true);
    const progress=p=>{
     validateFaultProgress(p,{run:1,radius,shard:0,shards:1,total:model.faults.length,work,completed:model.faults.length-remaining});
     if(!scope.accepts(token))return;
     const elapsed=validateFaultCompletion(p.completedAt,performance.timeOrigin,origin)/1000;
     for(const sample of p.history){
      if(sample.run!==1||sample.radius!==radius||sample.shard!==0||sample.shards!==1||Number(sample.total_roots)!==model.faults.length)throw Error('Search history binding');
      points.push({arm,x:validateFaultCompletion(sample.completedAt,performance.timeOrigin,origin)/1000,y:model.faults.length-Number(sample.completed_roots),work:Number(sample.work_units)});
     }
     const count=Number(p.work_units),left=model.faults.length-Number(p.completed_roots);
     if(!Number.isSafeInteger(count)||count<work||left>remaining||left<0)throw Error('Nonmonotone search progress');
     work=count;remaining=left;emit(arm,remaining,'Searching…',work,false,elapsed);
    };
    const done=await s.executeLoop(input,{maxBatch:65536,run,onProgress:progress});progress(done);
    const elapsed=validateFaultCompletion(done.completedAt,performance.timeOrigin,origin)/1000;
    if(elapsed>=seconds)throw new DOMException('Time limit reached','TimeoutError');
    clearTimeout(timer); // Computation finished; result retrieval keeps the RPC watchdog.
    const r=await call(s,'search-result',{run:1},run);
    validateFaultSearch(r,{source:model,sourceHash:run?receipt.reduced_sha256:s.inputDigest,radius,shard:0,shards:1,budget:Number.MAX_SAFE_INTEGER});
    if(r.run!==1||r.candidates!==done.work_units||r.roots!==Number(done.completed_roots)||r.status!==done.verdict)throw Error('Final search checkpoint mismatch');
    if(r.status==='found')emit(arm,remaining,'Witness of '+r.witness.length+' faults',work,true,elapsed);
    else if(r.status==='exhausted'&&remaining===0)emit(arm,0,'Excluded through '+radius,work,true,elapsed);
    else throw Error('Incomplete root accounting');
   };
   try{
    if(index){const p=await call(s,'discover-retraction');if(typeof p.admitted!=='boolean')throw Error('Invalid discovery response');if(p.admitted){if(p.certificate?.source_sha256!==s.inputDigest)throw Error('Invalid discovery binding');receipt=p.certificate;red=p.reduced_json;const model=JSON.parse(red);$('verify').disabled=true;const inspect=()=>{$('proof').hidden=false;$('structure').parentElement.open=true;$('reduction').textContent=`${n.toLocaleString()} → ${model.faults.length.toLocaleString()} fault columns · checked retraction`;$('structure').textContent=JSON.stringify({schema:receipt.schema,source_sha256:receipt.source_sha256,reduced_sha256:receipt.reduced_sha256,kept_detectors:receipt.kept_detectors.length,representatives:receipt.representative_faults.length,source_images:receipt.fault_images.length,claim:'unit-cost minimum preserved; exclusion requires separate checking'},null,2);};points.push({arm,x:(performance.now()-origin)/1000,y:model.faults.length,label:'Checked retraction admitted',select:inspect,markerRadius:2.5});await s.withModel(encode.encode(red),run=>solve(model,run));}else await solve(original);}
    else await solve(original);
   }catch(error){if(!signal.aborted&&scope.accepts(token)){if(error.name!=='TimeoutError')throw error;emit(arm,remaining,'Time limit · incomplete',work,true);}}
   finally{clearTimeout(timer);}
  }));
  if(!scope.accepts(token))return;
  last={raw,red,receipt,radius,states,clock_scope:CLOCK_SCOPE};$('verify').disabled=false;$('status').textContent=`Comparison finished · ${CLOCK_SCOPE}. Each arm reports its own coverage and stop condition.`;
  if(receipt){$('proof').hidden=false;$('reduction').textContent=`${n.toLocaleString()} → ${receipt.representative_faults.length.toLocaleString()} fault columns · independently checked retraction`;$('structure').textContent=JSON.stringify({schema:receipt.schema,source_sha256:receipt.source_sha256,reduced_sha256:receipt.reduced_sha256,kept_detectors:receipt.kept_detectors.length,representatives:receipt.representative_faults.length,source_images:receipt.fault_images.length,claim:'minimum unit-cost logical-fault weight preserved; not a distance proof'},null,2);$('verification').textContent='';}
 }catch(error){if(scope.accepts(token)){$('status').textContent='Comparison failed: '+error.message;close();}}
 finally{paint();paint.flush();if(scope.accepts(token)){$('run').disabled=false;$('run').removeAttribute('aria-busy');$('stop').hidden=true;}}
};
$('verify').onclick=async()=>{
 if(!last)return;const token=scope.current,snapshot=last;$('verify').disabled=true;let checker;
 try{checker=new ModuleSession('fault','sparse-fault-source.v1');checker.bindAbort(controller.signal);sessions.push(checker);await checker.prepare(encode.encode(snapshot.raw),8*1024*1024);if(!scope.accepts(token))return;
  const start=performance.now();const checked=await call(checker,'verify-retraction',{reduced_json:snapshot.red,certificate:snapshot.receipt});if(checked.valid!==true||checked.source_sha256!==checker.inputDigest||checked.reduced_sha256!==snapshot.receipt.reduced_sha256)throw Error('Invalid reduction check binding');
  const result=await checker.withModel(encode.encode(snapshot.red),run=>call(checker,'verify-exclusion',{radius:snapshot.radius,budget:100_000_000},run));
  validateFaultExclusion(result,{sourceHash:snapshot.receipt.reduced_sha256,radius:snapshot.radius,roots:snapshot.receipt.representative_faults.length});
  if(scope.accepts(token))$('verification').textContent=result.excluded?` Verified exclusion ≤ ${snapshot.radius} · ${formatElapsedTime((performance.now()-start)/1000)}`:' Exclusion not verified: counterexample or work limit.';
 }catch(error){if(scope.accepts(token))$('verification').textContent=' Verification failed: '+error.message;}
 finally{checker?.close();if(scope.accepts(token))$('verify').disabled=false;}
};
$('download').onclick=()=>{if(!last)return;const payload={schema:'fault-retraction-bundle.v1',source_json:last.raw,reduced_json:last.red,certificate:last.receipt,claimed_radius:last.radius,verification:'must independently check; downloading grants no authority'};const url=URL.createObjectURL(new Blob([JSON.stringify(payload)],{type:'application/json'})),a=document.createElement('a');a.href=url;a.download='fault-retraction.json';a.click();setTimeout(()=>URL.revokeObjectURL(url),1000);};
window.addEventListener('pagehide',close);
