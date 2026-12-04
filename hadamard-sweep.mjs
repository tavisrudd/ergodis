import {ModuleSession,readyWorkerRace,problemSetupTimings,waitForDiscoveryWorker} from './application-client.js';
import {computeWorkerConfiguration,releaseOtherIdleResources} from './css-thread-broker.mjs';
import {nextWorkBatch} from './work-batch.mjs';
import {verifyHadamard,runHadamardRace} from './hadamard-runner.mjs';
import {plot,formatElapsedTime} from './evolve-progress.mjs';

export async function runHadamardSize(m,{signal,onProgress=()=>{},onPreparation=()=>{},timeLimitMs=90000,mixed=false}={}){
 if(!Number.isInteger(m)||m<3||m>35)throw Error('Invalid bounded-memory source order');
 if(m<=30&&!mixed){const run=await runHadamardRace(m,{signal,onPreparation,onProgress,single:true,timeLimitMs});const r=run.results[0];return {order:4*m,block_order:m,seconds:r.seconds,join_compilation_ms:r.events.reduce((n,e)=>n+(e.compilation_ms||0),0),setup_ms:run.setup_ms,threads:r.state.parallel_partitions,state:r.state,model:'Williamson',timing_scope:run.clock_scope};}
 releaseOtherIdleResources('hadamard-sweep');
 const threads=globalThis.crossOriginIsolated?Math.max(1,computeWorkerConfiguration().workers-1):0;
 const session=new ModuleSession('hadamard','hadamard-williamson.v1',{threads,onPreparation});
 let worker;
 const call=async(name,values=[])=>JSON.parse(new TextDecoder().decode(await session.executeReadout(name,new Uint8Array(new Uint32Array(values).buffer),1,undefined,65536)));
 try{
  session.bindAbort(signal);
  await session.prepare(new TextEncoder().encode(JSON.stringify({schema:'hadamard-williamson.v1',block_order:m,family:mixed?'one-skew-three-symmetric':'Williamson'})),131072);
  if(threads){const begin=performance.now();await call('configure-parallel',[threads]);session.problemPreparationMs+=performance.now()-begin;}
  worker=new Worker('/ergodis/hadamard-discovery-worker.mjs',{type:'module'});await waitForDiscoveryWorker(worker,{signal});
  let proposal,discoveryError,done=false;
  worker.onmessage=({data})=>{if(data.type==='proposal')proposal=data;if(data.type==='error')discoveryError=Error(data.error);if(data.type==='done')done=true;};
  worker.onerror=e=>{discoveryError=Error(e.message);};
  let state=await call('status');const started=await readyWorkerRace(1).ready(session),setup=problemSetupTimings([session]);
  worker.postMessage({m,mixed});let compilation=0,batch=65536;
  const elapsed=()=>Math.max(0,performance.now()-started)/1000;
  while(!proposal){
   if(signal?.aborted)throw new DOMException('Cancelled','AbortError');
   if(discoveryError)throw discoveryError;
   if(done)throw Error('No applicable general join found');
   if(elapsed()*1000>=timeLimitMs)throw Error('Discovery time limit');
   onPreparation('Recognizing additive equalities…');await new Promise(r=>setTimeout(r,16));
  }
  if(proposal.kind!=='partitioned-additive-pair-join.v1')throw Error('Expected bounded-memory join proposal');
  let begin=performance.now();state=await call('install-equality-join',[1]);compilation+=performance.now()-begin;
  while(state.state==='running'){
   if(signal?.aborted)throw new DOMException('Cancelled','AbortError');
   if(elapsed()*1000>=timeLimitMs){state={...state,state:'unfinished',stop_reason:'time-limit'};break;}
   if(state.needs_compile){begin=performance.now();state=await call('compile-next-partition');compilation+=performance.now()-begin;}
   else {state=await call('advance',[batch]);batch=nextWorkBatch(batch,session.workerOperationMs??12,{max:4194304});}
   onProgress({order:4*m,seconds:elapsed(),compilation_ms:compilation,state});
  }
  const seconds=elapsed();if(state.state==='found')verifyHadamard(state.matrix,4*m);
  return {order:4*m,block_order:m,seconds,join_compilation_ms:compilation,...setup,threads:threads||1,state,proposal,model:mixed?'One skew + three symmetric · GS':'Williamson',timing_scope:'ready-worker; discovery and all partition compilation included; problem setup excluded'};
 }finally{worker?.terminate();session.close();}
}

