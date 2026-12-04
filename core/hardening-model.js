// Frozen-model admission and coverage semantics; all gate effects are declared.
import { ACCOUNTS, EDITS, INPUTS, nameIndex, repairObligations, source } from './access-model.js';
import { hex } from './datalog-client.js';
import { preparedRequest, SOURCE_OFFSET } from './datalog-source.js';
import { cheapestRoute } from './escalation-model.js';

export const MANIFEST_SHA = '946a8d4fd761d6a0afae110ed8f2574aa80d3fc2127d0ca55b81946eef904ded';
export const INFINITY = 0xffffffff;
const encoder = new TextEncoder(), decoder = new TextDecoder('utf-8', { fatal: true });
export const require = (ok, message) => { if (!ok) throw Error(message); };
export const digest = async bytes => hex(new Uint8Array(await crypto.subtle.digest('SHA-256', bytes)));
export const size = mask => Array.from({length:8},(_,i)=>Number(Boolean(mask & (1<<i)))).reduce((a,b)=>a+b,0);
export const masks = () => Array.from({length:256},(_,i)=>i).filter(mask=>size(mask)<=3).sort((a,b)=>size(a)-size(b)||a-b);
export const sameBytes = (a,b) => a.length === b.length && a.every((v,i)=>v===b[i]);

/** No claimed identity is accepted until it equals the independently pinned bytes. */
export async function loadInputs(fetcher = fetch) {
  const read = async name => { const response=await fetcher(new URL(`hardening/${name}`,import.meta.url)); require(response.ok,`Missing frozen ${name}`); return new Uint8Array(await response.arrayBuffer()); };
  const bytes=await read('manifest.json');
  require(await digest(bytes)===MANIFEST_SHA,'Hardening manifest differs from the approved synthetic model');
  const manifest=JSON.parse(decoder.decode(bytes)), links=await read(manifest.graph.links_file), sourceBytes=await read(manifest.graph.source_file);
  require(await digest(links)===manifest.graph.links_sha256 && await digest(sourceBytes)===manifest.graph.source_sha256,'Frozen graph file identity differs');
  const together=new Uint8Array(links.length+sourceBytes.length);together.set(links);together.set(sourceBytes,links.length);
  require(await digest(together)===manifest.graph.sha256,'Frozen graph identity differs');
  const lines=decoder.decode(links).trimEnd().split('\n');
  require(lines.length===manifest.graph.links,'Frozen graph row count differs');
  for (const gate of manifest.gates) require(lines.filter(line=>line===gate.link.join('\t')).length===1,'A synthetic gate must name one original link');
  return {manifest,bytes,links,sourceBytes,lines};
}

/** Resolve the frozen original facts and immutable obligations, without edits. */
export async function admitOrganisation(org, manifest) {
  require(ACCOUNTS===manifest.access.accounts_requested && org.users===manifest.access.accounts && org.names.length===manifest.access.domain && org.maxRows===manifest.access.max_rows && org.required.length/2===manifest.access.required_pairs,'Access organisation shape differs');
  const names=nameIndex(org), offsets=new Map();let first=1;
  for (const relation of INPUTS) {offsets.set(relation,first);first+=org.relations[relation].length/2;}
  for (const edit of manifest.edits) {
    require(EDITS[edit.bit].relation===edit.relation && EDITS[edit.bit].tuple.join('\0')===edit.tuple.join('\0'),'Named edit differs');
    const column=org.relations[edit.relation], ids=[];
    for(let i=0;i<column.length;i+=2)if(column[i]===names.get(edit.tuple[0])&&column[i+1]===names.get(edit.tuple[1]))ids.push(offsets.get(edit.relation)+i/2);
    require(ids.length===1&&ids[0]===edit.fact_id,'Edit does not name its unique original fact');
  }
  const obligations=repairObligations(org,manifest.access.source_id);
  require(await digest(encoder.encode(JSON.stringify(obligations)))===manifest.access.obligations_sha256,'Required access obligations differ');
}
export function accessSource(org, manifest, mask) {
  require(Number.isInteger(mask)&&mask>=0&&mask<256&&size(mask)<=3,'Plan outside frozen search');
  const ids=manifest.edits.filter(edit=>mask&(1<<edit.bit)).map(edit=>edit.fact_id).sort((a,b)=>a-b);
  return source(org,{kind:'fact-ids',ids});
}
export const accessBytes = src => preparedRequest(src).slice(SOURCE_OFFSET);
export function editedLinks(inputs, mask) {
  const removed=new Set(inputs.manifest.gates.filter(gate=>gate.facts_present.some(bit=>mask&(1<<bit))).map(gate=>gate.link.join('\t')));
  return encoder.encode(inputs.lines.filter(line=>!removed.has(line)).join('\n')+'\n');
}
export function stepsFromColumns(columns) {
  const steps=[];for(let i=0;i<columns.length;i+=3)steps.push({from:columns[i],to:columns[i+1],hours:columns[i+2]});return steps;
}
export function failingPath(steps, costs, target) {
  return cheapestRoute(costs,steps.map(step=>step.hours),target,{steps,start:0,nodes:costs.length});
}
export function checkPath(steps, path, target, threshold) {
  require(Array.isArray(path)&&path.length>=1&&path.length<=2049&&path[0]===0&&path.at(-1)===target,'Attack path endpoints or bound differ');
  let cost=0;
  for(let i=1;i<path.length;i++) {const weights=steps.filter(step=>step.from===path[i-1]&&step.to===path[i]).map(step=>step.hours);require(weights.length>0,'Attack path uses an absent or gated link');cost+=Math.min(...weights);}
  require(cost<threshold,'Attack path does not refute the threshold');
}
export const rank = (a,b) => size(a.mask)-size(b.mask)||Math.min(...b.costs)-Math.min(...a.costs)||a.mask-b.mask;
/** A refusal remains unknown and never covers a cheaper plan. */
export function coverage(rows) {
  const counts=[0,0,0,0], seen=new Set();
  for(const row of rows){require(masks().includes(row.mask)&&!seen.has(row.mask),'Duplicate or inadmissible plan');seen.add(row.mask);if(row.status==='checked')counts[size(row.mask)]++;else require(row.status==='refused','Unknown plan disposition');}
  return counts;
}
export function minimality(mask, counts, rows) { return counts.slice(0,size(mask)).every((n,i)=>n===[1,8,28,56][i]) && !rows.some(row=>row.status==='checked'&&row.feasible&&size(row.mask)<size(mask)); }
