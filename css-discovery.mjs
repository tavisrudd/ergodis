// General cold graph-automorphism proposals. No lattice size, code family,
// coordinate geometry, known distance or preferred permutation is consumed.
function sourceShape(model){
 const n=model.physical?.[0]?.length;
 if(!Number.isInteger(n)||n<1||n>1792||!Array.isArray(model.logical)||!model.logical.length||model.physical.length>832||model.logical.length>256||[...model.physical,...model.logical].some(row=>row.length!==n||row.some(x=>x!==0&&x!==1)))throw Error('Invalid binary source');
 return n;
}
// Direct sums preserve the minimum nonzero logical-support weight across inputs.
// A nonzero combined logical vector has a nonzero component; deleting the other
// blocks preserves that component and cannot increase support weight.
export function directSumSources(models){
 if(!Array.isArray(models)||!models.length)throw Error('At least one source is required');
 const widths=models.map(sourceShape),n=widths.reduce((a,b)=>a+b,0),result={schema:'css-distance.v1',physical:[],logical:[]};if(n>1792||models.reduce((sum,m)=>sum+m.physical.length,0)>832||models.reduce((sum,m)=>sum+m.logical.length,0)>256)throw Error('Combined source exceeds supported dimensions');let offset=0;
 for(let k=0;k<models.length;k++){for(const kind of ['physical','logical'])for(const row of models[k][kind])result[kind].push([...Array(offset).fill(0),...row,...Array(n-offset-widths[k]).fill(0)]);offset+=widths[k];}
 sourceShape(result);return result;
}
function graphOf(model){const n=sourceShape(model),adj=Array.from({length:n+model.physical.length},()=>[]);model.physical.forEach((row,r)=>row.forEach((bit,c)=>{if(bit){adj[c].push(n+r);adj[n+r].push(c);}}));return {n,adj};}
function refine(graph,pairs){
 const size=graph.adj.length;let left=Array.from({length:size},(_,i)=>i<graph.n?0:1),right=[...left];
 pairs.forEach(([a,b],i)=>{left[a]=right[b]=2+i;});
 for(let step=0;step<size;step++){
  const signatures=colors=>colors.map((c,i)=>c+':'+graph.adj[i].map(j=>colors[j]).sort((a,b)=>a-b).join(','));
  const a=signatures(left),b=signatures(right),names=[...new Set([...a,...b])].sort(),ids=new Map(names.map((v,i)=>[v,i]));
  const nextA=a.map(v=>ids.get(v)),nextB=b.map(v=>ids.get(v)),countsA=new Map(),countsB=new Map();
  for(let i=0;i<size;i++){countsA.set(nextA[i],(countsA.get(nextA[i])||0)+1);countsB.set(nextB[i],(countsB.get(nextB[i])||0)+1);}
  if([...countsA].some(([key,count])=>countsB.get(key)!==count))return null;
  const stable=new Set(left).size===new Set(nextA).size;left=nextA;right=nextB;if(stable)return {left,right};
 }
 throw Error('Partition refinement failed to stabilize');
}
function candidate(graph,root,target,budget){
 const stack=[[[root,target]]];let nodes=0;
 while(stack.length&&nodes<budget){const pairs=stack.pop();nodes++;const colors=refine(graph,pairs);if(!colors)continue;
  const cells=new Map();for(let i=0;i<graph.n;i++){const key=colors.left[i];if(!cells.has(key))cells.set(key,[]);cells.get(key).push(i);}
  const ambiguous=[...cells].filter(([,cell])=>cell.length>1).sort((a,b)=>a[1].length-b[1].length||graph.adj[b[1][0]].length-graph.adj[a[1][0]].length||a[1][0]-b[1][0]);
  if(!ambiguous.length){const rightByColor=new Map();for(let i=0;i<graph.n;i++)rightByColor.set(colors.right[i],i);return {images:colors.left.slice(0,graph.n).map(c=>rightByColor.get(c)),nodes};}
  const [color,cell]=ambiguous[0],a=cell[0],options=[];for(let b=0;b<graph.n;b++)if(colors.right[b]===color)options.push(b);
  for(let i=options.length-1;i>=0;i--)stack.push([...pairs,[a,options[i]]]);
 }
 return {images:null,nodes,exhausted:stack.length===0};
}
export function* discoverCoordinatePermutations(model,{nodeBudget=2048,totalBudget=20000}={}){
 if(!Number.isInteger(nodeBudget)||nodeBudget<1||nodeBudget>100000||!Number.isInteger(totalBudget)||totalBudget<1||totalBudget>1000000)throw Error('Invalid automorphism proposal budget');
 const check=createCssSymmetryChecker(model),graph=graphOf(model),initial=refine(graph,[]),classes=new Map(),parents=Array.from({length:graph.n},(_,i)=>i);
 const root=i=>{while(parents[i]!==i)i=parents[i];return i;};
 for(let i=0;i<graph.n;i++){const c=initial.left[i];if(!classes.has(c))classes.set(c,[]);classes.get(c).push(i);}
 let used=0;
 for(const group of classes.values())for(let a=0;a<group.length;a++)for(let b=a+1;b<group.length;b++){
  if(root(group[a])===root(group[b]))continue;if(used>=totalBudget)return;
  const result=candidate(graph,group[a],group[b],Math.min(nodeBudget,totalBudget-used));used+=result.nodes;
  if(result.images){
   // Proposal-local orbit bookkeeping only avoids rediscovering generated moves.
   // A separate source row-space checker decides whether a solve may use them.
   let admitted=false;try{check({kind:'coordinate-permutation.v1',images:result.images});admitted=true;}catch{}
   if(admitted)for(let i=0;i<graph.n;i++){const x=root(i),y=root(result.images[i]);if(x!==y)parents[Math.max(x,y)]=Math.min(x,y);}
   yield {kind:'coordinate-permutation.v1',images:result.images,search_nodes:result.nodes,cumulative_nodes:used};
  }
 }
}
function bitRows(rows){return rows.map(row=>row.reduce((bits,x,i)=>x?bits|(1n<<BigInt(i)):bits,0n));}
function basisOf(rows,n){const basis=Array(n).fill(0n);for(let value of rows)for(let p=n-1;p>=0;p--)if(value&(1n<<BigInt(p))){if(basis[p])value^=basis[p];else{basis[p]=value;break;}}return basis;}
export function createCssSymmetryChecker(model){
 const n=sourceShape(model),physical=bitRows(model.physical),logical=bitRows(model.logical),physicalBasis=basisOf(physical,n),combinedBasis=basisOf([...physical,...logical],n);
 // The immutable source supplies sparse supports; checking a proposed permutation
 // need only move its set bits. Precompute masks rather than shifting BigInts at
 // every coordinate of every row for every proposal.
 const masks=Array.from({length:n},(_,i)=>1n<<BigInt(i));
 const supports=rows=>rows.map(row=>row.flatMap((bit,i)=>bit?[i]:[]));
 const physicalSupports=supports(model.physical),logicalSupports=supports(model.logical);
 const inBasis=(value,basis)=>{for(let p=n-1;p>=0;p--)if(value&masks[p]){if(!basis[p])return false;value^=basis[p];}return value===0n;};
 return proposal=>{
  const images=proposal.images;if(proposal.kind!=='coordinate-permutation.v1'||!Array.isArray(images)||images.length!==n||images.some(i=>!Number.isInteger(i)||i<0||i>=n)||new Set(images).size!==n)throw Error('Not a coordinate permutation');
  const permute=support=>{let result=0n;for(const i of support)result|=masks[images[i]];return result;};
  if(physicalSupports.some(row=>!inBasis(permute(row),physicalBasis))||logicalSupports.some(row=>!inBasis(permute(row),combinedBasis)))throw Error('Permutation changes physical or observable row space');
  return Object.freeze({kind:proposal.kind,images:Object.freeze([...images])});
 };
}
export function coordinateOrbits(n,generators){
 const parents=Array.from({length:n},(_,i)=>i),root=i=>{while(parents[i]!==i)i=parents[i];return i;};
 for(const images of generators){if(images.length!==n||images.some(i=>!Number.isInteger(i)||i<0||i>=n)||new Set(images).size!==n)throw Error('Invalid orbit generator');for(let i=0;i<n;i++){const a=root(i),b=root(images[i]);if(a!==b)parents[Math.max(a,b)]=Math.min(a,b);}}
 const groups=new Map();for(let i=0;i<n;i++){const r=root(i);if(!groups.has(r))groups.set(r,[]);groups.get(r).push(i);}return [...groups.values()];
}
export function orbitRepresentatives(n,generators){return coordinateOrbits(n,generators).map(group=>group[0]);}
export function toricSource(size){
 if(!Number.isInteger(size)||size<3||size>8)throw Error('Invalid toric source size');
 const n=2*size*size,index=(x,y,axis)=>2*((y+size)%size*size+(x+size)%size)+axis,physical=[],logical=[];
 for(let y=0;y<size;y++)for(let x=0;x<size;x++){const row=Array(n).fill(0);for(const i of [index(x,y,0),index(x-1,y,0),index(x,y,1),index(x,y-1,1)])row[i]^=1;physical.push(row);}
 const a=Array(n).fill(0),b=Array(n).fill(0);for(let i=0;i<size;i++){a[index(0,i,0)]=1;b[index(i,0,1)]=1;}logical.push(a,b);
 return {schema:'css-distance.v1',physical,logical};
}

