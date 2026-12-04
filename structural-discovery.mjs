// Cold source discovery over finite independent choice blocks with additive,
// nonnegative resource use and equal benefit within each block. No fixture IDs,
// expected answers, batch counts or preferred partition are inputs.
const vectorKey=v=>v.join(',');
const le=(a,b)=>a.every((x,i)=>x<=b[i]);
// Recognition is a proposal only. The provider independently checks the entire
// actual source and workspace domain before admitting a representation switch.
export function proposeAllocationRepresentation(model){
 const proposal={kind:'allocation-budget-surface.v1'};
 try{admitAllocationRepresentation(model,model.capacities,proposal);return proposal;}catch{return null;}
}
// Independent of native recognition and of supplied shape/cost claims. This
// verifies applicability only; it does not verify an arbitrary DP answer table.
export function admitAllocationRepresentation(model,capacities,proposal){
 if(proposal?.kind!=='allocation-budget-surface.v1'||Object.keys(proposal).length!==1||model?.kind!=='resource-allocation')throw Error('Invalid representation proposal');
 const f=model.families,d=capacities?.length,uint=x=>Number.isInteger(x)&&x>=0&&x<=0xffffffff;
 if(!Array.isArray(capacities)||d<1||d>16||capacities.some(x=>!uint(x))||!Array.isArray(f)||!f.length||f.length>4096||f.some(g=>!Array.isArray(g)||!g.length||g.length>255||g.some(o=>!Array.isArray(o)||o.length!==d||o.some(x=>!uint(x)))))throw Error('Unsupported representation source');
 const varying=[];for(let r=0;r<d;r++)if(!f.every(g=>g.every(o=>o[r]===f[0][0][r])))varying.push(r);
 if(varying.length>2)throw Error('Too many varying dimensions');
 const cells=varying.reduce((n,r)=>n*(capacities[r]+1),1),choices=cells*f.length;
 if(!Number.isSafeInteger(cells)||cells>2000000||choices>32000000)throw Error('Representation workspace limit');
 let updates=0;for(const g of f)for(const o of g)updates+=varying.reduce((n,r)=>n*Math.max(0,capacities[r]-o[r]+1),1);
 const generalCells=varying.reduce((n,r)=>f.reduce((sum,g)=>sum+Math.max(...g.map(o=>o[r])),0)>capacities[r]?n*(capacities[r]+1):n,1);
 return {varying_dimensions:varying.length,cells,estimated_surface_updates:updates,estimated_general_scan:generalCells*(f.reduce((n,g)=>n+g.length,0)+f.length),workspace_bytes:choices+4*cells+4*(d+f.length)};
}
function source(model){
 const {families,dimensions,readout}=model;
 if(!['max-cardinality','feasibility','monotone-cost'].includes(readout)||!Number.isInteger(dimensions)||dimensions<1||dimensions>64||!Array.isArray(families)||families.length>4096)throw Error('Unsupported choice semantics');
 if(families.some(f=>!Array.isArray(f)||!f.length||f.length>4096||f.some(v=>v.length!==dimensions||v.some(x=>!Number.isSafeInteger(x)||x<0))))throw Error('Invalid additive choice source');
 if(families.reduce((n,f)=>n+f.length*f.length,0)>2000000)throw Error('Structural discovery comparison budget exceeded');
 return families;
}
export function discoverStructure(model){
 const families=source(model),removals=[],buckets=new Map();
 families.forEach((options,block)=>{
  options.forEach((value,option)=>{
   // A canonical minimal dominator avoids replacement cycles and gives a
   // source-independent deterministic representative when vectors coincide.
   const candidates=options.map((v,i)=>({v,i})).filter(({v,i})=>i!==option&&le(v,value)&&(v.some((x,r)=>x<value[r])||i<option));
   candidates.sort((a,b)=>a.v.reduce((n,x)=>n+x,0)-b.v.reduce((n,x)=>n+x,0)||a.i-b.i);
   if(candidates.length)removals.push({block,option,replacement:candidates[0].i});
  });
  const key=[...new Set(options.map(vectorKey))].sort().join(';');
  if(!buckets.has(key))buckets.set(key,[]);buckets.get(key).push(block);
 });
 return {kind:'additive-choice-structure.v1',removals,classes:[...buckets.values()]};
}
// Independent admission does not call the proposer or trust its buckets, score,
// or representative policy. It checks every deletion and every class member.
export function admitStructure(model,proposal){
 const families=source(model);
 if(proposal?.kind!=='additive-choice-structure.v1'||!Array.isArray(proposal.removals)||!Array.isArray(proposal.classes))throw Error('Invalid structural proposal');
 const removed=new Set(),replacement=new Map();
 for(const r of proposal.removals){
  if(![r.block,r.option,r.replacement].every(Number.isInteger)||r.option===r.replacement)throw Error('Invalid replacement');
  const options=families[r.block],a=options?.[r.option],b=options?.[r.replacement],key=`${r.block}:${r.option}`;
  if(!a||!b||removed.has(key))throw Error('Unknown or repeated option');
  for(let d=0;d<model.dimensions;d++)if(b[d]>a[d])throw Error('Replacement consumes more resource');
  removed.add(key);replacement.set(key,r.replacement);
 }
 for(const r of proposal.removals){let i=r.option;const seen=new Set();while(removed.has(`${r.block}:${i}`)){if(seen.has(i))throw Error('Replacement cycle');seen.add(i);i=replacement.get(`${r.block}:${i}`);}}
 const seen=new Set();
 for(const group of proposal.classes){
  if(!Array.isArray(group)||!group.length)throw Error('Empty equivalence class');
  for(const block of group){
   if(!Number.isInteger(block)||!families[block]||seen.has(block))throw Error('Classes must partition source blocks');seen.add(block);
   const first=families[group[0]],other=families[block];
   const included=(a,b)=>a.every(v=>b.some(w=>v.every((x,r)=>x===w[r])));
   if(!included(first,other)||!included(other,first))throw Error('Non-equivalent choice blocks');
  }
 }
 if(seen.size!==families.length)throw Error('Missing source block');
 const blockCount=families.length;
 const lift=Object.freeze(families.map((options,block)=>Object.freeze(options.map((_,i)=>i).filter(i=>!removed.has(`${block}:${i}`)))));
 if(lift.some(v=>!v.length))throw Error('No retained option');
 const reduced=Object.freeze(families.map((options,b)=>Object.freeze(lift[b].map(i=>Object.freeze([...options[i]])))));
 return Object.freeze({families:reduced,lift,classes:Object.freeze(proposal.classes.map(g=>Object.freeze([...g]))),removed:removed.size,
  liftWitness:choices=>{if(choices.length!==blockCount)throw Error('Wrong witness length');return choices.map((choice,b)=>{if(choice===null)return null;if(!Number.isInteger(choice)||lift[b][choice]===undefined)throw Error('Invalid reduced witness');return lift[b][choice];});}});
}

