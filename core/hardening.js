import { AccessWorker } from './escalation-model.js';
import { EDITS } from './access-model.js';
import { MANIFEST_SHA, INFINITY } from './hardening-model.js';
const $=id=>document.getElementById(id);
let client;
function busy(value) {
  $('hardening-run').disabled=value;
  $('hardening-check').disabled=value||!client;
  $('hardening-tamper').disabled=value||!client;
}
function clear() { $('hardening-result').replaceChildren();delete $('hardening-result').dataset.checked; }
export function renderHardening(result) {
  if(result.checked!==true||result.manifest!==MANIFEST_SHA||result.fresh!==true)throw Error('The hardening consumer did not accept the frozen model');
  const panel=$('hardening-result');panel.replaceChildren();panel.dataset.checked='true';
  const p=text=>{const node=document.createElement('p');node.textContent=text;panel.append(node);return node;};
  p('Declared synthetic causal model: these edit-to-link gates are supplied assumptions, not consequences of the access rules. All plans and minimum claims below are conditional on this model.');
  const verdict=p('Accepted: the independent consumer checked original access supports, retained fresh certificates, attack costs, rejection witnesses and coverage.');verdict.className='verdict-line';
  const covered=p(`Checked coverage by plan size: ${result.coverage.map((n,i)=>`${i} edits: ${n}/${result.totals[i]}`).join('; ')}. Refused trials: ${result.refusals}. Re-evaluation is fresh.`);covered.id='hardening-coverage';
  if(!result.plans.length)p('No checked feasible plan was found. Incomplete sizes remain unknown; no hardening minimum is established.');
  for(const plan of result.plans) {
    const heading=document.createElement('h3');heading.className='subhead';heading.textContent=`Checked ${plan.size}-edit plan under the declared synthetic causal model`;panel.append(heading);
    const list=document.createElement('ol');list.className='fix-edits';
    for(let i=0;i<EDITS.length;i++)if(plan.mask&(1<<i)){const item=document.createElement('li');item.textContent=`E${i}: ${EDITS[i].relation}(${EDITS[i].tuple.join(', ')})`;list.append(item);}panel.append(list);
    p(`Both target costs passed the 12-hour threshold: Production database ${plan.costs[0]===INFINITY?'unreachable':plan.costs[0]+' estimated attacker hours'}; Customer data warehouse ${plan.costs[1]===INFINITY?'unreachable':plan.costs[1]+' estimated attacker hours'}. All 13,808 required rights are preserved.`);
    const claim=p(plan.minimal?`Conditional on the declared synthetic causal model, the minimum deletion cost is ${plan.size} within the eight named edits: every plan of each cheaper size was independently checked and rejected. This is candidate-list cost optimality only.`:'Under the declared synthetic causal model this plan is feasible. No cost optimum is claimed for it: cheaper coverage is incomplete or a smaller feasible plan exists.');
    claim.className='status';claim.dataset.mask=String(plan.mask);claim.dataset.minimal=String(plan.minimal);
  }
  const complete=result.coverage.length===result.totals.length&&result.totals.every((total,i)=>result.coverage[i]===total);
  $('hardening-status').textContent=`Independent check accepted ${result.trials} retained trial dispositions. ${complete?'All 93 plans through size three have checked coverage.':'Some sizes are incomplete; missing and refused trials remain unknown.'}`;
}
async function perform(run) {
  busy(true);clear();$('hardening-tamper-result').textContent='';
  try {
    if(run){client?.close();client=new AccessWorker();await client.hardening(progress=>{$('hardening-status').textContent=`Fresh re-evaluation: ${progress.completed}/93 trials finished; independent coverage replay is pending.`;});}
    renderHardening(await client.checkHardening());
  } catch(error) {$('hardening-status').textContent=`Could not check hardening: ${error.message}. Coverage is unconfirmed for sizes zero through three; no hardening minimum is established.`;}
  finally {busy(false);}
}
if($('hardening-run')) {
  $('hardening-run').onclick=()=>perform(true);
  $('hardening-check').onclick=()=>perform(false);
  $('hardening-tamper').onclick=async()=>{busy(true);try{const result=await client.tamperHardening();$('hardening-tamper-result').textContent=`Altered evidence withheld acceptance or minimum claims: ${result.refused.join(', ')}.`;}catch(error){$('hardening-tamper-result').textContent=`Altered-evidence control failed: ${error.message}`;}finally{busy(false);}};
  window.addEventListener('pagehide',()=>client?.close());
}