export async function showHadamardSweep(root,{signal,orders=[84,92,100,104,108,112,116,120,124,128,132,136,140],timeLimitMs=null,recorded=null}={}){
 if(recorded)orders=recorded.results.map(r=>r.order);
 root.innerHTML='<section class="card"><h2>Solve time by matrix order</h2><p>No solution matrix supplied. Orders 84–136 use supplied Williamson structure. Order 140 uses one skew and three symmetric circulant rows with the Goethals–Seidel construction. The additive join is general.</p><p class="sweep-status" role="status"></p><div class="sweep-chart"></div><table><thead><tr><th>Order</th><th>Result</th><th>Total solve</th><th>Compilation included</th><th>Problem setup</th></tr></thead><tbody></tbody></table><p class="muted" style="font-size:.85rem">Sequential fresh solves; no learned rules carried between sizes. Worker startup and WASM loading are excluded. Discovery and every partition compilation are included. A time limit is not a proof of nonexistence.</p></section><section class="card"><h2>Proof certificates</h2><div class="sweep-certs"></div></section>';
 const results=[],status=root.querySelector('.sweep-status'),chart=root.querySelector('.sweep-chart');
 for(const order of orders){
  signal?.throwIfAborted();status.textContent=`Order ${order} · preparing…`;
  const r=recorded?recorded.results.find(r=>r.order===order):await runHadamardSize(order/4,{signal,timeLimitMs:timeLimitMs??(order===140?300000:90000),mixed:order===140,onPreparation:m=>{status.textContent=`Order ${order} · ${m}`;},onProgress:p=>{const [bucket,total,probes]=p.state.partition??[0,0,0];status.textContent=`Order ${order} · ${formatElapsedTime(p.seconds)} · partition ${bucket+1} / ${total} · ${probes.toLocaleString()} hash probes`;}});
  signal?.throwIfAborted();results.push(r);
  const row=document.createElement('tr');for(const value of [order===140?'140 · GS':order,r.state.state==='found'?(recorded?'Recorded matrix':'Found · verified'):r.state.state,formatElapsedTime(r.seconds),formatElapsedTime(r.join_compilation_ms/1000),formatElapsedTime((r.setup_ms??0)/1000)]){const td=document.createElement('td');td.textContent=value;row.append(td);}root.querySelector('tbody').append(row);
  chart.replaceChildren(plot(results.filter(x=>x.state.state==='found').map(x=>({x:x.order,y:x.seconds,arm:x.order===140?'specialized':'evolved',timeMarker:true,label:x.order===140?'GS mixed domains · exact join':'Williamson · exact join'})),{xLabel:'Matrix order',yLabel:'Solve seconds · logarithmic scale',yScale:'log',width:Math.max(320,chart.clientWidth),xMin:Math.min(...orders)-(orders.length===1?2:0),xMax:Math.max(...orders)+(orders.length===1?2:0),xTicks:orders.filter((_,i)=>i%2===0||i===orders.length-1)}));
  if(r.state.matrix){const details=document.createElement('details'),summary=document.createElement('summary'),button=document.createElement('button'),out=document.createElement('span'),pre=document.createElement('pre');summary.textContent=`Order ${order} · full ${order} × ${order} matrix`;button.textContent='Verify HHᵀ = nI';button.onclick=()=>{const begin=performance.now();verifyHadamard(r.state.matrix,order);out.textContent=` Verified · ${(performance.now()-begin).toFixed(2)} ms`;};pre.textContent=r.state.matrix.reduce((s,v,i)=>s+(v===1?'+':'−')+((i+1)%order?'':'\n'),'');pre.style='font-size:8px;overflow:auto;max-height:320px';details.append(summary,button,out,pre);root.querySelector('.sweep-certs').append(details);}
 }
 status.textContent=recorded?'Recorded timings · verify matrices below':'Completed · measured in this browser';
 return {kind:'hadamard-size-sweep',results,complete:true};
}

export function showHadamardSweepTrace(root,raw){
 if(raw?.kind!=='hadamard-size-sweep'||!Array.isArray(raw.results)||!raw.results.length||raw.results.length>20)throw Error('Invalid size trace');
 for(const r of raw.results)if(!Number.isInteger(r.order)||r.order<12||r.order>140||r.order%4||!Number.isFinite(r.seconds)||r.seconds<0||!Number.isFinite(r.join_compilation_ms)||r.join_compilation_ms<0||!r.state||!['found','unfinished','exhausted'].includes(r.state.state)||r.state.state==='found'&&(!Array.isArray(r.state.matrix)||r.state.matrix.length!==r.order*r.order||r.state.matrix.some(x=>x!==1&&x!==-1)))throw Error('Invalid size result');
 return showHadamardSweep(root,{recorded:raw});
}