// Independent exact distance replay when the source is graph-like: every
// physical column has at most two incidences. Even edge sets decompose into
// cycles; a nonzero logical observation requires a nonzero-observation cycle.
// BFS in the logical covering graph finds the shortest such closed walk.
// No supplied distance, geometric layout or discovered permutation is used.
export function verifyGraphlikeDistance(model){
 const n=sourceShape(model),vertices=model.physical.length+1,bits=model.logical.length;
 if(bits>8)return {applicable:false,reason:'Logical covering dimension exceeds this verifier budget'};
 const layers=2**bits;
 if(vertices*layers*(vertices+2*n)>10000000)return {applicable:false,reason:'Covering-graph replay exceeds this verifier budget'};
 const adjacency=Array.from({length:vertices},()=>[]);
 for(let c=0;c<n;c++){
  const ends=[];model.physical.forEach((row,r)=>{if(row[c])ends.push(r);});if(ends.length>2)return {applicable:false,reason:'Source has physical columns with more than two incidences'};
  while(ends.length<2)ends.push(vertices-1);
  const mask=model.logical.reduce((m,row,r)=>m|(row[c]<<r),0);adjacency[ends[0]].push([ends[1],mask]);adjacency[ends[1]].push([ends[0],mask]);
 }
 let best=Infinity,visited=0;const distance=new Int32Array(vertices*layers),queue=new Uint32Array(vertices*layers);
 for(let root=0;root<vertices;root++){
  distance.fill(-1);let head=0,tail=1;queue[0]=root*layers;distance[queue[0]]=0;
  while(head<tail){const state=queue[head++],length=distance[state],vertex=Math.floor(state/layers),mask=state%layers;visited++;
   if(vertex===root&&mask!==0){best=Math.min(best,length);break;}if(length+1>=best)continue;
   for(const [next,label] of adjacency[vertex]){const index=next*layers+(mask^label);if(distance[index]<0){distance[index]=length+1;queue[tail++]=index;}}
  }
 }
 return {applicable:true,distance:Number.isFinite(best)?best:null,visited_states:visited,method:'Independent logical-covering-graph BFS'};
}
