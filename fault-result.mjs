// Cold result admission. This validates evidence; it does not search for answers.
const count = value => typeof value === 'string' && /^[0-9]+$/.test(value);
export function validateFaultSearch(r,{source,sourceHash,radius,shard,shards,budget}){
 const n=source.faults.length,expected=shard<n?Math.floor((n-1-shard)/shards)+1:0;
 if(r.schema!=='fault-search-result.v1'||r.source_sha256!==sourceHash||r.radius!==radius||r.shard!==shard||r.shards!==shards||!Number.isSafeInteger(r.roots)||r.roots<0||r.roots>expected||!['exhausted','found','work-limit'].includes(r.status)||!count(r.candidates)||BigInt(r.candidates)>BigInt(budget)||!Array.isArray(r.witness))throw Error('Invalid bound search response');
 if(r.status==='exhausted'&&r.roots!==expected)throw Error('Incomplete shard coverage');
 if(r.status==='found'){
  if(!r.witness.length||r.witness.length>radius||new Set(r.witness).size!==r.witness.length)throw Error('Invalid witness shape');
  const ds=new Set(),ls=new Set(),toggle=(set,id)=>set.has(id)?set.delete(id):set.add(id);
  for(const id of r.witness){if(!Number.isSafeInteger(id)||id<0||id>=n)throw Error('Invalid witness fault');for(const d of source.faults[id].detectors)toggle(ds,d);for(const l of source.faults[id].logicals)toggle(ls,l);}
  if(ds.size||!ls.size)throw Error('Witness parity replay failed');
 }else if(r.witness.length)throw Error('Unexpected witness');
 return r;
}
export function validateFaultExclusion(r,{sourceHash,radius,roots}){
 if(r.schema!=='independent-fault-exclusion.v1'||r.source_sha256!==sourceHash||r.radius!==radius||typeof r.excluded!=='boolean'||!Number.isSafeInteger(r.roots_checked)||r.roots_checked<0||r.roots_checked>roots||!count(r.states)||r.excluded&&r.roots_checked!==roots)throw Error('Invalid verification binding or coverage');
 return r;
}
export function validateFaultCompletion(completedAt,timeOrigin,raceOrigin){
 const elapsed=completedAt-timeOrigin-raceOrigin;
 if(!Number.isFinite(completedAt)||!Number.isFinite(elapsed)||elapsed<0)throw Error('Invalid worker completion clock');
 return elapsed;
}

export function validateFaultProgress(p,{run,radius,shard,shards,total,work,completed}){
 for(const s of [...(p.history??[]),p]){
  if(s.run!==run||s.radius!==radius||s.shard!==shard||s.shards!==shards||!count(s.total_roots)||BigInt(s.total_roots)!==BigInt(total)||!count(s.work_units)||!count(s.completed_roots))throw Error('Search checkpoint binding');
  const next=Number(s.work_units),roots=Number(s.completed_roots);
  if(!Number.isSafeInteger(next)||!Number.isSafeInteger(roots)||next<work||roots<completed||roots>total)throw Error('Nonmonotone search progress');
  work=next;completed=roots;
 }
 return p;
}
