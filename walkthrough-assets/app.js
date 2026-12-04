const $ = id => document.getElementById(id);
const escape = x => String(x).replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
const display = x => typeof x === 'string' ? x : JSON.stringify(x);
let families, family, step = 0, irView = 'output', kernelView = 'program';
let compiledKernel, kernelPromise, kernelError, kernelProgress='';
let codeArtifacts, artifactPromise, artifactError, repairSource='repair-0';
const verification=new Map();
const benchmarkTargets={composition:['/ergodis/shortcut-alt','The live recovery comparison measures prepared lookup plus original-witness replay against fresh Rust solves on its own recovery source. This four-leaf tower illustrates the retained-table mechanism.'],repair:['/ergodis/core/index.html#matched-solvers','The 100,000-request comparison pays construction, solving and witness extraction. Prepared count throughput below measures a different operation.'],css:['/ergodis/code-distance','This BB72 example is distinct from the overview’s graph-code lift-50,000 comparison; they are not the same input or kernel.'],rules:['/ergodis/core/index.html#matched-solvers','The affected-DAG row is the matching reachability family. Transitive-closure and triangle rows compute different relations.']};
function selectedArtifact(){return family.id==='repair'?repairSource:family.id==='css'?'css-0':'rules-100';}
function configureCodeViews(){
  const tower=family.id==='composition',css=family.id==='css';
  for(const b of document.querySelectorAll('[data-kernel-view]')){
    b.textContent=({program:'Execution',projection:'Source',table:tower?'Cost + witness table':'Retained state',rust:css?'Rust search':'Simplified Rust',baseline:'General Rust',mlir:'MLIR',wat:'WebAssembly',checks:'Checks'})[b.dataset.kernelView];
    b.hidden=['projection','table','baseline'].includes(b.dataset.kernelView);
    if(b.dataset.kernelView==='program')b.textContent='Computation';
  }
  if(tower&&kernelView==='baseline')kernelView='rust';
  $('kernel-check-status').hidden=tower;
  $('kernel-check-status').textContent=verification.get(selectedArtifact())?.text||'Checking emitted WebAssembly…';
  $('kernel-retry').hidden=tower||!(artifactError||verification.get(selectedArtifact())?.failed);
}

