import { EDITS } from '../www/access-model.js';
const PLANS=[{mask:33,costs:[40,27],minimal:true},{mask:34,costs:[40,27],minimal:true},{mask:97,costs:[0xffffffff,0xffffffff],minimal:false}];
/** DOM claim checks shared by accepted and refused hardening controls. */
export function assertHardening(document, refused = false, edits = [], plans = PLANS) {
  const require=(condition,message)=>{if(!condition)throw Error(message);};
  const panel=document.getElementById('hardening-result'),section=document.getElementById('hardening-heading').closest('section');
  require(section.textContent.includes('declared synthetic causal model')&&section.textContent.includes('not consequences of the access rules'),'Hardening model assumptions missing');
  require(document.getElementById('hardening-limits').textContent.includes('A refusal is unknown')&&document.getElementById('hardening-limits').textContent.includes('eight-edit list'),'Hardening scope/refusal limits missing');
  if(refused) {
    require(!panel.dataset.checked&&!panel.textContent.trim(),'Refused hardening retained accepted plans');
    require(!/the minimum deletion cost is|candidate-list cost optimality only/i.test(section.textContent),'Refused hardening retains an optimum claim, including its limit note');
    return;
  }
  require(panel.dataset.checked==='true'&&panel.textContent.includes('Accepted: the independent consumer checked'),'Hardening certificate acceptance missing');
  require(document.getElementById('hardening-coverage').textContent.includes('0 edits: 1/1; 1 edits: 8/8; 2 edits: 28/28; 3 edits: 56/56'),'Hardening coverage differs from the frozen 93 plans');
  require(panel.textContent.includes('Re-evaluation is fresh')&&panel.textContent.includes('All 13,808 required rights are preserved'),'Fresh access result missing');
  const claims=[...panel.querySelectorAll('[data-mask]')];
  require(claims.length===plans.length&&plans.length===3,'Frozen hardening plans missing');
  require(claims.every(node=>node.textContent.includes('declared synthetic causal model')),'Plan claim lost its synthetic-model condition');
  require(edits.length===8,'Expected frozen edit labels');
  for(const [index,claim] of claims.entries()) {
    const plan=plans[index],mask=Number(claim.dataset.mask),costs=claim.previousElementSibling,list=costs?.previousElementSibling;
    require(mask===plan.mask&&claim.dataset.minimal===String(plan.minimal),'Hardening masks or minimum flags differ from the frozen plans');
    const hours=plan.costs.map(cost=>cost===0xffffffff?'unreachable':cost+' estimated attacker hours');
    require(costs?.textContent===`Both target costs passed the 12-hour threshold: Production database ${hours[0]}; Customer data warehouse ${hours[1]}. All 13,808 required rights are preserved.`,'Hardening attack costs, unreachable results or threshold differ');
    require(claim.textContent.includes(plan.minimal?'the minimum deletion cost is 2 within the eight named edits':'No cost optimum is claimed for it'),'Hardening minimum claim differs');
    const expected=edits.flatMap((edit,i)=>mask&(1<<i)?[`E${i}: ${edit.relation}(${edit.tuple.join(', ')})`]:[]);
    const actual=[...list.querySelectorAll('li')].map(item=>item.textContent);
    require(Number.isInteger(mask)&&mask>0&&mask<256&&expected.length<=3&&JSON.stringify(actual)===JSON.stringify(expected),'Hardening mask and named deletions disagree');
  }
  require(!/\bmilliseconds|\bfaster|\bseconds|speedup/.test(section.textContent),'Hardening section added a timing claim');
}

