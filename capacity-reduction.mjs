// Cold finite-design admission. Nonnegative load vectors imply every target-size
// selection costs at least the sum of its target cheapest per-demand minima.
function validated(model,target,weights){
 if(model.kind!=='resource-allocation'||!Array.isArray(model.families)||!Number.isInteger(target)||target<0||target>model.families.length||weights.length!==model.capacities.length||weights.some(w=>!Number.isInteger(w)||w<0||w>8))throw Error('Invalid bound domain');
 for(const options of model.families)if(!options.length||options.some(v=>v.length!==weights.length||v.some(x=>!Number.isInteger(x)||x<0||x>0xffffffff)))throw Error('Invalid nonnegative resource options');
}
export function proposeBound(model,target,weights){
 validated(model,target,weights);
 const minima=model.families.map(options=>Math.min(...options.map(option=>option.reduce((s,x,i)=>s+x*weights[i],0)))).sort((a,b)=>a-b);
 return {weights:[...weights],required:minima.slice(0,target).reduce((s,x)=>s+x,0)};
}

// Unit-total-resource objective, matching the capacity-fit provider contract.
// Its coefficient vector dominates every nonnegative subvector in [0,1]^d.
// This proposes family charges; native admission still checks every option.
export function proposeFitCharges(model,weights=Array(model.capacities.length).fill(1)){
 validated(model,0,weights);
 if(weights.some(w=>w>1))throw Error('Weights exceed unit objective coefficients');
 return {weights:[...weights],charges:model.families.map(options=>Math.min(...options.map(option=>option.reduce((sum,x,r)=>sum+x*weights[r],0))))};
}
export function admitBound(model,target,proposal){
 validated(model,target,proposal.weights);
 // Recompute the obligation from original options, not a proposer score or label.
 const minima=[];
 for(const family of model.families){let least=Infinity;for(const option of family){let sum=0;for(let i=0;i<option.length;i++)sum+=proposal.weights[i]*option[i];least=Math.min(least,sum);}minima.push(least);}
 minima.sort((a,b)=>a-b);let required=0;for(let i=0;i<target;i++)required+=minima[i];
 if(required!==proposal.required||!Number.isSafeInteger(required))throw Error('Reduction bound failed admission');
 const weights=Object.freeze([...proposal.weights]);
 const budget=capacities=>{if(capacities.length!==weights.length||capacities.some(x=>!Number.isInteger(x)||x<0||x>0xffffffff))throw Error('Invalid capacity query');const total=capacities.reduce((sum,x,i)=>sum+x*weights[i],0);if(!Number.isSafeInteger(total))throw Error('Capacity arithmetic overflow');return total;};
 return Object.freeze({weights,required,excludes:capacities=>budget(capacities)<required,upper(capacities){const available=budget(capacities);let total=0,count=0;for(const cost of minima){if(total+cost>available)break;total+=cost;count++;}return count;}});
}

// Generalization from this solve's exact observations, never the control arm.
export function proposeRegions(observations,next){
 const le=(a,b)=>a.every((v,i)=>v<=b[i]);
 return observations.filter(p=>p.scheduled===next.scheduled&&(le(p.capacity,next.capacity)||le(next.capacity,p.capacity))).map(p=>({kind:'capacity-plateau.v1',lower:le(p.capacity,next.capacity)?p.index:next.index,upper:le(p.capacity,next.capacity)?next.index:p.index}));
}
export function admitRegion(model,grid,answers,proposal){
 if(proposal.kind!=='capacity-plateau.v1'||!Number.isInteger(proposal.lower)||!Number.isInteger(proposal.upper))throw Error('Invalid capacity region');
 if(model.kind!=='resource-allocation'||model.families.some(f=>!f.length||f.some(o=>o.length!==model.capacities.length||o.some(x=>!Number.isSafeInteger(x)||x<0))))throw Error('Unsupported monotone source');
 const lo=grid[proposal.lower],hi=grid[proposal.upper],answer=answers[proposal.lower];
 if(!lo||!hi||!Number.isInteger(answer)||answer!==answers[proposal.upper]||!lo.every((x,r)=>x<=hi[r]))throw Error('Region endpoints are not equally solved ordered capacities');
 return {scheduled:answer,contains:capacity=>capacity.length===lo.length&&capacity.every((x,r)=>Number.isSafeInteger(x)&&lo[r]<=x&&x<=hi[r])};
}

// An exact answer at a componentwise upper point can bracket many later queries.
// Rank by potential coverage only; no answer, target optimum or fixture label is
// available to this acquisition policy. The probe itself is an ordinary solve.
export function proposeCapacityProbe(grid){
 if(!Array.isArray(grid)||!grid.length||grid.length>4096||grid.some(c=>c.length!==grid[0].length||c.some(x=>!Number.isSafeInteger(x)||x<0)))throw Error('Invalid capacity probe domain');
 let best=0,coverage=-1;
 for(let i=0;i<grid.length;i++){const covered=grid.reduce((n,c)=>n+Number(c.every((x,r)=>x<=grid[i][r])),0);if(covered>coverage){best=i;coverage=covered;}}
 return {index:best,potential_coverage:coverage};
}

