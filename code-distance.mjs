import {toricSource,createCssSymmetryChecker} from './css-discovery.mjs';
import {runCssDistance} from './css-runner.mjs';
import {formatElapsedTime,formatProblemSetup} from './evolve-progress.mjs';
import {renderCertificatePanel} from './proof-certificates.mjs';
const $=id=>document.getElementById(id);
let model,epoch=0,controller=null,pinned=0,witness=new Set();
const preview=index=>{
 const checks=model.physical.flatMap((row,i)=>row[index]?[i]:[]),logical=model.logical.flatMap((row,i)=>row[index]?[i]:[]);
 $('inspect').textContent=`Qubit ${index} · parity checks ${checks.join(', ')||'none'} · logical rows ${logical.join(', ')||'none'}${witness.has(index)?' · in returned support':''}`;
};
function draw(){
 $('qubits').replaceChildren(...model.physical[0].map((_,index)=>{
  const button=document.createElement('button');button.textContent=index;button.className=witness.has(index)?'witness':'';
  button.setAttribute('aria-label',`Qubit ${index}${witness.has(index)?', logical-error support':''}`);button.setAttribute('aria-pressed',String(index===pinned));
  button.onmouseenter=button.onfocus=()=>preview(index);button.onmouseleave=()=>preview(pinned);
  button.onclick=()=>{pinned=index;draw();};return button;
 }));preview(pinned);
}
function cancel(){epoch++;controller?.abort();controller=null;$('run').disabled=false;$('stop').hidden=true;}
function clearResult(){cancel();witness=new Set();$('result').hidden=true;$('proof').hidden=true;window.codeDistance.trace=null;draw();}
function load(source,label){
 createCssSymmetryChecker(source); // Validate before replacing the current input.
 model=structuredClone(source);pinned=0;clearResult();$('radius').max=model.physical[0].length;
 $('radius').value=Math.min(Number($('radius').value)||20,model.physical[0].length);
 $('source-label').textContent=`${label} · ${model.physical[0].length} qubits · ${model.physical.length} parity checks · ${model.logical.length} logical rows`;
 $('source').textContent=JSON.stringify(model,null,2);$('status').textContent='Find the smallest undetectable logical error.';
}
window.codeDistance={trace:null};
$('code').onchange=()=>load(toricSource(Number($('code').value)),'Generated toric-code source');
$('radius').onchange=()=>{clearResult();$('status').textContent='Query changed.';};
$('model-file').onchange=async()=>{const file=$('model-file').files[0];if(!file)return;const ownEpoch=epoch;try{if(file.size>4*1024*1024)throw Error('Model exceeds 4 MiB');const source=JSON.parse(await file.text());if(ownEpoch!==epoch)return;load(source,file.name);}catch(e){$('status').textContent=`Rejected input: ${e.message}`;}};
$('stop').onclick=()=>{controller?.abort();$('status').textContent='Stopping…';};
$('run').onclick=async()=>{
 if(controller)return;const token=++epoch,abort=new AbortController();controller=abort;$('run').disabled=true;$('stop').hidden=false;
 window.codeDistance.trace=null;$('result').hidden=true;$('proof').hidden=true;witness=new Set();draw();$('status').textContent='Preparing input…';
 try{
  const raw=await runCssDistance(model,{comparison:false,radius:Number($('radius').value),signal:abort.signal,onProgress:p=>{if(token===epoch)$('status').textContent=`${p.state.roots_solved} roots searched · ${Number(p.state.candidates).toLocaleString()} candidates checked`;}});
  if(token!==epoch)return;window.codeDistance.trace=raw;const run=raw.results[0],s=run.state;witness=new Set(s.witness);draw();$('result').hidden=false;
  $('answer').textContent=s.complete?(s.distance===null?`Distance > ${raw.radius}`:`Distance ${s.distance}`):`Search stopped${s.distance===null?'':` · distance ≤ ${s.distance}`}`;
  $('timing').textContent=`${formatElapsedTime(run.seconds)} solve and dense output · ${formatProblemSetup(raw).replace('race times','solve time')}`;
  $('status').textContent=s.complete?'Search complete. Inspect the support below or verify the certificates.':'Partial result. No optimality claim.';
  renderCertificatePanel($('proof'),raw);
 }catch(e){if(token===epoch)$('status').textContent=`Search failed: ${e.message}`;}
 finally{if(token===epoch){controller=null;$('run').disabled=false;$('stop').hidden=true;}}
};
$('code').onchange();
