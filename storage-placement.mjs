import { ModuleSession } from './application-client.js';
import { createRaceViewScope } from './race-ui.mjs';
import { hex } from '/ergodis/core/datalog-client.js';

const $ = id => document.getElementById(id);
const encoder = new TextEncoder(), decoder = new TextDecoder();
const LIMIT = 8 * 1024 * 1024;
const seedModel = encoder.encode(JSON.stringify({kind:'resource-allocation',capacities:[0],families:[[[0]]]}));
const viewScope = createRaceViewScope();
let session, report, pending, checkedBytes;

async function ready() {
  if (session?.prepared && !session.closed) return session;
  session = new ModuleSession('scheduling', 'scheduling.v1', {
    onPreparation: text => { $('status').textContent = text; },
  });
  await session.prepare(seedModel, LIMIT);
  return session;
}

function busy(value) {
  $('run').disabled = value;
  $('check').disabled = value || !pending;
  $('open').disabled = value;
  $('tamper').disabled = value;
  $('stop').hidden = !value;
}

async function checkBytes(bytes) {
  const host = await ready();
  return JSON.parse(decoder.decode(await host.executeReadout('storage-placement-check', bytes, 1, undefined, 4096)));
}

async function accept(bytes) {
  const verdict = await checkBytes(bytes);
  if (!verdict.checked) throw Error('The panel was not accepted');
  report = JSON.parse(decoder.decode(bytes));
  checkedBytes = bytes;
  pending = null;
  $('download').disabled = false;
  render(verdict);
  $('status').textContent = 'Complete. Every evaluated placement and failure combination passed independent replay.';
}

$('run').onclick = async () => {
  viewScope.next();
  pending = null;
  busy(true);
  $('results').hidden = true;
  $('download').disabled = true;
  $('tamper-result').textContent = '';
  report = null; checkedBytes = null;
  try {
    const host = await ready();
    $('status').textContent = 'Deriving shared failures, exploring placements and building exact repair budgets…';
    const bytes = await host.executeReadout('storage-placement-run', new Uint8Array(), 1, undefined, LIMIT);
    $('status').textContent = 'Replaying the complete panel with the independent consumer…';
    await accept(bytes);
  } catch (error) { $('status').textContent = `Stopped: ${error.message}`; }
  finally { busy(false); }
};

$('stop').onclick = () => { session?.close('Stopped by user'); $('status').textContent = 'Stopped by user.'; };
$('open').onchange = async () => {
  const importEpoch = viewScope.next(), file = $('open').files[0];
  pending = null;
  $('check').disabled = true;
  report = null; checkedBytes = null;
  $('results').hidden = true;
  $('download').disabled = true;
  if (!file) return;
  if (file.size > LIMIT) { $('status').textContent = 'Saved panel exceeds the 8 MiB input limit.'; return; }
  try {
    const bytes = await file.arrayBuffer();
    if (!viewScope.accepts(importEpoch)) return;
    pending = new Uint8Array(bytes);
    $('check').disabled = false;
    $('status').textContent = 'Saved panel loaded for inspection. Select Check saved panel to verify it; no placement search will run.';
  } catch (error) {
    if (viewScope.accepts(importEpoch)) $('status').textContent = `Panel rejected: ${error.message}`;
  }
};
$('check').onclick = async () => {
  busy(true);
  try { await accept(pending); }
  catch (error) { $('status').textContent = `Panel rejected: ${error.message}`; }
  finally { busy(false); }
};
$('download').onclick = () => {
  if (!checkedBytes) return;
  const url = URL.createObjectURL(new Blob([checkedBytes], {type:'application/json'}));
  const link = document.createElement('a');
  link.href = url; link.download = 'storage-placement-panel.json'; link.click();
  URL.revokeObjectURL(url);
};

const loss = p => p.single_losses + p.pair_losses;
const names = mask => Array.from({length:16}, (_,e)=>e).filter(e=>mask & (1<<e)).map(e=>{
  const kinds = ['Host','Rack','Power','Switch'];
  const targets = [[0,9,18,27],[0,2,4,6],[0,1,2,3],[0,1,2,3]];
  return `${kinds[e>>2]} ${targets[e>>2][e%4]}`;
}).join(' + ');
const popcount = mask => { let count=0; for (;mask;mask&=mask-1) count++; return count; };

function render(verdict) {
  $('results').hidden = false;
  $('summary').textContent = `${report.placements.length} placements checked against ${verdict.event_evaluations.toLocaleString()} placement–event cases. ${report.front.length} placements lie on the evaluated front.`;
  $('verification').textContent = `Passed: ${verdict.membership_rows} certified event-to-disk memberships, all placement results, original helper witnesses and the evaluated front.`;
  $('integrity').textContent = `Inventory SHA-256: ${hex(report.input_sha256[0])}. Event catalog: ${hex(report.input_sha256[1])}.`;
  $('placement').replaceChildren(...report.placements.map((p,i)=>new Option(`Placement ${i+1} · ${loss(p)} losses · ${p.worst_cross ?? 'unobserved'} cross-rack`,String(i))));
  $('placement').value = String(report.front[0] ?? 0);
  $('placement').onchange = renderPlacement;
  drawFront(); renderPlacement();
}

