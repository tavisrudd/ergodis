// Cold, bounded theorem synthesis over resource-allocation source models.
// Grammar: sum of resource covers, optionally partitioned and count-capped.
// Proposer and checker are separate: no score, baseline answer or family name
// can discharge the checker's per-option charging obligation.
export function proposeCover(model, genome) {
  const [partition, mask, quantize] = genome;
  if (![0,1,2,3].includes(partition) || !Number.isInteger(mask) || mask<1 || mask>7 || ![0,1].includes(quantize)) throw Error('Invalid theorem genome');
  const buckets = new Map();
  model.families.forEach((options, job) => {
    const eligible = options.map(v => v.reduce((m,x,r) => m | (x>0 && (mask&(1<<r)) ? 1<<r : 0), 0)).sort();
    const key = partition===0 ? 'all jobs' : partition===1 ? [...new Set(eligible)].join(',') : partition===2 ? options.map(v=>v.join(',')).join(';') : eligible.every(bits=>bits!==0)?'bottleneck':'outside';
    if (!buckets.has(key)) buckets.set(key, []);
    buckets.get(key).push(job);
  });
  const groups = [...buckets.entries()].map(([key,jobs]) => {
    const terms=[];
    for(let r=0;r<3;r++) if((partition===3&&key==='outside'?7:mask)&(1<<r)) {
      const loads=jobs.flatMap(j=>model.families[j].map(v=>v[r])).filter(x=>x>0);
      if(loads.length) terms.push({resource:r, quantum:quantize?Math.min(...loads):1});
    }
    return {jobs,terms,capped:partition>0};
  });
  return {kind:'partition-resource-cover.v1',genome:[...genome],groups};
}

export function admitCover(model, proposal) {
  if(model.kind!=='resource-allocation'||model.capacities.length!==3||!model.families.length||model.families.length>4096)throw Error('Unsupported cover domain');
  for(const options of model.families)if(!options.length||options.some(v=>v.length!==3||v.some(x=>!Number.isInteger(x)||x<0||x>0xffffffff)))throw Error('Invalid resource options');
  if(proposal.kind!=='partition-resource-cover.v1'||!Array.isArray(proposal.groups)||!proposal.groups.length||proposal.groups.length>model.families.length)throw Error('Invalid cover theorem');
  const seen=new Set(),groups=[];
  for(const group of proposal.groups){
    if(!Array.isArray(group.jobs)||!group.jobs.length||!Array.isArray(group.terms)||group.terms.length>3||typeof group.capped!=='boolean')throw Error('Invalid cover group');
    const resources=new Set();
    for(const {resource,quantum} of group.terms){
      if(!Number.isInteger(resource)||resource<0||resource>2||resources.has(resource)||!Number.isInteger(quantum)||quantum<1||quantum>0xffffffff)throw Error('Invalid charging term');
      resources.add(resource);
    }
    for(const job of group.jobs){
      if(!Number.isInteger(job)||job<0||job>=model.families.length||seen.has(job))throw Error('Jobs must form a disjoint partition');
      seen.add(job);
      for(let option=0;option<model.families[job].length;option++){
        const load=model.families[job][option];
        if(!group.terms.some(t=>load[t.resource]>=t.quantum)){
          const error=Error(`Job ${job+1}, option ${option+1} escapes every proposed resource charge`);
          error.counterexample={job,option,load:[...load]};throw error;
        }
      }
    }
    groups.push(Object.freeze({jobs:Object.freeze([...group.jobs]),terms:Object.freeze(group.terms.map(t=>Object.freeze({...t}))),capped:group.capped}));
  }
  if(seen.size!==model.families.length)throw Error('The partition omits jobs');
  const upper=capacities=>{
    if(capacities.length!==3||capacities.some(x=>!Number.isInteger(x)||x<0||x>0xffffffff))throw Error('Invalid capacity query');
    return groups.reduce((total,g)=>{
      const slots=g.terms.reduce((n,t)=>n+Math.floor(capacities[t.resource]/t.quantum),0);
      return total+(g.capped?Math.min(g.jobs.length,slots):slots);
    },0);
  };
  return Object.freeze({groups:Object.freeze(groups),upper,excludes:(capacities,target)=>upper(capacities)<target});
}

export function coverFormula(proposal,names=['CPU','GPU','Transfer']){
  return 'completed jobs ≤ '+proposal.groups.map(g=>{
    const sum=g.terms.map(t=>t.quantum===1?names[t.resource]:`⌊${names[t.resource]} / ${t.quantum}⌋`).join(' + ');
    return g.capped?`min(${g.jobs.length}, ${sum})`:`(${sum})`;
  }).join(' + ');
}
