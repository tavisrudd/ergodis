const $=id=>document.getElementById(id);
const escape=value=>String(value).replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
const number=value=>Number(value).toLocaleString('en-US');
let data,selected,clients=[],busy=false,phase=0,scanCount=0,scanTimer=null,scanning=false;
const records=new Map();
const phaseAnchors=['storage-problem','exhaustive-search','find-shortcuts','scale-up','manual-shortcuts'];
let runtimePreparing=false;
let raceResults=[],raceFocus=null,preparedKernel=null,preparedComposer=null,preparedClients=[],preparation=null,kernelLayer='program',shrinkTimer=null,shrinkIndex=0,proposalTimer=null,reuseTarget=null,kernelSerial=0,runtimeRecovery=null,revealedProposals=0,workContext=null,normalizationArtifact=null,shrinkDone=null;
function table(plan) {
  const rows=plan.reads.map(({rack,kind})=>[`Rack ${rack+1} · ${data.source.kinds[kind].name}`,data.source.columns[rack][kind]]);
  rows.push(['XOR of reads',plan.xor],['Required target',data.source.target]);
  return `<div class="table-scroll" tabindex="0" role="region" aria-label="Repair replay bits"><table><thead><tr><th scope="col">Fragment / result</th><th scope="col">Lost block</th><th scope="col">Neighbour bits</th><th scope="col">Shared check</th></tr></thead><tbody>${rows.map(([name,bits])=>`<tr><th scope="row">${escape(name)}</th><td>${bits.slice(0,8).join('')}</td><td>${bits.slice(8,12).join('')}</td><td>${bits[12]}</td></tr>`).join('')}</tbody></table></div>`;
}
function render() {
  const c=selected;
  document.querySelectorAll('[data-case]').forEach(b=>b.setAttribute('aria-pressed',String(b.dataset.case===c.id)));
  for(const [id,value] of [['claim-title',c.title],['claim-why',c.why],['finding-title',c.finding],['finding-summary',c.summary]])$(id).textContent=value;
  $('kept-plans').textContent=number(c.candidatePlans);$('valid-kept').innerHTML=`<strong>${c.validRetained} of ${data.validRepairs} kept</strong> · ${c.validLost?`<em>${c.validLost} lost</em>`:'none lost'}`;
  $('kept-cost').innerHTML=c.best.cost===data.optimum.cost?`<strong>${c.best.cost} reads</strong> · unchanged`:`<strong>${data.optimum.cost} → ${c.best.cost} reads</strong> · <em>${c.best.cost/data.optimum.cost}× as many</em>`;
  $('restricted-domain').className=`result-card ${c.id}`;
  renderScene();
  $('run').textContent=c.id==='safe'?'Check and solve with Ergodis':'Check with Ergodis';
  $('live-result').hidden=true;$('receipt').hidden=true;
  if(records.has(c.id))renderLive(records.get(c.id),true);
  else $('live-status').textContent='The illustration uses an exhaustive source-level reference. Run Ergodis to check this same shortcut in its Rust engine.';
  const anchor=phase===4&&data.cases.some(c=>c.id===location.hash.slice(1))?selected.id:phaseAnchors[phase];
  history.replaceState(null,'',`#${anchor}`);
}
function renderGrid(plan,excludedKind=-1,proposal=false) {
  const reads=new Set(plan.reads.map(r=>`${r.rack}:${r.kind}`));
  for(const row of document.querySelectorAll('#context-stripe .bit-fragment')) {
    const rack=Number(row.dataset.rack),kind=Number(row.dataset.kind),read=reads.has(`${rack}:${kind}`),excluded=Array.isArray(excludedKind)?excludedKind.includes(kind):kind===excludedKind;
    row.classList.toggle('read',read);row.classList.toggle('excluded',excluded&&!proposal);row.classList.toggle('blocked',excluded&&read&&!proposal);row.classList.toggle('proposal',excluded&&proposal);
    row.querySelector('span').textContent=data.source.kinds[kind].key+(excluded?(proposal?' ?':' ×'):'');
    const bits=data.source.columns[rack][kind];
    row.setAttribute('aria-label',`${data.source.kinds[kind].name} on rack ${rack+1}: lost block ${bits.slice(0,8).join('')}, neighbour ${bits.slice(8,12).join('')}, global check ${bits[12]}. ${excluded?proposal?'Proposed shortcut candidate. ':'Skipped by shortcut. ':''}${read?excluded&&!proposal?'Repair fragment blocked.':'Read in shown repair.':''}`);
  }
}
function replayChoices(choices,target=data.source.target) {
  const xor=Array(13).fill(0),reads=[];
  choices.forEach((row,rack)=>row.forEach((read,kind)=>{if(read){reads.push({rack,kind});data.source.columns[rack][kind].forEach((bit,i)=>xor[i]^=bit);}}));
  return {choices,reads,xor,cost:reads.length,repairs:xor.every((bit,i)=>bit===target[i])};
}
function candidate(index) {return replayChoices(Array.from({length:4},(_,rack)=>data.source.labels[(index>>(4*rack))&15].values));}
function scanBits(plan) {
  const strip=bits=>`<span class="bit-strip" aria-hidden="true">${bits.map((bit,row)=>`${row===8||row===12?'<b class="bit-gap"></b>':''}<i class="bit ${row<8?'block-bit':row<12?'neighbour-bit':'global-bit'}" data-on="${bit}"></i>`).join('')}</span>`;
  return `<div class="scan-bits"><div aria-label="Candidate XOR ${plan.xor.join('')}"><strong>XOR of candidate reads</strong>${strip(plan.xor)}</div><div aria-label="Required target ${data.source.target.join('')}"><strong>Required target</strong>${strip(data.source.target)}</div></div>`;
}
function stopScan() {clearTimeout(scanTimer);scanning=false;$('scan-status').setAttribute('aria-busy','false');$('scan-run').textContent='Watch 48 candidate plans';}
function scanFrame() {
  const plan=candidate(scanCount);scanCount++;
  renderGrid(plan);$('scan-replay').innerHTML=scanBits(plan);
  $('scan-status').textContent=`Candidate ${scanCount} of ${data.plans.toLocaleString('en-US')}: ${plan.cost} reads · ${plan.repairs?'valid repair':'does not reconstruct the block'}.`;
  if(scanCount<48)scanTimer=setTimeout(scanFrame,140);
  else {stopScan();$('scan-status').textContent+=' 48 candidates tested; this partial scan establishes no optimum. An exhaustive scan would continue.';}
}
function scrollAction(button,instant=false) {
  requestAnimationFrame(()=>{
    const target=scrollY+button.getBoundingClientRect().top-innerHeight/4,root=document.documentElement;
    const oldRoom=parseFloat(root.style.getPropertyValue('--action-scroll-room'))||0;
    const maximumWithoutRoom=root.scrollHeight-innerHeight-oldRoom;
    root.style.setProperty('--action-scroll-room',`${Math.max(0,target-maximumWithoutRoom)}px`);
    scrollTo({top:target,behavior:instant||matchMedia('(prefers-reduced-motion: reduce)').matches?'instant':'smooth'});
  });
}
function renderScene() {
  if(phase!==2)document.documentElement.style.setProperty('--action-scroll-room','0px');
  stopScan();stopShrink();stopProposalReplay();clearShrinkMarks();
  document.querySelectorAll('[data-phase]').forEach(b=>{if(Number(b.dataset.phase)===phase)b.setAttribute('aria-current','step');else b.removeAttribute('aria-current');});
  document.querySelectorAll('[data-scene]').forEach(el=>el.hidden=Number(el.dataset.scene)!==phase);
  $('stripe-heading').textContent=['Storage problem: repair a lost block','Exhaustive search through candidate plans','Find shortcuts from structure','Scale up','Check shortcuts against the original problem'][phase];
  document.querySelector('.stripe-context').hidden=phase===3;
  if(phase===3){$('precompute-stage').hidden=false;$('precompute-run').disabled=runtimePreparing;void import('/ergodis/shortcut-alt-assets/scale.js').then(module=>module.mountScaleDemo(data.source));return;}
  $('witness-summary').hidden=phase===1||phase===2;
  $('diagram-key').textContent=''+(phase===0?'Outlined rows are the fragments used in an example repair.':phase===1?'Outlined rows are the fragments chosen by the current candidate.':phase===2?'? marks the proposed N shortcut; it has not been admitted.':'× marks skipped rows. Outlines show a valid repair; red outlines show its blocked fragments.');
  if(phase===1){scanCount=0;renderGrid(candidate(0));$('scan-replay').innerHTML=scanBits(candidate(0));$('scan-status').textContent='Ready to scan the first 48 of 65,536 candidate plans.';return;}
  if(phase===2){showDiscovery();renderRepresentation();return;}
  const plan=phase===0||selected.id==='safe'?data.optimum:selected.counter;
  renderGrid(plan,phase===4?selected.kind:-1);
  const blocked=phase===4&&plan.choices.some(choice=>choice[selected.kind]);
  $('witness-title').textContent=phase===0?'An example repair':blocked?'A valid repair the shortcut blocks':'The cheapest repair survives';
  $('witness-cost').textContent=`${plan.cost} reads`+(phase===4?` · ${blocked?'blocked by shortcut':'survives shortcut'}`:'');
  $('witness-description').textContent=plan.reads.map(({rack,kind})=>`${data.source.kinds[kind].key} on rack ${rack+1}`).join(' + ')+'. These fragments reconstruct the lost block and cancel the unrelated bits.';
  $('witness-rule').textContent=phase===0?'Each outlined row is one fragment read.':blocked?`The shortcut skips ${data.source.kinds[selected.kind].key} and blocks this repair.`:'The shortcut keeps every fragment in this repair.';
  $('replay-table').innerHTML=table(plan);
}
function showDiscovery(result=raceFocus) {
  if(phase!==2)return;
  stopShrink();clearShrinkMarks();raceFocus=result;
  document.querySelectorAll('[data-proposal]').forEach(b=>b.setAttribute('aria-pressed',String(b.dataset.proposal===result?.id)));
  if(!result){renderGrid(data.optimum);$('witness-summary').hidden=true;return;}
  const c=data.cases.find(c=>c.id===(result.case_id||result.id)),accepted=result.outcome==='Admitted'||result.outcome==='Unprofitable';
  const plan=accepted?result.plan:result.counter;
  renderGrid(plan,preparedKernel?[preparedKernel.artifact.coordinate,c.kind]:c.kind);$('witness-summary').hidden=false;
  $('diagram-key').textContent='× marks skipped rows. Outlines show the checked repair; red outlines show its blocked fragments.';
  $('witness-title').textContent=result.outcome==='Unprofitable'?'Valid, but already supplied by normalization':accepted?'Retained: the cheapest repair survives':'Discarded: the checker found a lost repair';
  $('witness-cost').textContent=`${plan.reads.length} reads · ${accepted?'survives':'blocked'}`;
  $('witness-description').textContent=plan.reads.map(({rack,kind})=>`${data.source.kinds[kind].key} on rack ${rack+1}`).join(' + ')+'. These fragments replay against the original source.';
  $('witness-rule').textContent=accepted?'All eight valid repairs survive this admitted shortcut.':'This actual checker witness refutes all-repair preservation; it need not be the cheapest repair.';
  $('discovery-detail').textContent=result.outcome==='Unprofitable'?'Repeating this valid normalization removes no new choices; it is not compiled again.':`Skip ${data.source.kinds[c.kind].key}: ${accepted?'retained after admission; 4,096 candidates remain':'discarded because the repair outlined below needs a skipped fragment'}.`;
}
function fillPiles() {
  for(const [name,outcome] of [['retained','Admitted'],['discarded','Refuted']]) {
    const items=raceResults.slice(0,revealedProposals).filter(r=>r.outcome===outcome||(name==='discarded'&&r.outcome==='Unprofitable'));
    $(`${name}-count`).textContent=items.length;
    $(`${name}-pile`).innerHTML=items.length?items.map(r=>{
      const c=data.cases.find(c=>c.id===(r.case_id||r.id)),key=data.source.kinds[c.kind].key;
      if(r.outcome==='Unprofitable')return `<button type="button" class="unprofitable-shortcut" data-proposal="${r.id}" aria-pressed="${raceFocus?.id===r.id}"><strong>△ Skip ${key} again</strong><span>Valid, but removes no additional choices</span></button>`;
      return `<button type="button" data-proposal="${r.id}" aria-pressed="${raceFocus?.id===r.id}"><strong>${outcome==='Admitted'?'✓':'×'} Skip ${key}</strong><span>${outcome==='Admitted'?'All 8 repairs kept · 2-read optimum':`${r.counter.reads.length}-read repair blocked`}</span><small>${r.origin==='structure'?'Detected source structure':r.origin==='seed'?'Supplied starting proposal':'Generated proposal'} · score ${number(r.score)}</small></button>`;
    }).join(''):'<p class="empty-pile">No checked shortcuts yet.</p>';
  }
  document.querySelectorAll('[data-proposal]').forEach(b=>b.addEventListener('click',()=>{showDiscovery(raceResults.find(r=>r.id===b.dataset.proposal));$('context-stripe').scrollIntoView({block:'nearest'});}));
}
function renderRepresentation() {
  if(!data)return;
  $('representation-count').textContent=`${data.source.target.length} bits`;
  $('representation-bits').innerHTML=data.source.target.map((_,row)=>`<i class="representation-bit ${row<8?'block-coordinate':row===data.source.target.length-1?'check-coordinate':'neighbour-coordinate'}" data-coordinate="${row}" aria-label="${row<8?'Lost-block':row===data.source.target.length-1?'Shared check':'Neighbour'} coordinate ${row}"></i>`).join('');
}
function clearShrinkMarks() {
  for(const bit of document.querySelectorAll('#context-stripe .bit'))bit.classList.remove('compiler-inspecting','compiler-kept','compiler-dropped');
}
function stopShrink() {clearTimeout(shrinkTimer);shrinkTimer=null;$('shrink-status').setAttribute('aria-busy','false');if(shrinkDone){const done=shrinkDone;shrinkDone=null;done(false);}}
function shrinkFrame() {
  const a=normalizationArtifact||preparedKernel?.artifact,decision=a.rowAnalysis[shrinkIndex++];
  for(const row of document.querySelectorAll('#context-stripe .bit-fragment'))row.querySelectorAll('.bit').forEach((bit,i)=>{
    bit.classList.toggle('compiler-inspecting',i===decision.row);
    if(i===decision.row&&decision.action==='drop')bit.classList.add('compiler-dropped');
  });
  const coordinate=$('representation-bits').querySelector(`[data-coordinate="${decision.row}"]`);
  $('representation-bits').querySelectorAll('.inspecting').forEach(bit=>bit.classList.remove('inspecting'));
  coordinate?.classList.add('inspecting');
  if(decision.action==='drop')coordinate?.classList.add('projected-away');
  const retained=$('representation-bits').querySelectorAll('.representation-bit:not(.projected-away)').length;
  $('representation-count').textContent=`${retained} bits`;
  const name=decision.row<8?`lost-block bit ${decision.row+1}`:decision.row===data.source.target.length-1?'shared global check':`neighbour bit ${decision.row-7}`;
  $('shrink-status').textContent=`Inspecting ${name}: ${decision.nonzero_after} nonzero contributions across ${decision.observations_after} admitted rack-label combinations. ${decision.action==='drop'?'Always zero after admission → remove this coordinate.':'Still varies → retain this coordinate.'}`;
  if(shrinkIndex<a.rowAnalysis.length)shrinkTimer=setTimeout(shrinkFrame,200);
  else {
    const done=shrinkDone;shrinkDone=null;stopShrink();done?.(true);$('representation-bits').querySelectorAll('.inspecting').forEach(bit=>bit.classList.remove('inspecting'));for(const bit of document.querySelectorAll('#context-stripe .bit'))bit.classList.remove('compiler-inspecting');
    $('shrink-status').textContent=`Automatic projection complete: ${data.source.target.length} → ${a.activeRows.length} coordinates. ${a.removedRows.length} always-zero coordinates removed; dense table capacity shrinks from ${2**data.source.target.length} to ${a.states} entries. The original fragment diagram stays visible for comparison.`;
  }
}
async function replayShrink() {
  if(busy)return;busy=true;$('shrink-run').disabled=true;
  try {
    const context=await engineContext();
    if(!context.normalization) {
      const detected=findStructuralNormalization(data.source);context.trace.normalization=detected;
      const result=await checkProposal({point:[detected.coordinate],origin:'structure'});context.normalization=result;
      const began=performance.now(),projection=analyzeRepresentation(data.source,detected);
      normalizationArtifact={...projection,coordinate:detected.coordinate,states:1<<projection.activeRows.length};
      context.trace.shrinking={before:data.source.target.length,after:projection.activeRows.length,decisions:projection.rowAnalysis,analysis_ms:performance.now()-began};
    }
    stopShrink();clearShrinkMarks();renderRepresentation();shrinkIndex=0;renderGrid({reads:[]},normalizationArtifact.coordinate);$('witness-summary').hidden=true;
    $('diagram-key').textContent='Outlined column: being inspected. Crossed column: automatically projected out.';
    $('shrink-status').setAttribute('aria-busy','true');
    const complete=await new Promise(resolve=>{shrinkDone=resolve;shrinkFrame();});
    if(complete){$('proposal-stage').hidden=false;$('discovery-replay').disabled=false;document.documentElement.dataset.shrinkComplete='true';scrollAction($('shrink-run'),true);}
  } catch(error){$('shrink-status').textContent=`Shrinking unconfirmed: ${error.message}. No later step enabled.`;}
  finally{busy=false;$('shrink-run').disabled=false;}
}
function findStructuralNormalization(source) {
  for(let coordinate=0;coordinate<source.kinds.length;coordinate++) {
    const witnesses=source.columns.map((columns,rack)=>source.target.findIndex((target,row)=>target===0&&columns[coordinate][row]===1&&source.columns.every((cs,r)=>cs.every((bits,k)=>(r===rack&&k===coordinate)||bits[row]===0))));
    if(witnesses.every(row=>row>=0))return {coordinate,value:0,witness_rows:witnesses};
  }
  throw Error('No independently recognizable zero-coordinate normalization.');
}
function analyzeRepresentation(source,{coordinate,value}) {
  const labels=source.labels.map((label,index)=>({...label,index})).filter(label=>label.values[coordinate]===value);
  const rowAnalysis=source.target.map((_,row)=>{
    const count=choices=>source.columns.reduce((total,columns)=>total+choices.filter(label=>label.values.reduce((bit,read,kind)=>bit^(read?columns[kind][row]:0),0)!==0).length,0);
    const nonzeroAfter=count(labels);
    return {row,nonzero_before:count(source.labels),observations_before:source.labels.length*source.racks,nonzero_after:nonzeroAfter,observations_after:labels.length*source.racks,action:nonzeroAfter?'keep':'drop'};
  });
  const activeRows=rowAnalysis.filter(r=>r.action==='keep').map(r=>r.row),removedRows=rowAnalysis.filter(r=>r.action==='drop').map(r=>r.row);
  return {labels,rowAnalysis,activeRows,removedRows};
}
async function compileShortcutKernel(source,nativeAnswer,admission) {
  if(admission?.outcome!=='Admitted')throw Error('Compilation requires a checked admission.');
  const started=performance.now(),{coordinate,value}=admission.parameters;
  const {labels,rowAnalysis,activeRows,removedRows}=analyzeRepresentation(source,admission.parameters);
  if(removedRows.some(row=>source.target[row]!==0))throw Error('An inactive coordinate has a nonzero target.');
  if(activeRows.length>16)throw Error('Projected table exceeds this browser compiler capacity.');
  const states=1<<activeRows.length,pack=bits=>activeRows.reduce((mask,row,i)=>mask|(bits[row]<<i),0);
  const {compileComposition}=await import('/ergodis/shortcut-alt-assets/compiler-client.js');
  const input={schema:'labelled-composition.v1',field:{kind:'prime',order:2},
    inner:{rows:4,cols:1,entries:labels.map(label=>({label:label.values,cost:label.cost}))},
    outer_blocks:source.columns.map(columns=>({rows:source.target.length,cols:4,data:source.target.flatMap((_,row)=>columns.map(bits=>bits[row]))}))};
  const {emitted}=await compileComposition(input,{onProgress:text=>{$('kernel-status').textContent=text;}});
  if(emitted.active_rows.join(',')!==activeRows.join(','))throw Error('Ergodis compiler projection differs from the preview.');
  const costs=new Uint32Array(emitted.costs),plans=new Uint32Array(emitted.plans),transitions=Number(emitted.transitions);
  const familyStarted=performance.now(),familyCosts=new Uint32Array(256).fill(0xffffffff);
  const fullMasks=source.columns.map(columns=>source.labels.map(label=>label.values.reduce((mask,read,kind)=>read?mask^columns[kind].reduce((m,b,row)=>m|(b<<row),0):mask,0)));
  let familyAssignments=0;
  for(let assignment=0;assignment<source.labels.length**source.racks;assignment++) {
    let output=0,cost=0,retained=true;
    for(let rack=0;rack<source.racks;rack++) {
      const label=(assignment>>(4*rack))&15;output^=fullMasks[rack][label];cost+=source.labels[label].cost;
      if(source.labels[label].values[coordinate]!==value)retained=false;
    }
    if((output>>>8)!==0)continue;
    if(!retained)throw Error('Normalization loses a repair in the reusable query family.');
    familyAssignments++;familyCosts[output]=Math.min(familyCosts[output],cost);
  }
  for(let query=0;query<256;query++) {
    const bits=source.target.map((_,row)=>row<8?(query>>row)&1:0),key=pack(bits);
    if(costs[key]!==familyCosts[query])throw Error('Compiled query family disagrees with exhaustive original-source minima.');
  }
  const familyProof={checker:'private exhaustive source-family replay',assignments_checked:source.labels.length**source.racks,targets:256,feasible_assignments:familyAssignments,verified_ms:performance.now()-familyStarted};
  const moduleBytes=new Uint8Array(emitted.wasm),bytes=new Uint8Array(states*8);
  const module=await WebAssembly.compile(moduleBytes),instance=await WebAssembly.instantiate(module);
  const target=pack(source.target),boundSource=JSON.stringify(source);
  const solve=(query=source.target)=>{
    if(JSON.stringify(data.source)!==boundSource)throw Error('Compiled kernel source changed; prepare again.');
    if(query.length!==source.target.length||query.some((bit,row)=>!Number.isInteger(bit)||bit<0||bit>1||(row>=8&&bit!==0)))throw Error('Query falls outside the checked eight-bit lost-block family.');
    const key=pack(query),cost=instance.exports.cost(key)>>>0,encoded=instance.exports.plan(key)>>>0;
    const choices=Array.from({length:source.racks},(_,rack)=>source.labels[(encoded>>(4*rack))&15].values);
    const plan=replayChoices(choices,query);
    if(cost!==plan.cost||!plan.repairs)throw Error('Compiled kernel witness does not replay.');
    return {...plan,cost,encoded};
  };
  const answer=solve();if(answer.cost!==nativeAnswer.cost)throw Error('Compiled minimum disagrees with the native exact solve.');
  const {wat,mlir}=emitted;
  return {solve,serial:++kernelSerial,artifact:{activeRows,removedRows,rowAnalysis,familyProof,coordinate,value,states,target,costs,plans,labels,wat,mlir,projected:source.columns.map(cs=>cs.map(bits=>activeRows.map(row=>bits[row])))},metrics:{labels_per_rack:labels.length,compiler:emitted.compiler,projection_mode:'derived from Ergodis compiled outputs',retained_rows:activeRows,removed_rows:removedRows,projected_bits:activeRows.length,frontier_entries:states,transitions,data_bytes:bytes.length,wasm_bytes:moduleBytes.length,compile_ms:performance.now()-started,query_family:familyProof,cost:answer.cost},answer};
}
function renderKernelArtifact() {
  if(!preparedKernel)return;
  const {artifact:originalArtifact}=preparedKernel,query=reuseTarget||data.source.target,answer=preparedKernel.solve(query);
  const key=originalArtifact.activeRows.reduce((mask,row,i)=>mask|(query[row]<<i),0),a={...originalArtifact,target:key};
  document.querySelectorAll('[data-kernel-layer]').forEach(b=>b.setAttribute('aria-pressed',String(b.dataset.kernelLayer===kernelLayer)));
  const decode=encoded=>Array.from({length:data.source.racks},(_,rack)=>data.source.labels[(encoded>>(4*rack))&15].values.map((v,k)=>v?data.source.kinds[k].key:'').filter(Boolean).join('+')||'—').join(' / ');
  if(kernelLayer==='program') {
    $('kernel-artifact').innerHTML=`<h4 class="kernel-execution-title">Two table loads → an exact repair</h4><div class="kernel-program"><div><span>Lost bits · source order</span><code>${a.activeRows.map(i=>query[i]).join('')}</code></div><span class="program-arrow" aria-hidden="true">→</span><div><span>Pack a query key</span><code>${a.target}</code></div><span class="program-arrow" aria-hidden="true">→</span><div><span>Read cost + plan</span><strong>cost[${a.target}] = ${answer.cost}</strong><small>No search at runtime</small></div><span class="program-arrow" aria-hidden="true">→</span><div class="kernel-answer"><span>Exact repair</span><strong>${answer.cost} reads</strong><p>${answer.reads.map(r=>`${data.source.kinds[r.kind].key} on rack ${r.rack+1}`).join('<br>')||'No shards needed'}</p></div></div><details class="kernel-code"><summary>Inspect lookup code and witness decoding</summary><p>Two WebAssembly loads return the cost and encoded plan. Source binding, decoding and original-witness replay happen outside those loads.</p><code>plan[${a.target}] = 0x${a.plans[a.target].toString(16)}</code><pre tabindex="0">cost = load_u32(cost_table + 4 × target_key)
plan = load_u32(plan_table + 4 × target_key)
return decode_original_fragments(plan)</pre></details>`;
  } else if(kernelLayer==='projection') {
    $('kernel-artifact').innerHTML=`<p>The admitted shortcut removes ${escape(data.source.kinds[a.coordinate].key)} reads. The compiler inspects every remaining rack label’s contribution and automatically drops ${a.removedRows.length} coordinates that are always zero. Retained source rows: ${a.activeRows.join(', ')}.</p><div class="table-scroll" tabindex="0"><table><thead><tr><th>Source fragment</th><th>Projected 9-bit contribution</th><th>Packed XOR mask</th></tr></thead><tbody>${a.projected.flatMap((cs,rack)=>cs.map((bits,kind)=>({bits,kind})).filter(({kind})=>a.labels.some(l=>l.values[kind])).map(({bits,kind})=>`<tr><th>Rack ${rack+1} · ${data.source.kinds[kind].key}</th><td><code>${bits.join('')}</code></td><td>${bits.reduce((m,b,i)=>m|(b<<i),0)}</td></tr>`)).join('')}</tbody></table></div><p>Allowed rack labels: ${a.labels.map(l=>l.values.map((v,k)=>v?data.source.kinds[k].key:'').filter(Boolean).join('+')||'none').join(', ')}.</p>`;
  } else if(kernelLayer==='frontier') {
    const indices=[0,...Array.from({length:7},(_,i)=>a.target-3+i)].filter((x,i,xs)=>x>=0&&x<a.states&&xs.indexOf(x)===i);
    $('kernel-artifact').innerHTML=`<p>Compilation combines all four racks using minimum-cost XOR composition. For each reachable target, it retains a cheapest original-fragment witness. The highlighted row answers this source’s query.</p><pre tabindex="0">next[state XOR fragment_mask] =
  min(next[state XOR fragment_mask], cost[state] + read_cost)</pre><div class="table-scroll" tabindex="0"><table><thead><tr><th>Key</th><th>Exact minimum reads</th><th>Witness by rack: 1 / 2 / 3 / 4</th></tr></thead><tbody>${indices.map(i=>`<tr ${i===a.target?'class="target-row"':''}><th>${i}${i===a.target?' · queried target':''}</th><td>${a.costs[i]===0xffffffff?'unreachable':a.costs[i]}</td><td>${a.costs[i]===0xffffffff?'—':escape(decode(a.plans[i]))}</td></tr>`).join('')}</tbody></table></div><p>512 allocated entries; ${[...a.costs].filter(c=>c!==0xffffffff).length} reachable. The native admission covers the original target. The private complete-family checker validates reuse for all 256 eight-bit targets on this source.</p>`;
  } else if(kernelLayer==='mlir') {
    $('kernel-artifact').innerHTML='<p>Ergodis’s private Rust compilation adapter emits the same exact tables as native MLIR. This lowering prototype is separate from the public Rust core.</p><pre id="kernel-mlir" tabindex="0"></pre>';$('kernel-mlir').textContent=a.mlir;
  } else {
    $('kernel-artifact').innerHTML='<p>WebAssembly text corresponding to the emitted binary. The data segment contains the actual minimum-cost and witness tables. Ergodis’s private Rust compilation adapter emits this binary directly from its retained CompositionTable.</p><pre id="kernel-wat" tabindex="0"></pre>';
    $('kernel-wat').textContent=a.wat;
  }
}
function stopProposalReplay() {clearTimeout(proposalTimer);proposalTimer=null;}
async function replayProposals() {
  if(busy||!workContext?.normalization)return;busy=true;$('discovery-replay').disabled=true;stopProposalReplay();
  delete document.documentElement.dataset.proposalsReplayed;$('proposal-trail').innerHTML='';revealedProposals=1;fillPiles();
  const append=result=>{const c=data.cases.find(c=>c.id===result.id),node=document.createElement('div');node.className=result.outcome==='Admitted'?'proposal-accepted':'proposal-invalid';node.textContent=`Skip ${data.source.kinds[c.kind].key} → checked → ${result.outcome==='Admitted'?'retained':`discarded: a ${result.counter.reads.length}-read repair is lost`}`;$('proposal-trail').append(node);};
  try {
    const context=workContext,seen=new Set([context.normalization.parameters.coordinate]),queue=[{point:[2],origin:'seed'}];
    if(context.trace.decisions.length>1){for(const result of context.trace.decisions){append(result);}revealedProposals=raceResults.length;fillPiles();}
    else {
      append(context.normalization);
      while(queue.length&&seen.size<4) {
        const item=queue.shift();if(seen.has(item.point[0]))continue;seen.add(item.point[0]);
        const result=await checkProposal(item);revealedProposals=raceResults.length;fillPiles();showDiscovery(result);append(result);
        const begin=performance.now(),proposed=JSON.parse(context.core.proposeEvolutionJson(JSON.stringify({bounds:[3],observations:context.trace.observations,beam:3})));
        context.trace.stages.proposal_ms+=performance.now()-begin;context.trace.proposals.push({after:item.point,...proposed});
        for(const point of proposed.proposals)if(!seen.has(point[0])&&!queue.some(q=>q.point[0]===point[0]))queue.push({point,origin:'evolve',parent:result.check.snapshot.candidate});
      }
      if(seen.size!==4)throw Error('Proposal family remains incomplete.');
    }
    $('proposal-status').textContent='Finished: 1 retained; 3 invalid proposals discarded. Compile the retained facts next.';
    $('compile-stage').hidden=false;$('compile-run').disabled=false;document.documentElement.dataset.proposalsReplayed='true';
  }catch(error){$('proposal-status').textContent=`Checks unconfirmed: ${error.message}. Compilation stays unavailable.`;}
  finally{busy=false;$('discovery-replay').disabled=false;}
}
async function selectReuseTarget(value) {
  if(busy||!preparedKernel)return;
  const mask=value==='original'?null:Number(value);reuseTarget=mask===null?null:data.source.target.map((_,row)=>row<8?(mask>>row)&1:0);
  document.querySelectorAll('[data-reuse-target]').forEach(b=>b.setAttribute('aria-pressed',String(b.dataset.reuseTarget===value)));
  $('reuse-query').textContent=`Lost bits (source order): ${(reuseTarget||data.source.target).slice(0,8).join('')} · same kernel #${preparedKernel?.serial||'preparing'}.`;
  await runPrepared();
}
async function directRuntimeKernel() {
  const {compileComposition}=await import('/ergodis/shortcut-alt-assets/compiler-client.js'),source=data.source;
  const input={schema:'labelled-composition.v1',field:{kind:'prime',order:2},
    inner:{rows:4,cols:1,entries:source.labels.map(label=>({label:label.values,cost:label.cost}))},
    outer_blocks:source.columns.map(columns=>({rows:source.target.length,cols:4,data:source.target.flatMap((_,row)=>columns.map(bits=>bits[row]))}))};
  const result=await compileComposition(input,{zeroRows:Array.from({length:source.racks},(_,rack)=>8+rack),onProgress:text=>{$('precompute-status').textContent=text;}});
  const {emitted}=result,instance=await WebAssembly.instantiate(await WebAssembly.compile(new Uint8Array(emitted.wasm))),boundSource=JSON.stringify(source);
  const solve=query=>{
    if(JSON.stringify(data.source)!==boundSource||query.length!==source.target.length||query.some((bit,row)=>!Number.isInteger(bit)||bit<0||bit>1||(row>=8&&bit!==0)))throw Error('Runtime query has no matching source-family proof.');
    const key=emitted.active_rows.reduce((key,row,bit)=>key|(query[row]<<bit),0),cost=instance.exports.cost(key)>>>0,encoded=instance.exports.plan(key)>>>0;
    const choices=Array.from({length:source.racks},(_,rack)=>source.labels[(encoded>>>(4*rack))&15].values),answer=replayChoices(choices,query);
    if(!answer.repairs||answer.cost!==cost)throw Error('Runtime kernel witness fails original-source replay.');
    return {...answer,encoded};
  };
  return {serial:++kernelSerial,solve,artifact:{coordinate:result.status.projection.certificate.witnesses[0].coordinate},preparation:result.status};
}
async function precomputeRuntime() {
  if(runtimePreparing)return;runtimePreparing=true;$('precompute-run').disabled=true;$('precompute-status').setAttribute('aria-busy','true');
  try {
  const kernel=preparedKernel||await directRuntimeKernel();
  const started=performance.now(),costs=new Uint8Array(256),plans=new Uint16Array(256);
  for(let mask=0;mask<256;mask++) {
    const query=data.source.target.map((_,row)=>row<8?(mask>>row)&1:0),answer=kernel.solve(query);
    if(answer.cost>254||answer.encoded>65535)throw Error('Recovery table entry exceeds its packed format.');
    costs[mask]=answer.cost;plans[mask]=answer.encoded;
  }
  runtimeRecovery={kernel,source:JSON.stringify(data.source),costs,plans,kernel_serial:kernel.serial,bytes:costs.byteLength+plans.byteLength,ms:performance.now()-started};
  $('runtime-map').innerHTML=Array.from({length:256},(_,mask)=>`<button type="button" data-runtime-target="${mask}" aria-label="Target ${mask.toString(2).padStart(8,'0').split('').reverse().join('')}: exact ${costs[mask]}-read plan">${costs[mask]}</button>`).join('');
  $('runtime-map').querySelectorAll('[data-runtime-target]').forEach(b=>b.addEventListener('click',()=>lookupRuntime(Number(b.dataset.runtimeTarget))));
  $('runtime-table').hidden=false;$('precompute-status').textContent=`256 exact recovery plans · ${runtimeRecovery.bytes} bytes of cost + witness data · ${runtimeRecovery.ms.toFixed(2)} ms to populate from kernel #${kernel.serial}. Click a cell for direct lookup.`;
  const record={kernel_serial:runtimeRecovery.kernel_serial,targets:256,data_bytes:runtimeRecovery.bytes,precompute_ms:runtimeRecovery.ms};
  if(preparation){preparation.runtime_table=record;$('race-records').textContent=JSON.stringify(preparation,null,2);}else $('runtime-records').textContent=JSON.stringify({runtime_table:record,compilation:kernel.preparation},null,2);
  lookupRuntime(63);document.documentElement.dataset.runtimeReady='true';
  void import('/ergodis/shortcut-alt-assets/scale.js').then(module=>module.mountScaleDemo(data.source));
  }catch(error){$('precompute-status').textContent=`Precomputation unconfirmed: ${error.message}.`;}
  finally{runtimePreparing=false;$('precompute-run').disabled=false;$('precompute-status').setAttribute('aria-busy','false');}
}
function lookupRuntime(mask) {
  if(!runtimeRecovery||runtimeRecovery.kernel_serial!==runtimeRecovery.kernel.serial||runtimeRecovery.source!==JSON.stringify(data.source)||!Number.isInteger(mask)||mask<0||mask>255)throw Error('Runtime table has no matching live source-bound kernel.');
  const started=performance.now(),cost=runtimeRecovery.costs[mask],encoded=runtimeRecovery.plans[mask],lookupMs=performance.now()-started;
  const target=data.source.target.map((_,row)=>row<8?(mask>>row)&1:0),choices=Array.from({length:data.source.racks},(_,rack)=>data.source.labels[(encoded>>(4*rack))&15].values),answer=replayChoices(choices,target);
  if(!answer.repairs||answer.cost!==cost)throw Error('Runtime plan does not replay against the original source.');
  $('runtime-map').querySelectorAll('[data-runtime-target]').forEach(b=>b.setAttribute('aria-pressed',String(Number(b.dataset.runtimeTarget)===mask)));
  $('runtime-answer').textContent=`Target ${target.slice(0,8).join('')} → exact ${cost}-read plan: ${answer.reads.map(r=>`${data.source.kinds[r.kind].key} on rack ${r.rack+1}`).join(' + ')||'no reads'}. Two indexed loads; no search or recompilation. Lookup ${lookupMs.toFixed(3)} ms; decoding and replay are additional work.`;
  renderGrid(answer,runtimeRecovery.kernel.artifact.coordinate);$('witness-summary').hidden=true;
}
async function runPrepared() {
  if(busy||!preparedKernel)return;stopProposalReplay();stopShrink();busy=true;
  $('race-run').disabled=true;
  try {
    const model=await import('/ergodis/core/shortcut-model.js');
    const query=reuseTarget||data.source.target,request=model.compositionRequest();request.target.data=query;
    const began=performance.now(),answer=preparedKernel.solve(query),kernelMs=performance.now()-began;
    const start=performance.now(),native=(await bounded(preparedComposer.compose(request))).result,naiveMs=performance.now()-start;
    if(native.cost!==answer.cost||!replayChoices(native.local_labels.map(x=>x.data),query).repairs)throw Error('Ready-kernel comparison lacks original replay.');
    $('race-baseline').textContent=`Naive search · ${naiveMs.toFixed(3)} ms · Ergodis Rust · ${native.cost} reads`;
    $('race-evolved').textContent=`Prepared lookup + replay · ${kernelMs.toFixed(3)} ms · ${answer.cost} reads`;
    const max=Math.max(naiveMs,kernelMs,.001);$('baseline-bar').style.width=`${naiveMs/max*100}%`;$('evolved-bar').style.width=`${kernelMs/max*100}%`;
    $('race-status').textContent=`Same exact optimum: ${answer.cost} reads. Reused kernel #${preparedKernel.serial}.`;
    $('race-cost').textContent=`Paid beforehand: ${preparation.total_ms.toFixed(1)} ms. Times above compare a prepared lookup with an unprepared Ergodis Rust solve, excluding preparation.`;
    preparation.last_run={kernel_serial:preparedKernel.serial,target:query,kernel_ms:kernelMs,naive_ms:naiveMs,source_candidate_plans:data.plans,native_control_cost:native.cost,cost:answer.cost};
    $('race-records').textContent=JSON.stringify(preparation,null,2);
    if(phase===2){showDiscovery(raceResults.find(r=>r.outcome==='Admitted'));renderGrid(answer,preparedKernel.artifact.coordinate);$('witness-title').textContent=`Kernel #${preparedKernel.serial}: optimal recovery for this target`;$('witness-cost').textContent=`${answer.cost} reads`;$('witness-description').textContent=answer.reads.map(r=>`${data.source.kinds[r.kind].key} on rack ${r.rack+1}`).join(' + ')+'. XOR matches the selected target; unrelated bits cancel.';}
    renderKernelArtifact();
    $('more-failures').hidden=false;$('precompute-stage').hidden=false;$('precompute-run').disabled=false;document.documentElement.dataset.kernelRun='true';
  } catch(error){$('race-status').textContent=`Prepared run unconfirmed: ${error.message}.`;}
  finally{busy=false;$('race-run').disabled=!preparedKernel;}
}
async function engineContext() {
  if(workContext)return workContext;
  const start=performance.now();
  const [{CampaignSessionClient},{RepairClient},model,core]=await Promise.all([import('/ergodis/core/session-client.js'),import('/ergodis/core/repair-model.js'),import('/ergodis/core/shortcut-model.js'),import('/ergodis/core/pkg/ergodis_wasm.js')]);
  await core.default();
  const source={racks:model.RACKS,kinds:model.KINDS,labels:model.LABELS,columns:Array.from({length:model.RACKS},(_,r)=>model.KINDS.map((_,k)=>model.fragment(r,k))),target:[...model.LOST_BLOCK,0,0,0,0,0]};
  if(JSON.stringify(source)!==JSON.stringify(data.source))throw Error('Engine source differs from the illustration.');
  const sessions=new CampaignSessionClient(),composer=new RepairClient();preparedClients=[sessions,composer];
  await sessions.ready();const full=(await bounded(composer.compose(model.compositionRequest()))).result;
  if(full.cost!==data.optimum.cost||!model.replay(full.local_labels.map(x=>x.data)).repairs)throw Error('Original source validation failed.');
  const digest=async value=>Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',new TextEncoder().encode(value))));
  const generator=await digest(await (await fetch('/ergodis/shortcut-alt-assets/app.js')).text()),runId=await digest(crypto.randomUUID());
  workContext={sessions,composer,model,core,full,generator,runId,setup_ms:performance.now()-start,trace:{stages:{check_ms:0,proposal_ms:0,solve_ms:0},observations:[],proposals:[],decisions:[]}};
  return workContext;
}
async function checkProposal({point,origin,parent}) {
  const context=await engineContext(),kind=point[0],c=data.cases.find(c=>c.kind===kind),key=data.source.kinds[kind].key;
  $('proposal-status').textContent=`${origin==='structure'?'Source structure identifies':origin==='seed'?'Starting proposal':'Ergodis proposes'} skip ${key}. Checking…`;
  const spec=context.model.campaignSpec(kind);
  if(origin==='structure')spec.initial_candidate.parameter_origin={kind:'Generated',parents:[],generator:context.generator,run:context.runId};
  if(origin==='evolve')spec.initial_candidate.parameter_origin={kind:'Evolved',parents:[parent],generator:context.generator,run:context.runId};
  const campaign=`shortcut-stage-${crypto.randomUUID()}`;await context.sessions.create(campaign,spec);
  const started=performance.now(),check=(await bounded(context.sessions.apply(campaign,{command:'Check',budget:context.model.CHECK_BUDGET}))).response.transition;
  context.trace.stages.check_ms+=performance.now()-started;
  if(check.outcome!==c.outcome)throw Error('Native check disagrees with the full-source reference.');
  let counter=null,plan=null;
  if(check.outcome==='Admitted')plan=replayChoices(context.full.local_labels.map(x=>x.data));
  else {
    const choices=check.snapshot.refutation.choices.map(i=>context.model.LABELS[i].values);counter=replayChoices(choices);
    if(!counter.repairs||!choices.some(x=>x[kind]))throw Error('Refuting repair fails original-source replay.');
  }
  const score=check.outcome==='Admitted'?data.plans-c.candidatePlans:-1000000;
  const result={id:c.id,campaign,origin,outcome:check.outcome,score,plan,counter,check,parameters:spec.initial_candidate.parameters,parameter_origin:spec.initial_candidate.parameter_origin};
  raceResults.push(result);context.trace.decisions.push(result);context.trace.observations.push({point,score});fillPiles();return result;
}
async function compileStage() {
  if(busy||preparedKernel||!document.documentElement.dataset.proposalsReplayed)return;busy=true;$('compile-run').disabled=true;$('compile-run').textContent='Compiling…';$('kernel-status').setAttribute('aria-busy','true');$('kernel-status').textContent='Compiling retained facts to WebAssembly and native MLIR…';
  try {
    const context=workContext,start=performance.now();
    const execution=(await bounded(context.sessions.apply(context.normalization.campaign,{command:'Execute'}))).response.transition.snapshot.result;
    context.trace.stages.solve_ms+=performance.now()-start;
    if(execution.coverage!=='CompleteFiniteProblem'||execution.cost!==context.full.cost||!replayChoices(execution.local_labels).repairs)throw Error('Admitted native execution lacks exact original coverage.');
    const compiled=await compileShortcutKernel(data.source,execution,context.normalization);
    preparedKernel=compiled;preparedComposer=context.composer;
    preparation={total_ms:context.setup_ms+context.trace.stages.check_ms+context.trace.stages.proposal_ms+context.trace.stages.solve_ms+compiled.metrics.compile_ms,query_family:compiled.artifact.familyProof,compilation:compiled.metrics,projection_analysis:compiled.artifact.rowAnalysis,discovery:context.trace};
    $('kernel-status').textContent=`Ready · exact ${compiled.answer.cost}-read repair.`;
    $('kernel-inspector').hidden=false;$('kernel-backends').hidden=false;$('kernel-fields').textContent=JSON.stringify(compiled.metrics,null,2);$('race-records').textContent=JSON.stringify(preparation,null,2);renderKernelArtifact();
    $('reuse-stage').hidden=false;$('race-run').disabled=false;
    document.documentElement.dataset.kernelReady='true';document.documentElement.dataset.raceComplete='true';
  } catch(error){$('kernel-status').textContent=`Compilation unconfirmed: ${error.message}. Reuse remains unavailable.`;}
  finally{busy=false;$('kernel-status').setAttribute('aria-busy','false');$('compile-run').disabled=Boolean(preparedKernel);$('compile-run').textContent=preparedKernel?'Compiled ✓':'Compile recovery kernel';}
}
function resetWorkflow() {
  stopShrink();stopProposalReplay();for(const c of preparedClients)c.close();preparedClients=[];workContext=null;normalizationArtifact=null;preparedKernel=null;runtimeRecovery=null;raceResults=[];revealedProposals=0;fillPiles();renderRepresentation();
  for(const id of ['proposal-stage','compile-stage','reuse-stage','additional-failures','more-failures','precompute-stage','scale-section','kernel-inspector','kernel-backends','runtime-table'])$(id).hidden=true;
  for(const key of ['shrinkComplete','proposalsReplayed','kernelReady','kernelRun','runtimeReady','raceComplete'])delete document.documentElement.dataset[key];
  $('compile-run').textContent='Compile recovery kernel';$('shrink-run').disabled=false;$('shrink-status').textContent='Start with structural shrinking; each later action appears when its prerequisite finishes.';
}
function renderLive(record,earlier=false) {
  const {outcome,full,restricted,execution,counter}=record;
  const accepted=outcome==='Admitted';
  $('live-status').textContent=`${earlier?'Earlier check in this tab':'Live Ergodis check completed'}: ${outcome.toLowerCase()}. ${accepted?'The admitted shortcut was executed.':'The campaign did not execute a refuted shortcut.'}`;
  const detail=accepted?`With the admitted shortcut, the campaign returned ${execution.cost} reads with complete coverage of the original finite problem. Its fragment choices replay against the original source.`:`The checker returned a ${counter.reads.length}-read repair containing a fragment the shortcut would skip. Its XOR replays against the original source. The original optimum is ${full.cost}; solving with the shortcut imposed without a check gives ${restricted.cost}.`;
  const metrics=accepted?`<div><b>${number(full.transitions_examined)}</b>original solve transitions</div><div><b>${number(execution.transitions)}</b>admitted solve transitions</div>`:`<div><b>${full.cost}</b>original minimum reads</div><div><b>${restricted.cost}</b>minimum reads with unchecked shortcut</div>`;
  $('live-result').innerHTML=`<div class="live-answer"><h3>${accepted?'Admitted. Same exact answer.':'Refuted. A lost repair is shown.'}</h3><p>${escape(detail)}</p><div class="live-metrics">${metrics}</div></div>`;
  if(!accepted&&phase===4) {
    renderGrid(counter,selected.kind);
    $('witness-title').textContent='The repair returned by the checker';
    $('witness-cost').textContent=`${counter.reads.length} reads · blocked by shortcut`;
    $('witness-description').textContent=counter.reads.map(({rack,kind})=>`${data.source.kinds[kind].key} on rack ${rack+1}`).join(' + ')+'. This is the actual refuting repair; it need not be the cheapest repair.';
    $('witness-rule').textContent=`The shortcut skips ${data.source.kinds[selected.kind].key} and blocks this repair.`;
    $('replay-table').innerHTML=table(counter);
  }
  $('live-result').hidden=false;$('receipt').hidden=false;
  $('receipt-json').textContent=JSON.stringify(record,null,2);
}
function closeClients() {for(const client of clients)client.close();clients=[];}
window.addEventListener('pagehide',()=>{stopScan();stopShrink();stopProposalReplay();closeClients();for(const c of preparedClients)c.close();preparedKernel=null;});
async function bounded(promise) {
  let timer;
  try {return await Promise.race([promise,new Promise((_,reject)=>{timer=setTimeout(()=>reject(Error('Engine operation exceeded 30 seconds; workers closed.')),30000);})]);}
  finally {clearTimeout(timer);}
}
async function run() {
  if(busy)return;busy=true;
  const c=selected;
  for(const b of document.querySelectorAll('button'))b.disabled=true;
  $('live-result').hidden=true;$('receipt').hidden=true;$('live-status').textContent='Loading the Rust WebAssembly engine…';
  try {
    const [{CampaignSessionClient},{RepairClient},model]=await Promise.all([import('/ergodis/core/session-client.js'),import('/ergodis/core/repair-model.js'),import('/ergodis/core/shortcut-model.js')]);
    const observed={racks:model.RACKS,kinds:model.KINDS,labels:model.LABELS,columns:Array.from({length:model.RACKS},(_,r)=>model.KINDS.map((_,k)=>model.fragment(r,k))),target:[...model.LOST_BLOCK,0,0,0,0,0]};
    if(JSON.stringify(observed)!==JSON.stringify(data.source))throw Error('The engine source differs from the illustration; rebuild the reference.');
    const sessions=new CampaignSessionClient(),composer=new RepairClient();clients=[sessions,composer];
    await sessions.ready();
    const full=(await bounded(composer.compose(model.compositionRequest()))).result;
    if(full.cost!==data.optimum.cost||!model.replay(full.local_labels.map(x=>x.data)).repairs)throw Error('Original optimum does not agree with source replay.');
    // This deliberately unchecked comparison shows what blindly imposing the shortcut would do.
    const restricted=(await bounded(composer.compose(model.compositionRequest(label=>!label.values[c.kind])))).result;
    if(restricted.cost!==c.best.cost||!model.replay(restricted.local_labels.map(x=>x.data)).repairs)throw Error('Shortcut comparison does not replay.');
    const id=`shortcut-alt-${c.id}-${crypto.randomUUID()}`;
    await sessions.create(id,model.campaignSpec(c.kind));
    $('live-status').textContent=`Checking the shortcut against all ${number(data.plans)} assignments…`;
    const check=(await sessions.apply(id,{command:'Check',budget:model.CHECK_BUDGET})).response.transition;
    let execution=null,counter=null;
    if(check.outcome==='Admitted') {
      if(c.outcome!=='Admitted')throw Error('Admission disagrees with the complete reference.');
      $('live-status').textContent='Shortcut admitted. Executing the smaller campaign solve…';
      execution=(await sessions.apply(id,{command:'Execute'})).response.transition.snapshot.result;
      if(execution.coverage!=='CompleteFiniteProblem'||execution.cost!==full.cost||!model.replay(execution.local_labels).repairs)throw Error('Admitted execution lacks matching coverage, cost or replay.');
    } else if(check.outcome==='Refuted') {
      if(c.outcome!=='Refuted')throw Error('Refutation disagrees with the complete reference.');
      const choices=check.snapshot.refutation.choices.map(i=>model.LABELS[i].values);
      counter=model.replay(choices);
      if(!counter.repairs||!choices.some(x=>x[c.kind]))throw Error('Refuting repair does not replay or violates no shortcut.');
    } else throw Error(`The checker did not establish admission or refutation: ${check.outcome}.`);
    const record={outcome:check.outcome,full,restricted,check,execution,counter};
    records.set(c.id,record);renderLive(record);document.documentElement.dataset.lastCheck=c.id;
  } catch(error) {$('live-status').textContent=`Live check unconfirmed: ${error.message}. The reference above remains available.`;}
  finally {closeClients();busy=false;for(const b of document.querySelectorAll('button'))b.disabled=false;$('race-run').disabled=!preparedKernel;$('shrink-run').disabled=false;if(location.hash.slice(1)!==selected.id){selected=data.cases.find(c=>c.id===location.hash.slice(1))||selected;render();}}
}
try {
  const response=await fetch('/ergodis/shortcut-alt-assets/data.json');if(!response.ok)throw Error(`HTTP ${response.status}`);
  data=await response.json();
  function locationCase() {const id=location.hash.slice(1),c=data.cases.find(c=>c.id===id),step=phaseAnchors.indexOf(id);selected=c||selected||data.cases[0];phase=c?4:id==='check-shortcuts'?4:step>=0?step:0;render();}
  document.querySelectorAll('[data-case]').forEach(b=>b.addEventListener('click',()=>{selected=data.cases.find(c=>c.id===b.dataset.case);history.replaceState(null,'',`#${selected.id}`);render();}));
  window.addEventListener('hashchange',()=>{if(!busy)locationCase();});
  document.querySelectorAll('[data-phase]').forEach(b=>b.addEventListener('click',()=>{phase=Number(b.dataset.phase);history.replaceState(null,'',`#${phaseAnchors[phase]}`);renderScene();}));
  $('scan-run').addEventListener('click',()=>{if(scanning){stopScan();$('scan-status').textContent+=' Paused.';return;}scanCount=0;scanning=true;$('scan-status').setAttribute('aria-busy','true');$('scan-run').textContent='Pause scan';scanFrame();});
  document.querySelector('a[href="#manual-shortcuts"]').addEventListener('click',event=>{event.preventDefault();phase=4;history.replaceState(null,'','#manual-shortcuts');render();});
  $('more-failures').addEventListener('click',()=>{$('additional-failures').hidden=false;$('more-failures').hidden=true;});

  for(const id of ['shrink-run','discovery-replay','compile-run','race-run','more-failures','rediscover'])$(id).addEventListener('click',event=>{if(phase===2)scrollAction(event.currentTarget);});
  document.querySelectorAll('[data-kernel-layer],[data-reuse-target]').forEach(button=>button.addEventListener('click',event=>{if(phase===2)scrollAction(event.currentTarget);}));
  $('shrink-run').addEventListener('click',replayShrink);$('discovery-replay').addEventListener('click',replayProposals);$('precompute-run').addEventListener('click',precomputeRuntime);
  document.querySelectorAll('[data-reuse-target]').forEach(b=>b.addEventListener('click',()=>{void selectReuseTarget(b.dataset.reuseTarget);}));
  document.querySelectorAll('[data-kernel-layer]').forEach(b=>b.addEventListener('click',()=>{kernelLayer=b.dataset.kernelLayer;renderKernelArtifact();}));
  $('race-run').addEventListener('click',runPrepared);$('rediscover').addEventListener('click',resetWorkflow);$('compile-run').addEventListener('click',compileStage);$('run').addEventListener('click',run);locationCase();document.documentElement.dataset.ready='true';$('shrink-run').disabled=false;renderRepresentation();
} catch(error) {$('run').disabled=true;$('live-status').textContent=`Interactive reference unavailable: ${error.message}. The safe example and original page remain readable.`;}