function drawFront() {
  const svg = $('front'), ns = 'http://www.w3.org/2000/svg';
  svg.replaceChildren();
  const element = (tag, attrs, text) => {
    const node = document.createElementNS(ns, tag);
    for (const [key,value] of Object.entries(attrs)) node.setAttribute(key,String(value));
    if (text !== undefined) node.textContent = text;
    svg.append(node); return node;
  };
  const maxLoss = Math.max(1,...report.placements.map(loss));
  const maxCross = Math.max(1,...report.placements.map(p=>p.worst_cross ?? 0));
  element('path',{d:'M55 20V245H460',fill:'none',stroke:'currentColor'});
  element('text',{x:55,y:284,'font-size':12},'Data-losing event sets (of 136)');
  element('text',{x:20,y:12,'font-size':12},'Worst minimum cross-rack reads');
  for (let tick=0;tick<=4;tick++) {
    element('text',{x:55+tick*100,y:262,'font-size':11,'text-anchor':'middle'},Math.round(tick*maxLoss/4));
    element('text',{x:46,y:249-tick*52.5,'font-size':11,'text-anchor':'end'},Math.round(tick*maxCross/4));
  }
  report.placements.forEach((p,i)=>{
    if (p.worst_cross === null) return;
    const selected = report.front.includes(i);
    const circle = element('circle',{cx:55+loss(p)/maxLoss*400,cy:245-p.worst_cross/maxCross*210,r:selected?7:5,class:selected?'point best':'point',tabindex:0,role:'button','aria-label':`Placement ${i+1}: ${loss(p)} data-losing combinations, ${p.worst_cross} cross-rack reads`});
    const title = document.createElementNS(ns,'title'); title.textContent = circle.getAttribute('aria-label'); circle.append(title);
    const select = () => { $('placement').value = String(i); renderPlacement(); };
    circle.onclick = select; circle.onkeydown = e => { if(e.key==='Enter'||e.key===' '){e.preventDefault();select();} };
  });
}

function renderPlacement() {
  const p = report.placements[Number($('placement').value)];
  $('selected').textContent = `${p.single_losses} single-event losses + ${p.pair_losses} two-event losses = ${loss(p)} data-losing combinations. Worst minimum repair: ${p.worst_cross ?? 'no recoverable observation'} cross-rack reads. ${p.reference_refusals} recoverable combinations exceed the reference budget.`;
  $('racks').replaceChildren(...Array.from({length:8},(_,r)=>{
    const box=document.createElement('div'); box.className='rack'; box.textContent=`Rack ${r}`;
    const hosts=document.createElement('div'); hosts.className='hosts';
    for(let t=0;t<4;t++){const h=r*4+t, cell=document.createElement('span');cell.className='host'+(p.hosts.includes(h)?' selected':'');cell.textContent=String(h);cell.title=`Host ${h} · eight disks · power ${t} · switch ${(r+Math.floor(t/2))%4}`;hosts.append(cell);}
    box.append(hosts);return box;
  }));
  $('events').replaceChildren(...p.outcomes.map(o=>{
    const tr=document.createElement('tr');
    for(const text of [names(o.events),popcount(o.failed),o.cross===255?'Data loss':o.cross,o.cross===255?'—':o.reference_refused?'Insufficient bandwidth':'Fits']) {const td=document.createElement('td');td.textContent=String(text);tr.append(td);}
    return tr;
  }));
  $('event').replaceChildren(...p.outcomes.map((o,i)=>new Option(names(o.events),String(i))));
  $('event').onchange=renderEvent; renderEvent();
}

function renderEvent() {
  const p=report.placements[Number($('placement').value)],o=p.outcomes[Number($('event').value)];
  $('event-summary').textContent = o.cross===255?`${names(o.events)} erases ${popcount(o.failed)} shards. Fewer than four survive: the data is lost.`:`${names(o.events)} erases ${popcount(o.failed)} shards. Minimum cross-rack repair is ${o.cross} whole-shard reads.`;
  const f=popcount(o.failed);
  $('repair').replaceChildren();
  if(o.cross===255)return;
  const list=document.createElement('ul');
  for(let i=0;i<f;i++){const item=document.createElement('li');item.textContent=`Replacement disk ${o.replacements[i]} reads original shards ${o.helpers[i].join(', ')}.`;list.append(item);}
  if(!f){const text=document.createElement('p');text.textContent='No source shard is affected; no repair reads are needed.';$('repair').append(text);}else $('repair').append(list);
}

$('tamper').onclick = async () => {
  if (!report) return;
  busy(true);
  try {
    const variants = [
      ['placement',p=>{p.placements[0].hosts[7]=31;}],
      ['failure-domain membership',p=>{p.domains.membership[0][1]^=1;}],
      ['repair optimum',p=>{const o=p.placements[0].outcomes.find(o=>o.cross<255);o.cross++;}],
      ['event coverage',p=>{p.placements[0].outcomes.pop();}],
    ];
    for (const [name,alter] of variants) {
      const copy=structuredClone(report);alter(copy);
      let rejected=false;
      try {await checkBytes(encoder.encode(JSON.stringify(copy)));}
      catch(error){if(error.status===1)rejected=true;else throw error;}
      if(!rejected)throw Error(`Altered ${name} was accepted`);
    }
    $('tamper-result').textContent='Rejected all four altered copies: placement, failure-domain membership, repair optimum and event coverage.';
  } catch(error) { $('tamper-result').textContent=`Check failed: ${error.message}`; }
  finally { busy(false); }
};
window.addEventListener('pagehide',()=>session?.close());