const svg = (body, label) => `<svg viewBox="0 0 620 230" role="img" aria-label="${escape(label)}">${body}</svg>`;
const box = (x,y,w,h,text,active=false) => `<rect class="node ${active?'active':''}" x="${x}" y="${y}" width="${w}" height="${h}" rx="6"/><text x="${x+w/2}" y="${y+h/2+5}" text-anchor="middle">${escape(text)}</text>`;
const text = (x,y,value,cls='label') => `<text class="${cls}" x="${x}" y="${y}">${escape(value)}</text>`;
const wire = (x,y,a,b,active=false) => `<path class="wire ${active?'flow':''}" d="M${x},${y} L${a},${b}"/>`;
function diagram(f,s) {
  let body='',caption='';
  if(f.id==='composition') {
    if(s===0 || s===4) {
      const coeff=s===4 ? [[1,0],[0,1],[1,0],[0,1]] : [[1,0],[0,1],['?','?'],['?','?']];
      body=text(30,24,s===4?'Original coefficient witness':'Prescribed target → choose helpers');
      coeff.forEach((r,i)=> {body+=text(30,66+i*43,`coordinate ${i}`)+box(180,43+i*43,56,34,r[0],i>=2)+box(244,43+i*43,56,34,r[1],i>=2)+text(340,66+i*43,i<2?'target basis':s===4?'helper selected':'free binary rows');});
      caption='Two demand columns. One nonzero helper row is charged once, even if it serves both columns.';
    } else if(s===1) {
      body=text(26,24,'Different labels remain different states');
      const table=f.stages[1].table.rows;
      table.slice(0,4).forEach((r,i)=> {body+=box(26,42+i*42,145,32,JSON.stringify(r[0]),i===0)+wire(172,58+i*42,210,58+i*42)+box(210,42+i*42,120,32,`cost ${r[1]}`)+box(354,42+i*42,150,32,`target ${r[2]}`,i===0);});
      caption='4 of 16 base labels shown. The representation panel includes the complete label-conditioned cost table.';
    } else {
      const positions=[[310,38],[155,107],[465,107],[70,182],[225,182],[390,182],[545,182]];
      [[0,1],[0,2],[1,3],[1,4],[2,5],[2,6]].forEach(([a,b])=>body+=wire(...positions[a],...positions[b],a===0&&b===1||a===1&&b===3));
      positions.forEach(([x,y],i)=>body+=box(x-48,y-17,96,34,`[0,0] · ${[2,2,0,2,0,0,0][i]}`,i===0||i===1||i===3));
      caption='Selected zero-label witness: root → two composed blocks → four leaf blocks. Each parent adds its children’s costs: 2 + 0 = 2. The highlighted path carries that same cost, not three separate charges.';
    }
  } else if(f.id==='repair') {
    if(s===2 || s===3) {
      body=text(28,25,'Compiled threshold = 1');
      [0,2,4].forEach((extra,i)=>{body+=text(28,77+i*48,`extra ${extra}`)+box(135,52+i*48,125,34,'clamp at 1',true)+wire(261,69+i*48,335,69+i*48)+box(335,52+i*48,180,34,'1 repaired');});
      caption='Extra global parity capacity does not change this source’s data-domain bottleneck.';
    } else {
      const caps=f.stages[0].fields[0][1], loads=f.stages[4].fields[2][1];
      const max=Math.max(...caps);body=text(25,20,s===4?'Source resource loads vs capacity':'Nine source-domain capacities');
      caps.forEach((c,i)=> {const x=28+i*63;const h=c/max*138;body+=`<rect x="${x}" y="${184-h}" width="39" height="${h}" fill="var(--eg-border-2)"/>`;if(s===4) body+=`<rect x="${x+8}" y="${184-loads[i]/max*138}" width="23" height="${loads[i]/max*138}" fill="var(--eg-accent)"/>`;body+=text(x+8,207,i<6?`D${i}`:['LP','G0','G1'][i-6])+text(x+7,174-h,c);});
      caption=s===4?'Blue: actual load. Gray: capacity. Request 2 is repaired through G1; all nine constraints hold.':'D0–D5 are data domains; LP is local parity; G0 and G1 are global parity domains.';
    }
  } else if(f.id==='css') {
    const selected=new Set(f.stages[4].fields[0][1]);
    body=text(20,22,'72 original physical coordinates');
    for(let i=0;i<72;i++){const x=22+(i%18)*32,y=38+Math.floor(i/18)*29;body+=`<rect class="node ${selected.has(i)&&s>0?'active':''}" x="${x}" y="${y}" width="24" height="21" rx="3"/>`;if(selected.has(i)&&s>0)body+=`<text x="${x+12}" y="${y+15}" text-anchor="middle" style="font-size:10px">${i}</text>`;}
    body+=wire(95,161,235,185,true)+box(240,166,165,35,'Hz·x = 0',true)+box(423,166,172,35,'Gx·x ≠ 0',true);
    caption=s===0?'The predicate uses the original checks and logical rows; it does not identify zero syndrome with triviality.':'Known weight-six upper support highlighted. This is a diagram of the predicate, not a captured search trajectory.';
  } else {
    const v=f.visual, nodes=v.nodes, pos=new Map(nodes.map((id,i)=>[id,[62+(i%4)*153,38+Math.floor(i/4)*74]]));
    body='<defs><marker id="arrow" viewBox="0 0 10 10" refX="19" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse"><path d="M0 0 L10 5 L0 10" fill="var(--eg-border-2)"/></marker></defs>';
    v.edges.forEach(([p,q])=> {const a=pos.get(p),b=pos.get(q);if(a&&b)body+=`<path class="wire" marker-end="url(#arrow)" d="M${a[0]} ${a[1]} L${b[0]} ${b[1]}"/>`;});
    const affected=new Set(f.stages[4].fields[0][1]);
    nodes.forEach(id=>{const [x,y]=pos.get(id);const active=id===v.vulnerable||(s>=2&&affected.has(id));body+=`<circle class="node ${active?'active':''}" cx="${x}" cy="${y}" r="20"/>`+`<text x="${x}" y="${y+5}" text-anchor="middle">${id}</text>`;});
    caption=`${nodes.length} of 32 packages shown; edges are a sample. Arrows point to dependencies; affected status travels in reverse. Highlight: ${s<2?'vulnerable seed':'reference affected closure'}.`;
  }
  $('diagram').innerHTML=svg(body,caption)+`<p class="caption">${escape(caption)}</p><p class="diagram-hint">Scroll sideways to see the full diagram. The representation panel provides its data as text.</p>`;
}
function table(headers,rows) {
  return `<div class="table-scroll" tabindex="0" role="region" aria-label="Scrollable representation table"><table><thead><tr>${headers.map(h=>`<th scope="col">${escape(h)}</th>`).join('')}</tr></thead><tbody>${rows.map(row=>`<tr>${row.map((x,i)=>i===0?`<th scope="row">${escape(display(x))}</th>`:`<td>${escape(display(x))}</td>`).join('')}</tr>`).join('')}</tbody></table></div>`;
}
function updateHash() { history.replaceState(null,'',`#${family.id}/${step+1}`); }
function selectLocation() {
  const [id,num]=location.hash.slice(1).split('/');
  family=families.find(f=>f.id===id)||families[0];
  const requested=Number(num);
  step=Math.max(0,Math.min(family.stages.length-1,Number.isFinite(requested)?Math.trunc(requested)-1:0));
}
function render() {
  if(irView!=='kernel')irView='output';
  $('kernel-ir').hidden=false;
  const s=family.stages[step],story=family.story;
  for(const key of ['title','problem','before','change','after','payoff'])$('story-'+key).textContent=story[key];
  $('inspect-runtime').hidden=family.id!=='repair';
  for(const id of ['context','question','result','basis','limit']) $(id).textContent=family[id];
  for(const id of ['body','subtitle','preserved','remaining','standard','specific','combination']) $(id).textContent=s[id];
  $('stage-title').textContent=s.title;$('stage-counter').textContent=`${family.name}: layer ${step+1} of ${family.stages.length} — ${s.title}`;
  $('position').textContent=`${step+1} / ${family.stages.length}`;
  $('related').href=family.link;$('related').textContent=family.linkLabel+' →';
  $('previous').disabled=step===0;$('next').disabled=step===family.stages.length-1;
  $('families').querySelectorAll('button').forEach(b=>b.setAttribute('aria-pressed',String(b.dataset.family===family.id)));
  $('steps').innerHTML=family.stages.map((s,i)=>`<button type="button" data-step="${i}" ${i===step?'aria-current="step"':''}><span>${String(i+1).padStart(2,'0')}</span>${escape(s.title)}</button>`).join('');
  const selected=$('steps').querySelector('[aria-current]');
  if($('steps').scrollWidth>$('steps').clientWidth)$('steps').scrollLeft=selected.offsetLeft-$('steps').offsetLeft;
  $('compile-operation').textContent=s.compilation.operation;
  $('compile-reuse').textContent=s.compilation.reuse;$('compile-query').textContent=s.compilation.query;
  $('input-ir-name').textContent=s.compilation.input.representation;$('output-ir-name').textContent=s.compilation.output.representation;
  const [href,note]=benchmarkTargets[family.id];
  $('benchmark-links').replaceChildren();
  const link=document.createElement('a');link.href=href;link.textContent='Related benchmark / live example →';
  $('benchmark-links').append(link,document.createElement('br'),document.createTextNode(note));

  diagram(family,step); renderRepresentation(); updateHash();
}
function renderRepresentation() {
  const s=family.stages[step];
  $('kernel-inspector').hidden=irView!=='kernel';$('ir-fields').hidden=irView==='kernel';
  if(irView==='kernel'){renderKernel();return;}
  const frame=s.compilation[irView];
  document.querySelectorAll('[data-ir]').forEach(b=>b.setAttribute('aria-pressed',String(b.dataset.ir===irView)));
  $('representation-title').textContent=frame.representation;
  $('representation-context').textContent=`${family.short} · layer ${step+1} · ${irView} IR · ${s.title}`;
  $('representation-note').textContent=frame.note+(irView==='input'?' This is the input to the selected operation.':'');
  $('field-table').innerHTML=table(['Internal field / contract','Value / form','Meaning'],frame.fields);
  $('native-table').innerHTML=frame.table?`<h3>Representation entries</h3>${table(frame.table.headers,frame.table.rows)}`:'';
  $('raw').textContent=JSON.stringify(Object.fromEntries(frame.fields.map(([name,value])=>[name,value])),null,2);
  $('flyout-preserved').textContent=s.preserved;$('flyout-remaining').textContent=s.remaining;
  $('representation').scrollTop=0;
}
// The reviewed tower has identity outer maps. GF(4) addition then becomes XOR
// of two binary coordinates per field element; no field multiplication is lowered.
const binaryLabel=label=>label.flatMap(value=>[value&1,(value>>1)&1]);
const labelKey=label=>label[0]|(label[1]<<2);
const childLabels=encoded=>[0,1].map(block=>{
  const bits=Array.from({length:4},(_,bit)=>(encoded>>(block*4+3-bit))&1);
  return [bits[0]+2*bits[1],bits[2]+2*bits[3]];
});
function towerKernelInput(){
  const f=families.find(f=>f.id==='composition'),field=(stage,name)=>f.stages[stage].fields.find(([key])=>key===name)?.[1];
  const source=field(0,'source input'),levels=field(2,'levels');
  if(source.field.kind!=='binary-extension'||source.field.degree!==2||JSON.stringify(source.field.modulus)!=='[1,1,1]'||source.levels.length!==2||source.levels.some(level=>level.target_block!==0||level.outer_blocks.length!==2||level.outer_blocks.some(b=>b.rows!==1||b.cols!==1||JSON.stringify(b.data)!=='[1]')))throw Error('This kernel view requires the reviewed GF(4) identity-map tower.');
  const child=levels[0],root=levels[1],lower=table=>({rows:4,cols:1,entries:table.entries.map(entry=>({label:binaryLabel(entry.label),cost:entry.cost}))});
  const identity={rows:4,cols:4,data:Array.from({length:16},(_,i)=>Number(Math.floor(i/4)===i%4))};
  return {source,child,root,input:{schema:'labelled-composition.v1',field:{kind:'prime',order:2},inner:lower(child.ordinary),target_inner:lower(child.target),target_block:0,outer_blocks:[identity,identity]}};
}
async function compileTowerKernel(){
  const model=towerKernelInput(),{compileComposition}=await import('/ergodis/shortcut-alt-assets/compiler-client.js');
  const {emitted}=await compileComposition(model.input,{onProgress:progress=>{kernelProgress=progress;if(irView==='kernel'&&family.id==='composition')$('kernel-status').textContent=progress;}});
  if(model.root.target.entries.length!==16||JSON.stringify(emitted.active_rows)!=='[0,1,2,3]'||emitted.costs.length!==16||emitted.plans.length!==16)throw Error('Unexpected tower kernel shape.');
  const instance=await WebAssembly.instantiate(new Uint8Array(emitted.wasm)),api=instance.instance.exports;
  const lookup=(table,label)=>table.entries.find(e=>JSON.stringify(e.label)===JSON.stringify(label))?.cost;
  for(const entry of model.root.target.entries){
    const key=labelKey(entry.label),cost=api.cost(key)>>>0,plan=api.plan(key)>>>0,[left,right]=childLabels(plan);
    if(cost!==entry.cost||cost!==emitted.costs[key]||plan!==emitted.plans[key]||left.some((v,i)=>(v^right[i])!==entry.label[i])||lookup(model.child.target,left)+lookup(model.child.ordinary,right)!==cost)throw Error('Compiled tower lookup or child witness failed replay.');
  }
  return {...model,emitted,api};
}
function renderKernel(){
  document.querySelectorAll('[data-ir]').forEach(b=>b.setAttribute('aria-pressed',String(b.dataset.ir===irView)));
  document.querySelectorAll('[data-kernel-view]').forEach(b=>b.setAttribute('aria-pressed',String(b.dataset.kernelView===kernelView)));
  const tower=family.id==='composition';configureCodeViews();
  if(!tower){renderRetainedKernel();return;}
  $('representation-title').textContent='Compiled tower kernel';
  $('representation-context').textContent=`${family.short} · layer ${step+1} · compiled kernel`;
  $('representation-note').textContent='Final target-sector composition for this two-level tower. The Rust compiler emits an executable lookup from its retained child cost tables. Four binary coordinates encode the two GF(4) labels; the identity maps combine them by XOR.';
  if(!compiledKernel){
    $('kernel-artifact').replaceChildren();$('kernel-status').textContent=kernelError?`Compilation unavailable: ${kernelError}. Select Compiled kernel to retry.`:kernelProgress||'Compiling the tower’s final layer with Ergodis Rust…';
    if(!kernelPromise){kernelError=null;kernelPromise=compileTowerKernel().then(result=>{compiledKernel=result;}).catch(error=>{kernelError=error.message;}).finally(()=>{kernelPromise=null;if(irView==='kernel'&&family.id==='composition')renderKernelResult();});}
    return;
  }
  renderKernelResult();
}
function renderKernelResult(){
  if(!compiledKernel){$('kernel-status').textContent=`Compilation unavailable: ${kernelError}. Select Compiled kernel to retry.`;return;}
  const {source,emitted,api,input}=compiledKernel,label=source.final_label.data||source.final_label,key=labelKey(label),cost=api.cost(key)>>>0,plan=api.plan(key)>>>0,children=childLabels(plan);
  $('kernel-status').textContent='Compiled in this browser · all 16 root-label costs and child witnesses checked.';
  const artifact=$('kernel-artifact');artifact.replaceChildren();
  const paragraph=text=>{const p=document.createElement('p');p.textContent=text;artifact.append(p);};
  const code=text=>{const pre=document.createElement('pre');pre.tabIndex=0;pre.textContent=text;artifact.append(pre);};
  if(kernelView==='program'){
    const flow=document.createElement('div');flow.className='kernel-flow';
    for(const [name,value]of [['Root label',JSON.stringify(label)],['Pack binary key',String(key)],['Load exact cost',`${cost} helper rows`],['Load child labels',children.map(c=>JSON.stringify(c)).join(' + ')]]){const item=document.createElement('div'),caption=document.createElement('span'),valueNode=document.createElement('strong');caption.textContent=name;valueNode.textContent=value;item.append(caption,valueNode);flow.append(item);}artifact.append(flow);
    code(`key = β₀ | (β₁ << 2)
cost = load_u32(cost_table + 4 × key)
children = load_u32(plan_table + 4 × key)
return cost, decode_child_labels(children)`);
    paragraph('These two WebAssembly loads return the final-layer minimum and its two child labels. No search happens in this lookup. Expanding child witnesses into leaf coefficients and checking original coordinates remain separate operations; this is not a two-load reconstruction of the full witness.');
  }else if(kernelView==='projection'){
    paragraph('For these identity maps, each GF(4) label [β₀, β₁] becomes [β₀ low bit, β₀ high bit, β₁ low bit, β₁ high bit]. Child zero uses the target-normalized table; child one uses the ordinary table. The lowering is specific to this additive identity-map composition.');code(JSON.stringify(input,null,2));
  }else if(kernelView==='table'){
    paragraph('Every emitted entry is checked against the recorded root cost and the source child costs. Child labels XOR to the root label; their target/ordinary costs sum to this minimum.');
    artifact.insertAdjacentHTML('beforeend',table(['Key','GF(4) root label','Minimum helper rows','Child labels: target / ordinary'],Array.from({length:16},(_,i)=>[i,[i&3,i>>2],api.cost(i)>>>0,childLabels(api.plan(i)>>>0)])));
  }else if(kernelView==='rust'){
    paragraph('Rust equivalent of the emitted readout, after label packing and table preparation. These are the actual emitted constants; this Rust rendering is explanatory and is not the compiler backend or a timed Rust control.');
    code(`const COSTS: [u32; 16] = [${emitted.costs.join(', ')}];\nconst PLANS: [u32; 16] = [${emitted.plans.join(', ')}];\n\nfn lookup(label: [u8; 2]) -> Option<(u32, u32)> {\n    if label.iter().any(|&x| x > 3) { return None; }\n    let key = usize::from(label[0]) | (usize::from(label[1]) << 2);\n    Some((COSTS[key], PLANS[key]))\n}`);
  }else if(kernelView==='checks'){
    paragraph('Source admission retains the GF(4) presentation, target normalization and identity maps. The browser checks all 16 costs and child-label witnesses against the recorded child tables. Label range checking remains at lookup entry. Full leaf-witness expansion and original-coordinate replay are separate.');
    code('admit source shape → emit cost/plan tables → check all 16 entries → range-check label → read tables');
  }else if(kernelView==='mlir'){
    paragraph('Native MLIR emitted by the same private Rust adapter, containing the exact cost and child-witness tables. This page executes the WebAssembly output; it does not run the native MLIR → LLVM toolchain.');code(emitted.mlir);
  }else{paragraph('WebAssembly text emitted alongside the binary instantiated in this browser. The data segment holds the actual 16-entry cost and child-witness tables.');code(emitted.wat);}
}
function renderRetainedKernel(){
  const kernel=family.kernel,artifact=$('kernel-artifact');artifact.replaceChildren();
  if(kernelView==='performance'){
    $('representation-title').textContent='Prepared repair runtime';
    $('kernel-status').textContent='October 15 · recorded native execution · no browser speed claim';
    $('representation-context').textContent='Counted repairs · prepared execution comparison';
    $('representation-note').textContent='Recorded native execution, with the operation boundary and small-batch losses kept visible.';
    $('kernel-check-status').hidden=true;
    artifact.append($('runtime-comparison').content.cloneNode(true));return;
  }
  if(['rust','mlir','wat','checks','program','projection','table'].includes(kernelView)){
    renderPreparedArtifact();return;
  }
  $('representation-title').textContent=kernel.title;
  $('representation-context').textContent=`${family.short} · layer ${step+1} · compiled kernel`;
  $('representation-note').textContent=kernel.note;$('kernel-status').textContent=kernel.status;
  const paragraph=text=>{const p=document.createElement('p');p.textContent=text;artifact.append(p);};
  const code=text=>{const pre=document.createElement('pre');pre.tabIndex=0;pre.textContent=text;artifact.append(pre);};
  if(kernelView==='program'){
    const flow=document.createElement('div');flow.className='kernel-flow';
    for(const [name,value]of kernel.flow){const item=document.createElement('div'),caption=document.createElement('span'),valueNode=document.createElement('strong');caption.textContent=name;valueNode.textContent=value;item.append(caption,valueNode);flow.append(item);}artifact.append(flow);
    paragraph('Actual Rust execution entrypoint; long functions are explicitly excerpted. The prepared data supplies the constants and indexes this code consumes.');code(kernel.program);paragraph(kernel.boundary);
  }else if(kernelView==='projection'){
    paragraph(kernel.source.note);artifact.insertAdjacentHTML('beforeend',table(['Input field','Value','Meaning'],kernel.source.fields));
  }else if(kernelView==='table'){
    paragraph('Source-derived projection of retained state. Matrix and adjacency samples are labelled; physical memory offsets, runtime stacks and native index choices are not fabricated.');artifact.insertAdjacentHTML('beforeend',table(['Retained field / contract','Value / form','Meaning'],kernel.retained));
    if(kernel.table){paragraph('Recorded readout or reference evidence; this is separate from retained kernel state.');artifact.insertAdjacentHTML('beforeend',table(kernel.table.headers,kernel.table.rows));}
  }else if(kernelView==='baseline'||kernelView==='rust'){
    paragraph(kernelView==='baseline'?'General Rust implementation used by the recorded walkthrough. The specialized backend is shown separately.':'Actual Rust connected-support search; the specialized backend appears in the MLIR and WebAssembly views.');code(kernel.implementation);
  }else{paragraph(kernel.boundary);code(kernel.boundary_code);}
}