// General bounded integer-relation search. The supplied evolution policy sees
// only coefficient vectors and residual scores, never an expected relation.
export function* discoverIntegerRelations(rows,propose,{bound=4,beam=12,generations=20,sampleLimit=64}={}){
 if(!Array.isArray(rows)||!rows.length||rows.length>65536||!Number.isInteger(bound)||bound<1||bound>16)throw Error('Invalid relation source');
 const width=rows[0].length;if(width<2||width>8||rows.some(row=>row.length!==width||row.some(x=>!Number.isSafeInteger(x))))throw Error('Invalid finite feature table');
 const stride=Math.max(1,Math.floor(rows.length/sampleLimit)),sample=rows.filter((_,i)=>i%stride===0);
 for(let target=0;target<width;target++){
  if(rows.every(row=>row[target]===rows[0][target]))continue;
  const predictors=Array.from({length:width},(_,i)=>i).filter(i=>i!==target),observations=[],seen=new Set();let candidates=[predictors.map(()=>bound)];
  for(let generation=0;generation<generations&&candidates.length;generation++){
   for(const point of candidates){
    if(point.length!==predictors.length||point.some(x=>!Number.isInteger(x)||x<0||x>2*bound))throw Error('Invalid coefficient proposal');
    const key=point.join(',');if(seen.has(key))continue;seen.add(key);
    const coefficients=point.map(x=>x-bound),exactCoefficients=coefficients.map(BigInt),residual=row=>BigInt(row[target])-predictors.reduce((n,column,i)=>n+exactCoefficients[i]*BigInt(row[column]),0n);
    const error=sample.reduce((n,row)=>{const r=residual(row);return n+(r<0n?-r:r);},0n);
    // The optimizer's bounded score may saturate; equality admission never does.
    const score=Number(error>BigInt(Number.MAX_SAFE_INTEGER)?BigInt(Number.MAX_SAFE_INTEGER):error);observations.push({point:[...point],score:-score});
    if(error===0n&&rows.every(row=>residual(row)===0n))yield {target,predictors,coefficients,generation,evaluated:seen.size,sourceRows:rows.length};
   }
   observations.sort((a,b)=>b.score-a.score);
   candidates=propose({bounds:predictors.map(()=>2*bound),observations:observations.slice(0,64),beam});
  }
 }
}

// Complete, bounded novelty fallback for an integer proposal grammar. Ranking
// uses proximity to high-fitness observations; seen candidates cannot starve
// exploration. Empty means the declared finite grammar is exhausted.
export function unseenIntegerProposals(bounds,observations,seen,beam=12){
 if(!Array.isArray(bounds)||!bounds.length||bounds.length>8||bounds.some(x=>!Number.isInteger(x)||x<0)||bounds.reduce((n,x)=>n*(x+1),1)>1000000||!Number.isInteger(beam)||beam<1||beam>64)throw Error('Invalid finite proposal grammar');
 const count=bounds.reduce((n,x)=>n*(x+1),1),leaders=[...observations].sort((a,b)=>b.score-a.score).slice(0,beam),best=[];
 for(let code=0;code<count;code++){
  let rest=code;const point=bounds.map(b=>{const x=rest%(b+1);rest=Math.floor(rest/(b+1));return x;});if(seen.has(point.join(',')))continue;
  let distance=Infinity;for(let rank=0;rank<leaders.length;rank++)distance=Math.min(distance,point.reduce((n,x,i)=>n+Math.abs(x-leaders[rank].point[i]),0)*(beam+1)+rank);
  if(!leaders.length)distance=0;best.push({point,distance,code});best.sort((a,b)=>a.distance-b.distance||a.code-b.code);if(best.length>beam)best.pop();
 }
 return best.map(entry=>entry.point);
}