/** Uses the existing showcase CDP transport, with no separate browser harness. */
export async function hardeningSmoke(send) {
  const evaluate=async expression=>{const response=await send('Runtime.evaluate',{returnByValue:true,awaitPromise:true,expression});if(response.exceptionDetails)throw Error(response.exceptionDetails.exception?.description??response.exceptionDetails.text);return response.result?.value;};
  const until=async expression=>{for(let n=0;n<3600;n++){if(await evaluate(expression))return;await new Promise(resolve=>setTimeout(resolve,50));}throw Error('Hardening control did not complete');};
  const assertion=refused=>`(${assertHardening.toString()})(document,${refused},${JSON.stringify(EDITS)},${JSON.stringify(PLANS)})`;
  await evaluate(`document.getElementById('hardening-run').click()`);
  await until(`!document.getElementById('hardening-run').disabled`);
  const status=await evaluate(`document.getElementById('hardening-status').textContent`);
  if(!status.startsWith('Independent check accepted'))throw Error(status);
  await evaluate(assertion(false));
  console.log('hardening-result: '+JSON.stringify(await evaluate(`Array.from(document.querySelectorAll('#hardening-result [data-mask]'),claim=>({mask:Number(claim.dataset.mask),minimal:claim.dataset.minimal,claim:claim.textContent,costs:claim.previousElementSibling.textContent}))`)));
  await evaluate(`(async()=>{
    const {renderHardening}=await import(new URL('hardening.js',location.href));
    const {MANIFEST_SHA,masks,size,coverage,minimality}=await import(new URL('hardening-model.js',location.href));
    const plans=${JSON.stringify(PLANS)},rows=masks().filter(mask=>mask!==1).map(mask=>({mask,status:'checked',feasible:plans.some(plan=>plan.mask===mask)})),counts=coverage(rows);
    const panel=document.getElementById('hardening-result'),children=[...panel.childNodes],status=document.getElementById('hardening-status'),saved=status.textContent;
    try {
      renderHardening({checked:true,manifest:MANIFEST_SHA,fresh:true,trials:rows.length,refusals:0,coverage:counts,totals:[1,8,28,56],plans:plans.map(plan=>({...plan,size:size(plan.mask),minimal:minimality(plan.mask,counts,rows)}))});
      if(!status.textContent.includes('Some sizes are incomplete')||status.textContent.includes('All 93 plans'))throw Error('Missing-row renderer claims complete coverage');
      if(!document.getElementById('hardening-coverage').textContent.includes('1 edits: 7/8')||panel.querySelector('[data-minimal="true"]'))throw Error('Missing-row renderer lost checked counts or retained a minimum');
    } finally {panel.replaceChildren(...children);status.textContent=saved;}
  })()`);
  await evaluate(`(()=>{
    for(const [mask,before,after] of [[33,'40 estimated attacker hours','1 estimated attacker hours'],[34,'27 estimated attacker hours',''],[97,'unreachable','1 estimated attacker hours'],[97,'unreachable',''],[33,'12-hour','11-hour']]) {
      const costs=document.querySelector('#hardening-result [data-mask="'+mask+'"]').previousElementSibling,saved=costs.textContent;
      if(!saved.includes(before))throw Error('Cost control did not alter the displayed value');
      costs.textContent=saved.replace(before,after);let rejected=false;
      try{${assertion(false)}}catch{rejected=true;}finally{costs.textContent=saved;}
      if(!rejected)throw Error('Hardening assertion accepted an altered or missing displayed cost for mask '+mask);
    }
  })()`);
  await evaluate(`(()=>{const item=document.querySelector('#hardening-result .fix-edits li'),saved=item.textContent;item.textContent='E0: wrong(wrong, wrong)';let rejected=false;try{${assertion(false)}}catch{rejected=true;}finally{item.textContent=saved;}if(!rejected)throw Error('Hardening assertion accepted wrong edit labels');})()`);
  await evaluate(`document.getElementById('hardening-tamper').click()`);
  await until(`!document.getElementById('hardening-tamper').disabled`);
  const altered=await evaluate(`document.getElementById('hardening-tamper-result').textContent`);
  if(!altered.startsWith('Altered evidence withheld')||!['coverage','gate binding','attack cost','required access'].every(name=>altered.includes(name)))throw Error(altered);
  await evaluate(`(()=>{const post=Worker.prototype.postMessage;Worker.prototype.postMessage=function(message,...args){if(message.op!=='hardening-check')return post.call(this,message,...args);Worker.prototype.postMessage=post;queueMicrotask(()=>this.dispatchEvent(new MessageEvent('message',{data:{id:message.id,error:'Hardening smoke refusal'}})));};document.getElementById('hardening-check').click();})()`);
  await until(`!document.getElementById('hardening-check').disabled`);
  await evaluate(assertion(true));
  await evaluate(`(()=>{const limits=document.getElementById('hardening-limits'),saved=limits.textContent;limits.append(' The minimum deletion cost is one.');let rejected=false;try{${assertion(true)}}catch{rejected=true;}finally{limits.textContent=saved;}if(!rejected)throw Error('Hardening assertion ignored an unsupported limit-note optimum');})()`);
  console.log('hardening-smoke: 93 checked plans, frozen costs and unreachable results, partial-coverage renderer, synthetic-model scope, altered evidence and refused minimum controls pass');
}