function renderPreparedArtifact(){
  const artifact=$('kernel-artifact');
  $('representation-title').textContent=family.kernel.title;
  $('representation-context').textContent=`${family.short} · layer ${step+1} · compiled kernel`;
  if(!codeArtifacts){
    $('representation-note').textContent='Simplified Rust, emitted MLIR and WebAssembly for this prepared source.';
    $('kernel-retry').hidden=!artifactError;
    $('kernel-check-status').textContent=artifactError?'WebAssembly check is waiting for the code artifacts.':'Loading code artifacts…';
    $('kernel-status').textContent=artifactError||'Loading recorded compiler artifacts…';
    if(!artifactPromise&&!artifactError)artifactPromise=fetch('/ergodis/walkthrough-assets/kernel-artifacts.json').then(r=>{if(!r.ok)throw Error(`HTTP ${r.status}`);return r.json();}).then(data=>{codeArtifacts=data.models;}).catch(e=>{artifactError=`Code artifacts could not be loaded (${e.message}). Retry loading code below.`;}).finally(()=>{artifactPromise=null;if(irView==='kernel'&&['repair','rules','css'].includes(family.id))renderRetainedKernel();});
    return;
  }
  const a=codeArtifacts[selectedArtifact()];
  if(!a){
    artifactError='The selected kernel is missing from the loaded artifacts. Retry loading code.';
    codeArtifacts=null;$('kernel-status').textContent=artifactError;$('kernel-retry').hidden=false;
    return;
  }
  verifyKernel();
  $('kernel-retry').hidden=!verification.get(selectedArtifact())?.failed;
  $('kernel-check-status').textContent=verification.get(selectedArtifact()).text;
  if(family.id==='css'){renderCssArtifact(a);return;}
  $('kernel-status').textContent='Recorded Rust admission + offline MLIR → LLVM compilation. The emitted WebAssembly is checked automatically in your browser.';
  const paragraph=text=>{const p=document.createElement('p');p.textContent=text;artifact.append(p);};
  const code=text=>{const pre=document.createElement('pre');pre.tabIndex=0;pre.textContent=text;artifact.append(pre);};
  const repair=family.id==='repair',same=repair&&repairSource==='repair-0';
  $('representation-note').textContent=repair?`${same?'The walkthrough source':'A separate backend comparison source'}: capacities [${a.capacities.join(', ')}], demand ${a.demand}. Only count/threshold execution is compiled; reconstructing repair modes remains separate. An optional source-bound LRC provider integrates this readout; Rust remains the default.`:`Exact walkthrough source: ${a.domain} packages, ${a.edges.length} dependency facts, seed ${a.seeds.join(', ')}. Reverse-adjacency queue evaluation derives the complete two-rule closure at runtime. This membership backend has no provider integration; that integration was dropped from scope by decision.`;
  if(kernelView==='rust'){paragraph(a.rust_note);if(repair)paragraph(`This source binds local/first/second = ${a.capacities.slice(6).join(' / ')}. Its admitted count is min(threshold, ${a.candidate.count.coefficient} × extra + ${a.candidate.count.offset}); first guard: ${display(a.candidate.first)}, second guard: ${display(a.candidate.second)}.`);code(a.rust);const baseline=document.createElement('details'),summary=document.createElement('summary'),pre=document.createElement('pre');summary.textContent='General Rust implementation';pre.textContent=family.kernel.implementation;pre.tabIndex=0;baseline.append(summary,pre);artifact.append(baseline);}
  else if(kernelView==='mlir'){paragraph('Actual source-bound MLIR emitted by the private Rust compiler. It is lowered offline to LLVM and WebAssembly; this page does not run LLVM compilation.');code(a.mlir);}
  else if(kernelView==='wat'){paragraph('Disassembly of the exact WebAssembly binary checked in this browser. Loading, workspace setup and checking are separate from kernel execution.');code(a.wat);}
  else if(kernelView==='checks'){
    if(repair){
      paragraph('Independent arithmetic admission checks the proposed expression over every u32 budget using even/odd intervals. This checks equivalence to the prepared transfer, not the original repair theorem or LLVM code generation.');
      artifact.insertAdjacentHTML('beforeend',table(['Check','Disposition for this source'],[['First parity overflow',display(a.candidate.first)],['Second parity overflow',display(a.candidate.second)],['Error priority','First domain wins when both overflow'],['Count arithmetic','Widened to u64 before multiplication/addition'],['Batch entry','Source, fixed width, lengths, alignment, bounds and overlap'],['Memory growth','Rebind typed views before another call']]));
      paragraph('Never means the full-u32 check proved this source cannot overflow that domain; no per-count guard is emitted. Other sources retain guards. Browser loading verifies the trusted artifact and direct prepared record; it does not rerun Rust’s full-domain arithmetic admission.');
    }else paragraph('Admission permits exactly the two positive exposure rules, validates source IDs and builds reverse adjacency. Queue insertion marks each package once, bounding workspace by the domain. The page constructs disjoint, aligned, in-range buffers, then compares every result with original-edge graph traversal and recorded Rust membership. Derivation certificates remain a separate general evaluator operation.');
    code(repair?'admit expression → bind source and width → validate buffers → run batch → compare every output':'admit two-rule source → prepare reverse adjacency → allocate bounded workspace → compute closure → compare every membership');
  }else if(kernelView==='projection'){
    paragraph('Runtime consumes a versioned direct prepared binary: little-endian scalars and flat integer columns. JSON here is display metadata, not the kernel input.');
    artifact.insertAdjacentHTML('beforeend',repair?table(['Field','Value'],[['capacities',a.capacities],['demand',a.demand],['count expression',a.candidate.count],['first guard',a.candidate.first],['second guard',a.candidate.second]]):table(['Field','Value'],[['domain',a.domain],['dependency pairs',a.edges],['vulnerable IDs',a.seeds]]));
  }else if(kernelView==='table'){
    paragraph(repair?'Recorded Rust count/threshold answers, including domain-refusal cases. Automatic verification compares the executable against these.':'Recorded Rust affected IDs, checked again against original-edge traversal during automatic verification.');
    artifact.insertAdjacentHTML('beforeend',repair?table(['Extra budget','Requested','Count / refusal','Meets / refusal'],a.queries.map(q=>[q.extra,q.requested,q.count,q.meets])):table(['Affected package IDs'],[[a.affected]]));
  }else{
    const flow=document.createElement('div');flow.className='kernel-flow';
    for(const [label,value]of repair?[['Prepare once','Source-bound threshold + guards'],['Input','u32 extra budgets'],['Execute','Count / threshold; fixed-size batches'],['Output','i64 counts or -1 / -2 refusals']]:[['Source',`${a.domain} packages · ${a.edges.length} edges`],['Seed',a.seeds.join(', ')],['Execute','Reverse-index queue to closure'],['Output',`${a.affected.length} affected IDs`]]){const item=document.createElement('div'),caption=document.createElement('span'),strong=document.createElement('strong');caption.textContent=label;strong.textContent=value;item.append(caption,strong);flow.append(item);}artifact.append(flow);
    paragraph('Select Simplified Rust, MLIR or WebAssembly to inspect the same operation. The emitted WebAssembly is checked automatically against the source and Rust results.');
  }
}
$('kernel-artifact').addEventListener('click',e=>{if(e.target.closest('[data-runtime-source]')){repairSource='repair-30';kernelView='rust';renderKernel();}});
$('kernel-retry').addEventListener('click',()=>{artifactError=null;verification.delete(selectedArtifact());renderKernel();});
function renderCssArtifact(a){
  const artifact=$('kernel-artifact');
  $('representation-note').textContent='Original BB72 X-direction source: 72 physical/logical columns. The generated kernel searches connected supports with a fixed workspace and an explicit visit limit; it computes the answer at runtime. An optional source-bound CSS provider integrates resumable search; Rust remains the default. This browser check executes the standalone kernel.';
  const paragraph=text=>{const p=document.createElement('p');p.textContent=text;artifact.append(p);};
  const code=text=>{const pre=document.createElement('pre');pre.tabIndex=0;pre.textContent=text;artifact.append(pre);};
  if(kernelView==='mlir'){paragraph('Actual source-specialized MLIR: iterative support enumeration, syndrome/logical XOR, safe pruning, witness output and bounded completion status. LLVM compilation happens offline.');code(a.mlir);}
  else if(kernelView==='wat'){paragraph('Disassembly of the exact emitted WebAssembly automatically checked here against Rust across query weights one through six.');code(a.wat);}
  else if(kernelView==='rust'||kernelView==='baseline'){paragraph(a.rust_note);code(a.rust);}
  else if(kernelView==='checks'){
    paragraph('All original coordinates remain anchors. Each branch chooses a violated physical check; every completion must add an incident coordinate. Earlier sibling exclusions partition choices. A minimum nontrivial support has no proper zero-syndrome subset, so completed trivial prefixes can stop. A source-checked parity identity tightens the degree bound without changing minimum coverage. Rust retains different completion filters and incumbent policy.');
    artifact.insertAdjacentHTML('beforeend',table(['Boundary','Contract'],[['Source','1–128 coordinates; at most 64 physical and logical bits'],['Query','Weight 1–8, no larger than the coordinate count'],['Workspace','Eight 64-byte frames; separate 64-byte result buffer'],['Result','0 = complete exclusion; positive = minimum witness'],['Refusals','-1 = invalid query; -2 = incomplete work limit'],['Replay','Witness weight, all physical bits zero, nonzero logical effect']]));
    paragraph('Browser verification compares complete results at weights one through six with fresh Rust references in the direct source record and replays each returned witness in original coordinates. This execution agreement is separate from the recorded SAT exclusion certificate.');
  }else if(kernelView==='projection'){paragraph('Direct little-endian prepared columns bind the original physical and logical predicate; JSON only supplies display text and artifact bindings.');code('72 × (physical u64, logical u64) → compile shared-check neighbors → bind bounded queries');}
  else if(kernelView==='table'){paragraph('Fresh original-source Rust references, replayed against actual MLIR/WebAssembly execution.');artifact.insertAdjacentHTML('beforeend',table(['Maximum weight','Minimum found; empty means excluded'],a.queries.map(q=>[q.radius,q.distance??'none'])));}
  else{
    const flow=document.createElement('div');flow.className='kernel-flow';
    for(const [label,value]of [['Source','72 packed physical/logical columns'],['Retain','Shared-check adjacency + bounded DFS frames'],['Compute','Connected supports, residual XOR and pruning'],['Return','Minimum witness / exclusion / incomplete']]){const item=document.createElement('div'),caption=document.createElement('span'),strong=document.createElement('strong');caption.textContent=label;strong.textContent=value;item.append(caption,strong);flow.append(item);}artifact.append(flow);
    paragraph('The kernel searches rather than loading a recorded answer. The automatic check covers weights one through six and replays each returned support. Inspect Rust, MLIR or WebAssembly for the same source and predicate.');
  }
}
function verifyKernel(){
  const name=selectedArtifact();
  if(!codeArtifacts||verification.has(name))return;
  verification.set(name,{text:'Checking emitted WebAssembly…',failed:false});
  (async()=>{
    try{
      const {prepareKernel,checkKernel}=await import('/ergodis/walkthrough-assets/kernel-runtime.js');
      const prepared=await prepareKernel(codeArtifacts[name]);
      checkKernel(prepared);
      verification.set(name,{text:'WebAssembly verified against Rust and source checks.',failed:false});
    }catch(e){verification.set(name,{text:`WebAssembly verification unavailable: ${e.message}`,failed:true});}
    if(irView==='kernel'&&['repair','rules','css'].includes(family.id)&&kernelView!=='performance'&&name===selectedArtifact()){
      $('kernel-check-status').textContent=verification.get(name).text;
      $('kernel-retry').hidden=!verification.get(name).failed;
    }
  })();
}
$('inspect-runtime').addEventListener('click',()=>{irView='kernel';kernelView='performance';renderRepresentation();$('representation').hidden=false;$('inspect').setAttribute('aria-expanded','true');});
$('inspect-computation').addEventListener('click',()=>{repairSource='repair-0';step=3;irView='kernel';kernelView='rust';render();$('representation').hidden=false;$('inspect').setAttribute('aria-expanded','true');});
document.querySelectorAll('[data-kernel-view]').forEach(button=>button.addEventListener('click',()=>{kernelView=button.dataset.kernelView;renderKernel();}));
function closeRepresentation() { $('representation').hidden=true;$('inspect').setAttribute('aria-expanded','false');$('inspect').focus(); }
$('inspect').addEventListener('click',()=>{$('representation').hidden=false;$('inspect').setAttribute('aria-expanded','true');$('representation').focus();});
$('close').addEventListener('click',closeRepresentation);
document.querySelectorAll('[data-ir]').forEach(b=>b.addEventListener('click',()=>{irView=b.dataset.ir;renderRepresentation();$('representation').hidden=false;$('inspect').setAttribute('aria-expanded','true');}));
$('representation').addEventListener('keydown',e=>{if(e.key==='Escape'){e.stopPropagation();closeRepresentation();}});
$('steps').addEventListener('click',e=> {const b=e.target.closest('[data-step]');if(b){step=Number(b.dataset.step);render();$('steps').querySelector(`[data-step="${step}"]`).focus();}});
$('previous').addEventListener('click',()=> {if(step>0){step--;render();if($('previous').disabled)$('steps').querySelector('[aria-current]').focus();}});
$('next').addEventListener('click',()=> {if(step<family.stages.length-1){step++;render();if($('next').disabled)$('steps').querySelector('[aria-current]').focus();}});
$('load-status').hidden=false;
try {
  const response=await fetch('/ergodis/walkthrough-assets/data.json');if(!response.ok)throw Error(`HTTP ${response.status}`);
  families=(await response.json()).families;
  selectLocation();
  window.addEventListener('hashchange',()=>{selectLocation();render();});
  $('families').innerHTML=families.map(f=>`<button type="button" class="family" data-family="${escape(f.id)}"><b aria-hidden="true">${escape(f.symbol)}</b><strong>${escape(f.name)}</strong><small>${escape(f.short)}</small></button>`).join('');
  $('families').addEventListener('click',e=> {const b=e.target.closest('[data-family]');if(b){family=families.find(f=>f.id===b.dataset.family);step=0;repairSource='repair-0';if(kernelView==='performance')kernelView='rust';render();}});
  render();$('explorer').hidden=false;$('load-status').hidden=true;$('text-fallback').hidden=true;
} catch(e) {$('load-status').textContent=`Recorded walkthrough unavailable: ${e.message}. The text walkthrough below remains available.`;}