// A feasible assignment is a lower bound, independently of the solver's claimed
// optimum. Replay original job identities and original option vectors, then copy
// them: subsequent mutation of a result must not change admitted evidence.
export function admitScheduleWitness(model,assignment){
 if(model.kind!=='resource-allocation'||!Array.isArray(model.capacities)||!Array.isArray(model.families)||!Array.isArray(assignment)||assignment.length>model.families.length)throw Error('Invalid schedule witness domain');
 const dimensions=model.capacities.length,seen=new Set(),total=Array(dimensions).fill(0),copy=[];
 if(!dimensions||dimensions>64)throw Error('Invalid witness dimensions');
 // Cold proof compilation, not subset optimization: retain recorded-order prefix
 // loads once. Every prefix is a subset of this independently replayed witness.
 const prefixes=new Float64Array(assignment.length*dimensions);
 for(const entry of assignment){
  const {demand,loads}=entry;
  if(!Number.isInteger(demand)||demand<0||demand>=model.families.length||seen.has(demand)||!Array.isArray(loads)||loads.length!==dimensions||loads.some(x=>!Number.isSafeInteger(x)||x<0))throw Error('Invalid witness demand or loads');
  if(!model.families[demand].some(option=>option.length===dimensions&&option.every((x,r)=>x===loads[r])))throw Error('Witness option absent from source');
  seen.add(demand);for(let r=0;r<dimensions;r++){total[r]+=loads[r];if(!Number.isSafeInteger(total[r]))throw Error('Witness sum overflow');}
  copy.push(Object.freeze({demand,loads:Object.freeze([...loads])}));prefixes.set(total,(copy.length-1)*dimensions);
 }
 Object.freeze(total);Object.freeze(copy);
 return Object.freeze({scheduled:copy.length,loads:total,assignment:copy,fits(capacity){return Array.isArray(capacity)&&capacity.length===dimensions&&capacity.every((x,r)=>Number.isSafeInteger(x)&&x>=total[r]);},
  prefixFits(count,capacity){return Number.isInteger(count)&&count>=0&&count<=copy.length&&Array.isArray(capacity)&&capacity.length===dimensions&&capacity.every((x,r)=>Number.isSafeInteger(x)&&x>=(count?prefixes[(count-1)*dimensions+r]:0));}
 });
}

// Upper bounds enter through the independent source-rule admission boundary.
// This function never takes an alleged optimum or a score from the proposer.
export function closeCapacityQuery(model,capacity,witnesses,rules){
 let upper=model.families.length,upperEvidence=null;
 for(const rule of rules){const value=rule.upper(capacity);if(!Number.isSafeInteger(value)||value<0)throw Error('Invalid admitted upper bound');if(value<upper){upper=value;upperEvidence=rule.hash;}}
 let best=null;for(const candidate of witnesses)if(candidate.bound.fits(capacity)&&(!best||candidate.bound.scheduled>best.bound.scheduled))best=candidate;
 if(best?.bound.scheduled>upper)throw Error('Source bound contradicts replayed witness');
 if(best?.bound.scheduled===upper)return {scheduled:upper,witness:best.hash,upper:upperEvidence,rule:upperEvidence?'checked-source-upper-bound':'source-job-count'};
 // Removing jobs preserves nonnegative resource feasibility. A prefix supplies
 // only a lower bound: equality with the admitted upper bound is still required.
 // No control-arm answer, option search, or claim of optimal subset selection.
 const restricted=witnesses.find(candidate=>candidate.bound.scheduled>upper&&candidate.bound.prefixFits(upper,capacity));
 return restricted?{scheduled:upper,witness:restricted.hash,witness_prefix:upper,upper:upperEvidence,rule:'checked-witness-prefix-upper-bound'}:null;
}

// Cold compilation for a finite query domain: the pointwise minimum is the
// strongest conjunction of upper bounds. Each cell retains its winning checked
// proof. Dominated/equivalent rules add no runtime work on this domain.
export function compileCapacityBounds(model,grid){
 const dimensions=model.capacities.length,maximum=model.families.length;
 if(!Number.isSafeInteger(maximum)||maximum>0xffffffff||!Array.isArray(grid)||!grid.length||grid.length>4096||grid.some(c=>c.length!==dimensions||c.some(x=>!Number.isSafeInteger(x)||x<0||x>0xffffffff)))throw Error('Invalid bound compilation domain');
 const capacities=grid.map(c=>Object.freeze([...c])),upper=new Uint32Array(grid.length).fill(maximum),winner=new Int32Array(grid.length).fill(-1),rules=[];
 let dominated=0;
 return Object.freeze({
  add(rule){
   if(rules.length>=4096)throw Error('Bound compilation budget exhausted');
   const values=capacities.map(c=>rule.upper(c));if(values.some(x=>!Number.isSafeInteger(x)||x<0))throw Error('Invalid source upper bound');
   const index=rules.length;rules.push(rule);let improved=0;
   for(let i=0;i<upper.length;i++)if(values[i]<upper[i]){upper[i]=values[i];winner[i]=index;improved++;}
   if(!improved)dominated++;
   return {improved};
  },
  at(index){if(!Number.isInteger(index)||index<0||index>=upper.length)throw Error('Invalid compiled query');return {upper:upper[index],rule:winner[index]<0?null:rules[winner[index]]};},
  summary(){const active=[...new Set([...winner].filter(i=>i>=0))];return {domain_queries:upper.length,admitted_rules:rules.length,active_rules:active.length,active_evidence:active.map(i=>rules[i].hash),dominated_on_arrival:dominated,scope:'Exact finite-query upper envelope; not symbolic theorem closure'};}
 });
}
