import {ModuleSession} from './application-client.js';
import {sha256} from './vendor/noble-hashes/sha2.js';
import {formatElapsedTime} from './evolve-progress.mjs';

// A separate arithmetic checker: no proposal-search code or provider calls.
export function verifyCharges(model, required, candidate){
 const rows=model.physical,c=candidate.certificate,weights=c.numerators,d=c.denominator;
 if(!Array.isArray(rows)||!rows.length||rows.length>832||!rows[0]?.length||rows[0].length>1792||rows.some(row=>!Array.isArray(row)||row.length!==rows[0].length||row.some(v=>v!==0&&v!==1))||!Array.isArray(required)||required.some((v,i)=>!Number.isInteger(v)||v<0||v>=rows.length||(i&&v<=required[i-1])))throw Error('Invalid source or residual');
 if(!Array.isArray(weights)||weights.length!==rows.length||!Number.isSafeInteger(d)||d<1||d>0xffffffff||weights.some(w=>!Number.isSafeInteger(w)||w<0||w>0xffffffff))throw Error('Invalid charge shape');
 const hash=sha256.create(),u32=n=>{const b=new Uint8Array(4);new DataView(b.buffer).setUint32(0,n,true);return b;},u64=n=>{const b=new Uint8Array(8);new DataView(b.buffer).setBigUint64(0,BigInt(n),true);return b;};
 hash.update(new TextEncoder().encode('ergodis.residual-cover.v1\0')).update(u64(rows.length)).update(u64(rows[0].length));
 for(let col=0;col<rows[0].length;col++){
  const indices=[];let charge=0n;for(let r=0;r<rows.length;r++)if(rows[r][col]){indices.push(r);charge+=BigInt(weights[r]);}
  hash.update(u32(1)).update(u64(indices.length));for(const r of indices)hash.update(u32(r));
  if(charge>BigInt(d))throw Error(`Column ${col} exceeds its unit cost`);
 }
 if(JSON.stringify([...hash.digest()])!==JSON.stringify(c.model_digest))throw Error('Certificate belongs to another source');
 const selected=new Set(required);if(weights.some((w,i)=>w&&!selected.has(i)))throw Error('Charge outside selected obligations');
 const total=weights.reduce((n,w)=>n+BigInt(w),0n),bound=(total+BigInt(d)-1n)/BigInt(d);
 if(bound!==BigInt(candidate.lower_bound))throw Error('Incorrect reported lower bound');
 return Number(bound);
}

export function renderChargeLab(root,source){
 if(!Array.isArray(source?.physical)||!source.physical.length||source.physical.length>832||!source.physical[0]?.length||source.physical[0].length>1792||source.physical.some(row=>!Array.isArray(row)||row.length!==source.physical[0].length||row.some(v=>v!==0&&v!==1)))return;
 const model=structuredClone(source),card=document.createElement('section');card.className='card';card.dataset.chargeLab='';
 card.innerHTML='<h2>Explore completion lower bounds</h2><p class="muted">Discover rational charges for selected unsatisfied source checks. Each column must cover at most one unit of charge. These checked bounds are not yet applied inside the race solver.</p><label>Unsatisfied check indices <input aria-label="Unsatisfied check indices" style="width:100%"></label><div style="display:flex;gap:12px;margin-top:12px"><button data-sample>Sample another residual</button><button data-discover class="primary">Discover bounds</button></div><p data-status class="muted"></p><div data-results></div>';
 const input=card.querySelector('input'),status=card.querySelector('[data-status]'),results=card.querySelector('[data-results]'),discover=card.querySelector('[data-discover]');
 let sample=0,controller;
 const sampleInput=()=>{let seed=++sample,support=new Set();const n=model.physical[0].length;while(support.size<Math.min(6,n)){seed=(Math.imul(1664525,seed)+1013904223)>>>0;support.add(seed%n);}input.value=model.physical.flatMap((row,r)=>[...support].reduce((p,c)=>p^row[c],0)?[r]:[]).join(', ');results.replaceChildren();status.textContent='Generated from six source columns; the producer receives only the check indices.';};
 sampleInput();card.querySelector('[data-sample]').onclick=sampleInput;input.oninput=()=>{results.replaceChildren();status.textContent='Checks changed. Discover bounds for this residual.';};
 const cancel=()=>controller?.abort();
 discover.onclick=async()=>{
  controller=new AbortController();const session=new ModuleSession('css','css-distance.v1',{onPreparation:s=>status.textContent=s});session.bindAbort(controller.signal);
  discover.disabled=true;card.querySelector('[data-sample]').disabled=true;input.disabled=true;results.replaceChildren();
  try{
   const required=input.value.trim()?input.value.split(',').map(s=>Number(s.trim())):[];
   if(required.some((v,i)=>!Number.isInteger(v)||v<0||v>=model.physical.length||(i&&v<=required[i-1])))throw Error('Enter sorted unique source-check indices');
   const encode=new TextEncoder();await session.prepare(encode.encode(JSON.stringify(model)),1048576);
   const start=performance.now();const report=JSON.parse(new TextDecoder().decode(await session.executeReadout('discover-charge-bounds',encode.encode(JSON.stringify({required_checks:required,work_budget:2_000_000})),1,undefined,1048576)));
   const elapsed=performance.now()-start;if(!card.isConnected)return;
   status.textContent=`Discovery + bound preparation: ${formatElapsedTime(elapsed/1000)} · ${report.search.proposals.length} improving checked bounds · source setup excluded`;
   for(const candidate of report.search.proposals){
    const row=document.createElement('div');row.style.cssText='padding:12px 0;border-top:1px solid var(--eg-border)';
    const label=document.createElement('strong');label.textContent=`At least ${candidate.lower_bound} additional columns`;
    const detail=document.createElement('p');detail.className='muted';const c=candidate.certificate;detail.textContent=`${candidate.method} · denominator ${c.denominator} · ${c.numerators.filter(Boolean).length} charged checks`;
    const verify=document.createElement('button'),out=document.createElement('span');verify.textContent='Verify certificate';out.style.marginLeft='12px';verify.onclick=()=>{const t=performance.now();try{verifyCharges(model,required,candidate);out.textContent=`Verified in ${formatElapsedTime((performance.now()-t)/1000)}`;}catch(e){out.textContent=`Rejected: ${e.message}`;}};
    const json=document.createElement('details'),summary=document.createElement('summary'),pre=document.createElement('pre');summary.textContent='Certificate structure and data';pre.style.cssText='white-space:pre-wrap;font-size:0.75rem';pre.textContent=JSON.stringify(candidate,null,2);json.append(summary,pre);row.append(label,detail,verify,out,json);results.append(row);
   }
  }catch(e){if(card.isConnected)status.textContent=e.message;}finally{session.close();controller=null;discover.disabled=false;card.querySelector('[data-sample]').disabled=false;input.disabled=false;}
 };
 const previous=root.choiceCancelPaint;root.choiceCancelPaint=()=>{previous?.();cancel();};root.append(card);
}
