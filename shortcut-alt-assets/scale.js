import {compileComposition} from './compiler-client.js';
const $=id=>document.getElementById(id);
let intro,racks=4,running=false,mounted=false,current=null,axe=true;
const failed=new Set();
const stripeWidth=()=>racks===4?4:8;
const stripeCount=()=>racks/stripeWidth();
function stripeSource(available,width) {
  const rows=9+width;
  return {schema:'labelled-composition.v1',field:{kind:'prime',order:2},
    inner:{rows:4,cols:1,entries:intro.labels.map(label=>({label:label.values,cost:label.cost}))},
    outer_blocks:available.map(rack=>({rows,cols:4,data:Array.from({length:rows},(_,row)=>Array.from({length:4},(_,kind)=>
      row<8?intro.columns[rack%4][kind][row]:row===rows-1?Number(kind===2):Number(kind===3&&row===8+rack))).flat()}))};
}
function model() {
  const width=stripeWidth(),templates=[],byAvailability=new Map(),stripes=[];
  for(let stripe=0;stripe<stripeCount();stripe++) {
    const first=stripe*width,available=Array.from({length:width},(_,rack)=>rack).filter(rack=>!failed.has(first+rack)),key=available.join(',');
    if(!byAvailability.has(key)) {
      byAvailability.set(key,templates.length);
      templates.push({available,source:available.length?stripeSource(available,width):null,zeroRows:available.map(rack=>8+rack)});
    }
    stripes.push({first,template:byAvailability.get(key)});
  }
  return {width,templates,stripes,failed:[...failed],rawCoordinates:(9+width)*stripes.length};
}
function clearResults() {
  current=null;delete document.documentElement.dataset.scaleCompared;delete document.documentElement.dataset.scaleComplete;
  $('scale-result').hidden=true;$('scale-comparison').hidden=true;
}
function render() {
  clearResults();const cloud=racks>512,groups=cloud?256:Math.ceil(racks/32),columns=cloud?32:Math.min(groups,racks>256?8:4);
  $('scale-grid').style.setProperty('--scale-columns',columns);$('scale-grid').style.setProperty('--scale-rows',Math.ceil(groups/columns));
  $('scale-grid').classList.toggle('scale-dense',racks>16);$('scale-grid').classList.toggle('scale-ultra',racks>256);$('scale-grid').classList.toggle('scale-cloud',cloud);
  $('scale-size').textContent=`${racks.toLocaleString()} racks · ${(4*racks).toLocaleString()} shards · ${stripeCount().toLocaleString()} independent ${stripeCount()===1?'stripe':'stripes'}`;
  $('scale-failure').textContent=failed.size?`${failed.size} ${failed.size===1?'rack':'racks'} offline · ${4*failed.size} shards unavailable. Click a crossed ${cloud?'tile':'rack'} to restore ${cloud?'its offline rack':'it'}.`:`🪓 Click ${cloud?'a tile to take one rack':'a rack'} offline before compiling.`;
  document.querySelector('#scale-section .scale-key').textContent=cloud?'Each tile groups 128 racks. Hold Meta (Alt or ⌘) and left-click to take all 128 offline. A red cross means one or more racks there are offline; click to restore one. Use the rack number to select precisely. Colors show local, global and neighbour shards; outlined tiles supply repair reads.':'Hold Meta (Alt or ⌘) and left-click to take the whole rack block offline. Each rack: two blue local shards, amber global parity, purple neighbour parity. Crossed racks are offline; outlined shards are read; faded neighbour shards are excluded.';
  $('scale-grid').setAttribute('aria-label',`${racks} racks, four shards each; ${failed.size} offline. ${cloud?'Each tile groups 128 racks; use the rack number to choose an exact rack.':''}`);
  if(cloud) {
    $('scale-grid').innerHTML=Array.from({length:groups},(_,group)=>{
      const first=group*128,offline=[...failed].filter(rack=>Math.floor(rack/128)===group),count=offline.length,action=count?`Restore rack ${offline[0]+1}`:`Take rack ${first+1} offline`;
      return `<button type="button" class="scale-pod ${count?'scale-pod-failed':''}" data-scale-pod="${group}" title="Racks ${first+1}–${first+128}; ${count} offline. ${action}. Meta-left-click takes all 128 racks offline." aria-label="Racks ${first+1}–${first+128}, ${count} offline; ${action}; Meta-left-click takes all 128 racks offline"><i></i><i></i><i class="scale-global"></i><i class="scale-neighbour"></i></button>`;
    }).join('');
  }else {
    $('scale-grid').innerHTML=Array.from({length:groups},(_,group)=>{
      const first=group*32,count=Math.min(32,racks-first);
      return `<div class="scale-aisle" data-scale-aisle="${group}"><b>Racks ${first+1}–${first+count}</b><div class="scale-aisle-racks" style="--aisle-columns:${Math.min(count,8)}">${Array.from({length:count},(_,offset)=>{
        const rack=first+offset,offline=failed.has(rack);
        return `<button type="button" class="scale-rack ${offline?'scale-rack-failed':''}" data-scale-rack="${rack}" aria-pressed="${offline}" aria-label="Rack ${rack+1}, ${offline?'offline; restore':'healthy; take offline'}" title="Rack ${rack+1}${offline?' offline; click to restore':'; click to take offline'}"><span>${rack+1}${offline?' ×':''}</span><i class="scale-local" title="L1"></i><i class="scale-local" title="L2"></i><i class="scale-global" title="G"></i><i class="scale-neighbour" title="N"></i></button>`;
      }).join('')}</div></div>`;
    }).join('');
  }
  document.querySelectorAll('[data-scale-size]').forEach(button=>{button.disabled=running;button.setAttribute('aria-pressed',String(Number(button.dataset.scaleSize)===racks));});
  $('scale-rack-number').max=String(racks);$('scale-rack-number').value=String(Math.min(Number($('scale-rack-number').value)||1,racks));
  $('scale-input').textContent=`${((9+stripeWidth())*stripeCount()).toLocaleString()} source coordinates across ${stripeCount().toLocaleString()} stripes. Each stripe has its own eight data coordinates.${cloud?' Synthetic AZ size: 32,768 assumed racks, not an AWS inventory estimate. Each overview tile groups 128 racks.':''}`;
  $('scale-status').textContent='Next: compile this layout, then compare recovery of one lost data block in every stripe.';
  updateRackAction();
}
function updateRackAction() {
  const rack=Number($('scale-rack-number').value)-1;
  $('scale-toggle-rack').textContent=failed.has(rack)?'Restore this rack':'Take this rack offline';
  $('scale-restore').disabled=running||failed.size===0;
}
function toggleRack(rack) {
  if(running||!Number.isInteger(rack)||rack<0||rack>=racks)return;
  failed.has(rack)?failed.delete(rack):failed.add(rack);$('scale-rack-number').value=String(rack+1);render();
}
function replay(template,choices,target) {
  const xor=Array(template.source.outer_blocks[0].rows).fill(0);let cost=0;const reads=[];
  choices.forEach((label,block)=>label.forEach((bit,kind)=>{if(bit){cost++;reads.push({rack:template.available[block],kind});for(let row=0;row<xor.length;row++)xor[row]^=template.source.outer_blocks[block].data[row*4+kind];}}));
  if(xor.some((bit,row)=>bit!==target[row]))throw Error('Original-stripe repair does not replay.');
  return {reachable:true,cost,reads};
}
function kernelAnswer(template,target) {
  if(!template.source)return {reachable:false,cost:null,reads:[]};
  const {emitted}=template.result,retained=new Set(emitted.active_rows);
  if(target.some((bit,row)=>bit&&!retained.has(row)))return {reachable:false,cost:null,reads:[]};
  const key=emitted.active_rows.reduce((key,row,bit)=>key|(target[row]<<bit),0),cost=template.instance.exports.cost(key)>>>0,index=template.instance.exports.plan(key)>>>0;
  if(cost===0xffffffff)return {reachable:false,cost:null,reads:[]};
  const choices=Array.from({length:template.source.outer_blocks.length},(_,block)=>Array.from({length:4},(_,kind)=>
    emitted.plan_encoding==='packed-labels'?(index>>>(block*4+3-kind))&1:(emitted.witnesses[index][Math.floor((block*4+kind)/8)]>>>((block*4+kind)%8))&1));
  const answer=replay(template,choices,target);if(answer.cost!==cost)throw Error('Compiled cost disagrees with original-stripe witness.');return answer;
}
function runKernels(context) {
  let cost=0,recovered=0;const answers=[],reads=[];
  for(const stripe of context.stripes) {
    const template=context.templates[stripe.template],answer=kernelAnswer(template,context.target);answers.push(answer);
    if(answer.reachable){cost+=answer.cost;recovered++;for(const read of answer.reads){const rack=stripe.first+read.rack;if(failed.has(rack))throw Error('Repair reads an offline rack.');reads.push({rack,kind:read.kind});}}
  }
  return {cost,recovered,answers,reads};
}
function controlsDisabled(disabled) {
  document.querySelectorAll('[data-scale-size],.scale-failure-controls button,.scale-failure-controls input,#scale-grid button').forEach(button=>button.disabled=disabled);
  $('scale-compile').disabled=disabled;if(!disabled)updateRackAction();
}
async function compile() {
  if(running)return;running=true;clearResults();controlsDisabled(true);$('scale-compile').textContent='Compiling…';$('scale-status').setAttribute('aria-busy','true');
  const context=model();context.target=[...intro.target.slice(0,8),...Array(context.width+1).fill(0)];
  const preparationStart=performance.now();let compileMs=0,artifactMs=0,verifiedTargets=0;
  try {
    for(let i=0;i<context.templates.length;i++) {
      const template=context.templates[i];if(!template.source)continue;
      template.result=await compileComposition(template.source,{zeroRows:template.zeroRows,onProgress:text=>{$('scale-status').textContent=`Layout ${i+1}/${context.templates.length}: ${text}`;}});
      compileMs+=template.result.compile_ms;artifactMs+=template.result.artifact_ms;
      template.instance=await WebAssembly.instantiate(await WebAssembly.compile(new Uint8Array(template.result.emitted.wasm)));
      const {emitted,status}=template.result;
      const forced=status.projection.certificate.witnesses[0].coordinate;
      template.projected={...template.source,inner:{...template.source.inner,entries:template.source.inner.entries.filter(entry=>entry.label[forced]===0)},outer_blocks:template.source.outer_blocks.map(block=>({rows:emitted.active_rows.length,cols:4,data:emitted.active_rows.flatMap(row=>block.data.slice(row*4,row*4+4))}))};
      for(let mask=0;mask<256;mask++){kernelAnswer(template,[...Array.from({length:8},(_,bit)=>(mask>>bit)&1),...Array(context.width+1).fill(0)]);verifiedTargets++;}
    }
    const preparationMs=performance.now()-preparationStart,summary=runKernels(context);
    $('scale-grid').querySelectorAll('.scale-neighbour').forEach(shard=>shard.classList.add('scale-removed'));
    for(const read of summary.reads) {
      if(racks>512)$('scale-grid').querySelector(`[data-scale-pod="${Math.floor(read.rack/128)}"]`).classList.add('scale-pod-read');
      else {const rack=$('scale-grid').querySelector(`[data-scale-rack="${read.rack}"]`);rack.children[read.kind+1].classList.add('scale-read');rack.closest('.scale-aisle').classList.add('scale-aisle-read');}
    }
    const coordinateWidth=9+context.width;
    const remainingCoordinates=context.stripes.reduce((sum,stripe)=>sum+(context.templates[stripe.template].result?.emitted.active_rows.length||0),0);
    $('scale-bits-before').innerHTML=Array.from({length:Math.min(context.rawCoordinates,512)},(_,row)=>`<i class="${row%coordinateWidth<8?'scale-local':row%coordinateWidth===coordinateWidth-1?'scale-global':'scale-neighbour'}"></i>`).join('');
    $('scale-bits-after').innerHTML=Array.from({length:Math.min(remainingCoordinates,512)},(_,row)=>`<i class="${row%9<8?'scale-local':'scale-global'}"></i>`).join('');
    $('scale-bits-after').style.width=`${100*remainingCoordinates/context.rawCoordinates}%`;
    $('scale-before').textContent=`${context.rawCoordinates.toLocaleString()} coordinates`;
    $('scale-after').textContent=`${remainingCoordinates.toLocaleString()} coordinates · up to 9 per stripe`;
    $('scale-plans-before').innerHTML=`2<sup>${4*racks}</sup>`;$('scale-plans-after').innerHTML=`2<sup>${3*(racks-failed.size)}</sup>`;$('scale-frontier').textContent='≤ 512 per stripe';
    $('scale-state-count').textContent=`${context.stripes.length.toLocaleString()} independent stripes → ${context.templates.filter(template=>template.source).length} shared kernel ${context.templates.filter(template=>template.source).length===1?'layout':'layouts'}`;
    $('scale-benefit').textContent=`Ergodis automatically removes each stripe’s irrelevant neighbour coordinates. Stripe boundaries come from the storage model. Separate data stays separate: an AZ-sized model keeps thousands of small representations, rather than shrinking the whole AZ to nine coordinates.`;
    $('scale-control').textContent='Both paths use the same Rust-derived projection on each independent stripe. Equal layouts share compiled tables; the naive arm builds a fresh exact Rust composition for each stripe.';
    $('scale-kernel').textContent=`Rust shrinking + compilation: ${compileMs.toFixed(1)} ms; artifact extraction: ${artifactMs.toFixed(1)} ms. Total preparation and validation: ${preparationMs.toFixed(1)} ms.`;
    const tableBytes=context.templates.reduce((sum,template)=>sum+(template.result?template.result.emitted.costs.length*8:0),0);
    $('scale-storage').textContent=`${(tableBytes/1024).toFixed(1)} KiB shared cost + witness tables. ${verifiedTargets.toLocaleString()} target checks across compiled layouts. ${context.stripes.length.toLocaleString()} separate data-block recovery jobs.`;
    const records={racks,shards:4*racks,stripes:context.stripes.length,racks_per_stripe:context.width,failed_racks:context.failed.map(rack=>rack+1),healthy_racks:racks-failed.size,source_coordinates:context.rawCoordinates,retained_coordinates:remainingCoordinates,coordinates_per_stripe:9,shared_layouts:context.templates.filter(template=>template.source).length,compile_ms:compileMs,artifact_ms:artifactMs,preparation_ms:preparationMs,verified_targets:verifiedTargets,cost:summary.cost,recovered:summary.recovered,reads:summary.reads,templates:context.templates.map(template=>({available:template.available,status:template.result?.status||'all racks offline'}))};
    current={context,summary,records};$('scale-result').hidden=false;document.documentElement.dataset.scaleComplete=String(racks);$('scale-compile').textContent='Comparing…';await compare();
  }catch(error){$('scale-comparison').classList.remove('scale-race-running');$('scale-comparison').setAttribute('aria-busy','false');if(!$('scale-comparison').hidden)$('scale-naive-time').textContent='Unconfirmed';$('scale-status').textContent=`Recovery comparison unconfirmed: ${error.message}.`;}
  finally{running=false;$('scale-status').setAttribute('aria-busy','false');$('scale-compile').textContent='Compile and compare solvers';controlsDisabled(false);}
}
async function compare() {
  const {context,records}=current,start=performance.now(),summary=runKernels(context),kernelMs=performance.now()-start;
  $('scale-comparison').hidden=false;$('scale-comparison').classList.add('scale-race-running');
  if($('scale-comparison').getBoundingClientRect().bottom>innerHeight)scrollTo({top:Math.max(0,scrollY+$('scale-compile').getBoundingClientRect().top-innerHeight/4),behavior:matchMedia('(prefers-reduced-motion: reduce)').matches?'instant':'smooth'});
  $('scale-comparison').setAttribute('aria-busy','true');
  $('scale-comparison-result').textContent=`Compiled kernel finished · ${summary.recovered.toLocaleString()} / ${context.stripes.length.toLocaleString()} data blocks recovered`;
  $('scale-compiled-time').textContent=`${kernelMs.toFixed(3)} ms · finished`;
  $('scale-naive-time').textContent=`Solving… 0 / ${context.stripes.length.toLocaleString()} stripes`;
  $('scale-naive-bar').style.width='0%';$('scale-compiled-bar').style.width='4px';
  $('scale-comparison-cost').textContent='The prepared kernel has completed its lookups and original-witness replays. The fresh Rust solver is still working on the same independent data blocks.';
  const sources=context.templates.map(template=>template.projected),queries=context.templates.map(template=>template.result?.emitted.active_rows.map(row=>context.target[row])||[]);
  const cases=[],stripeIndices=[];
  context.stripes.forEach((stripe,index)=>{
    const template=context.templates[stripe.template];
    if(template.source&&context.target.every((bit,row)=>!bit||template.result.emitted.active_rows.includes(row))) {
      cases.push({source:stripe.template,query:stripe.template});stripeIndices.push(index);
    }
  });
  const native=cases.length?await compileComposition(context.templates.find(template=>template.source).projected,{jobs:{sources,queries,cases},onProgress:(text,progress)=>{
    $('scale-status').textContent=text;
    if(progress.completed){$('scale-naive-time').textContent=`Solving… ${progress.completed.toLocaleString()} / ${progress.total.toLocaleString()} stripes · ${progress.solve_ms.toFixed(1)} ms so far`;$('scale-naive-bar').style.width=`${progress.completed/progress.total*100}%`;}
  }}):{answers:[],solve_ms:0};
  const replayStart=performance.now();let recovered=0,cost=0;
  native.answers.forEach((answer,index)=>{
    const stripeIndex=stripeIndices[index],stripe=context.stripes[stripeIndex],expected=summary.answers[stripeIndex];
    if(answer.reachable!==expected.reachable||(answer.reachable&&answer.cost!==expected.cost))throw Error('Fresh Rust solve and compiled kernel disagree.');
    if(answer.reachable){const checked=replay(context.templates[stripe.template],answer.local_labels,context.target);if(checked.cost!==answer.cost)throw Error('Fresh Rust witness cost is wrong.');recovered++;cost+=checked.cost;}
  });
  if(recovered!==summary.recovered||cost!==summary.cost)throw Error('Recovery workloads disagree.');
  const naiveMs=native.solve_ms+performance.now()-replayStart,max=Math.max(naiveMs,kernelMs,.001);
  $('scale-comparison').classList.remove('scale-race-running');$('scale-comparison').setAttribute('aria-busy','false');
  $('scale-naive-time').textContent=`${naiveMs.toFixed(1)} ms`;$('scale-compiled-time').textContent=`${kernelMs.toFixed(3)} ms`;
  $('scale-naive-bar').style.width=`${naiveMs/max*100}%`;$('scale-compiled-bar').style.width=`${kernelMs/max*100}%`;
  $('scale-comparison-result').textContent=`Both recover ${recovered.toLocaleString()} / ${context.stripes.length.toLocaleString()} independent data blocks · ${cost.toLocaleString()} total shard reads`;
  $('scale-comparison-cost').textContent=`Same workload and shrunken representation: up to 9 coordinates per stripe, ${records.retained_coordinates.toLocaleString()} in total. Fresh Rust composition + original-witness replay vs prepared kernel + original-witness replay. Preparation: ${records.preparation_ms.toFixed(1)} ms, paid earlier. Module loading, input encoding and worker messaging are outside the solve clocks. One live sample; small timings can fluctuate.`;
  $('scale-status').textContent=summary.recovered===context.stripes.length?'Finished: every requested data block recovered; no repair reads an offline rack.':`Finished: ${context.stripes.length-summary.recovered} requested data blocks cannot be recovered with these racks offline. Both paths agree.`;
  $('scale-comparison').hidden=false;records.comparison={naive_ms:naiveMs,kernel_ms:kernelMs,cost,recovered,jobs:context.stripes.length,shared_coordinates:records.retained_coordinates};
  $('scale-records').textContent=JSON.stringify(records,null,2);document.documentElement.dataset.scaleCompared=String(racks);
}
export function mountScaleDemo(source) {
  intro=source;$('scale-section').hidden=false;if(mounted)return;mounted=true;render();
  document.querySelectorAll('[data-scale-size]').forEach(button=>button.addEventListener('click',()=>{if(running)return;racks=Number(button.dataset.scaleSize);failed.clear();render();}));
  $('scale-compile').addEventListener('click',compile);
  $('scale-axe').addEventListener('click',()=>{if(running)return;axe=!axe;$('scale-axe').setAttribute('aria-pressed',String(axe));$('scale-grid').classList.toggle('scale-axe-active',axe);$('scale-grid').classList.remove('scale-block-hit');});
  $('scale-grid').classList.add('scale-axe-active');
  const blockPointer=event=>$('scale-grid').classList.toggle('scale-block-hit',axe&&!running&&(event.metaKey||event.altKey));
  window.addEventListener('keydown',blockPointer);window.addEventListener('keyup',blockPointer);
  window.addEventListener('blur',()=>$('scale-grid').classList.remove('scale-block-hit'));
  $('scale-grid').addEventListener('pointermove',blockPointer);
  $('scale-grid').addEventListener('click',event=>{
    if(!axe||running)return;const rack=event.target.closest('[data-scale-rack]'),pod=event.target.closest('[data-scale-pod]');
    if((event.metaKey||event.altKey)&&(rack||pod)){
      event.preventDefault();const first=pod?Number(pod.dataset.scalePod)*128:Number(rack.closest('[data-scale-aisle]').dataset.scaleAisle)*32,count=pod?128:Math.min(32,racks-first);
      for(let offset=0;offset<count;offset++)failed.add(first+offset);
      $('scale-rack-number').value=String(first+1);render();
    }else if(rack)toggleRack(Number(rack.dataset.scaleRack));
    else if(pod){const first=Number(pod.dataset.scalePod)*128,offline=[...failed].find(rack=>rack>=first&&rack<first+128);toggleRack(offline??first);}
  });
  $('scale-rack-number').addEventListener('input',updateRackAction);
  $('scale-toggle-rack').addEventListener('click',()=>toggleRack(Number($('scale-rack-number').value)-1));
  $('scale-restore').addEventListener('click',()=>{if(running)return;failed.clear();render();});
}
