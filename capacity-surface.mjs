// Exact finite multi-choice allocation surface for at most two varying resources.
// Uniform per-job coordinates impose cardinality ceilings. Source-derived only.
export function compileCapacitySurface(model,maxCapacities){
 const families=model.families,d=model.capacities.length,n=families.length;
 const uint=x=>Number.isSafeInteger(x)&&x>=0&&x<=0xffffffff;
 if(n>4096||maxCapacities.length!==d||!maxCapacities.every(uint)||families.some(f=>!Array.isArray(f)||!f.length||f.length>255||f.some(o=>o.length!==d||!o.every(uint))))throw Error('Invalid surface source');
 const uniform=[],varying=[];
 for(let r=0;r<d;r++){const q=families[0]?.[0][r]??0;if(families.every(f=>f.every(o=>o[r]===q)))uniform.push([r,q]);else varying.push(r);}
 if(varying.length>2)throw Error('Surface requires at most two nonuniform resources');
 const a=varying[0],b=varying[1],A=a===undefined?0:maxCapacities[a],B=b===undefined?0:maxCapacities[b],width=B+1,size=(A+1)*width;
 if(!Number.isSafeInteger(size)||size>2000000||size*Math.max(n,1)>32000000)throw Error('Surface workspace limit');
 let previous=new Uint16Array(size),next=new Uint16Array(size);const choices=new Uint8Array(n*size);let transitions=0;
 // Build the entire surface during timed execution, not hidden in preparation.
 for(let j=0;j<n;j++){
  next.set(previous);const family=families[j],offset=j*size;
  for(let option=0;option<family.length;option++){
   const da=a===undefined?0:family[option][a],db=b===undefined?0:family[option][b];
   if(da>A||db>B)continue;const delta=da*width+db;
   for(let x=da;x<=A;x++)for(let y=db;y<=B;y++){
    const cell=x*width+y,value=previous[cell-delta]+1;transitions++;
    if(value>next[cell]){next[cell]=value;choices[offset+cell]=option+1;}
   }
  }
  const swap=previous;previous=next;next=swap;
 }
 return {transitions,workspace_bytes:choices.byteLength+previous.byteLength+next.byteLength,query(capacity){
  if(capacity.length!==d||capacity.some((x,r)=>!uint(x)||x>maxCapacities[r]))throw Error('Query outside compiled surface');
  let cell=(a===undefined?0:capacity[a])*width+(b===undefined?0:capacity[b]),scheduled=previous[cell];
  for(const [r,q] of uniform)if(q)scheduled=Math.min(scheduled,Math.floor(capacity[r]/q));
  const assignment=[];
  for(let j=n-1;j>=0&&assignment.length<scheduled;j--){const choice=choices[j*size+cell];if(choice){const loads=families[j][choice-1];assignment.push({demand:j,loads:loads.slice()});cell-=(a===undefined?0:loads[a])*width+(b===undefined?0:loads[b]);}}
  if(assignment.length!==scheduled)throw Error('Surface witness reconstruction failed');
  return {scheduled,assignment};
 }};
}
