import {discoverStructure,unseenIntegerProposals,proposeAllocationRepresentation} from './structural-discovery.mjs';
import init,{proposeEvolutionDense} from '/ergodis/core/pkg/ergodis_wasm.js';
import {proposeCover,admitCover,coverFormula} from './cover-theorems.mjs';
import {proposeBound,admitBound,proposeCapacityProbe} from './capacity-reduction.mjs';
let context,ready=false,busy=false,closing=false,pending=null,total=0,round=0;
const policies=[{name:'cover',bounds:[3,7,1],seed:[0,3,0]},{name:'weight',bounds:[8,8,8],seed:[1,1,1]}].map(p=>({...p,archive:[],seen:new Set(),candidates:[p.seed]}));
function denseProposals(policy){
 const observations=policy.archive.slice(0,64),dimensions=policy.bounds.length;
 const points=Uint16Array.from(observations.flatMap(o=>o.point)),scores=Float64Array.from(observations,o=>o.score);
 const flat=proposeEvolutionDense(Uint16Array.from(policy.bounds),points,scores,12),proposals=[];
 for(let i=0;i<flat.length;i+=dimensions)proposals.push(Array.from(flat.subarray(i,i+dimensions)));
 return proposals;
}
function score(bound,indices){return indices.reduce((n,i)=>n+Number(bound.excludes(context.grid[i],context.target)),0);}
function finish(){postMessage({type:'done',candidates:total});}
async function search(indices,rounds){
 if(busy){pending={indices,rounds};return;}busy=true;
 try{
  for(let turn=0;turn<rounds&&!closing;turn++){
   for(const policy of policies){
    const {model,target}=context,isCover=policy.name==='cover';
    // Fitness is recomputed on the unresolved frontier, not accumulated wins on
    // configurations that have already disappeared. Old proofs remain valid.
    for(const entry of policy.archive)entry.score=entry.bound?100*score(entry.bound,indices)-entry.complexity:-1000000;
    policy.archive.sort((a,b)=>b.score-a.score);
    if(!policy.candidates.length)policy.candidates=denseProposals(policy);
    for(const point of policy.candidates){
     const key=policy.name+':'+point.join(',');if(policy.seen.has(key))continue;policy.seen.add(key);total++;
     const parent=policy.archive.find(a=>a.point.reduce((n,x,i)=>n+Math.abs(x-point[i]),0)===1);
     const event={key,parent:parent?policy.name+':'+parent.point.join(','):null,generation:round,genome:point,family:policy.name,status:'proposed',frontier:indices.length};
     let proposal,bound;
     try{proposal=isCover?proposeCover(model,point):proposeBound(model,target,point);bound=isCover?admitCover(model,proposal):admitBound(model,target,proposal);}
     catch(e){event.status='rejected';event.reason=e.message;if(e.counterexample)event.counterexample=e.counterexample;policy.archive.push({point,score:-1000000});postMessage({type:'proposal',event});continue;}
     const complexity=isCover?proposal.groups.length:point.reduce((n,x)=>n+x,0);
     policy.archive.push({point,bound,complexity,score:100*score(bound,indices)-complexity});
     event.formula=isCover?coverFormula(proposal):proposal.weights.map((w,r)=>`${w} × ${['CPU','GPU','Transfer'][r]}`).join(' + ')+` ≥ ${proposal.required}`;
     event.status='checked';postMessage({type:'proposal',event,proposal,ready_at_ms:performance.timeOrigin+performance.now()});
    }
    policy.archive.sort((a,b)=>b.score-a.score);
    const candidates=denseProposals(policy);
    policy.candidates=candidates.filter(p=>!policy.seen.has(policy.name+':'+p.join(',')));
    if(!policy.candidates.length)policy.candidates=unseenIntegerProposals(policy.bounds,policy.archive,new Set([...policy.seen].map(key=>key.slice(policy.name.length+1))),12);
    policy.exhausted=!policy.candidates.length;
   }
   round++;if(policies.every(policy=>policy.exhausted)){postMessage({type:'exhausted',candidates:total,round});break;}
   // Yield to actual solve feedback and cancellation; no timed discovery pacing.
   await new Promise(resolve=>setTimeout(resolve,0));
   if(pending){indices=pending.indices;pending=null;}
  }
 }catch(e){postMessage({type:'error',error:String(e)});closing=true;}
 finally{busy=false;if(closing)finish();else if(pending){const next=pending;pending=null;void search(next.indices,next.rounds);}else postMessage({type:'idle',candidates:total,round});}
}
let initialization;
const initialize=()=>initialization??=(async()=>{
  const response=await fetch('/ergodis/core/pkg/ergodis_wasm_bg.wasm');if(!response.ok)throw Error('Canonical engine unavailable');const bytes=await response.arrayBuffer();
  const core=Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',bytes)),x=>x.toString(16).padStart(2,'0')).join('');
  await init({module_or_path:bytes});ready=true;return core;
})();
self.onmessage=async({data})=>{
 if(data.type==='warmup'){try{postMessage({type:'ready',core:await initialize()});}catch(e){postMessage({type:'error',error:String(e)});}return;}
 if(data.type==='finish'){closing=true;if(ready&&!busy)finish();return;}
 if(data.type==='frontier'){
  if(!context)return;
  if(!Array.isArray(data.indices)||data.indices.some(i=>!Number.isInteger(i)||i<0||i>=context.grid.length)){postMessage({type:'error',error:'Invalid unresolved frontier'});return;}
  if(!data.indices.length||policies.every(policy=>policy.exhausted))return;
  if(!ready||busy)pending={indices:data.indices,rounds:2};else void search(data.indices,2);return;
 }
 try{
  context=data;
  const core=await initialize();postMessage({type:'ready',core});if(closing){finish();return;}
  const representation=proposeAllocationRepresentation(context.model);
  if(representation)postMessage({type:'representation',proposal:representation,ready_at_ms:performance.timeOrigin+performance.now()});
  postMessage({type:'query-probe',proposal:proposeCapacityProbe(context.grid)});
  postMessage({type:'structure',proposal:discoverStructure({families:context.model.families,dimensions:context.model.capacities.length,readout:'max-cardinality'})});
  // Optional seeds: proved genomes carried from an earlier run start the archive, so
  // evolution continues from them instead of from the default seeds.
  if(Array.isArray(context.seeds)&&context.seeds.length){for(const policy of policies){const isCover=policy.name==='cover';for(const seed of context.seeds){if(seed.family!==policy.name)continue;const key=policy.name+':'+seed.point.join(',');if(policy.seen.has(key))continue;policy.seen.add(key);const proposal=isCover?proposeCover(context.model,seed.point):proposeBound(context.model,context.target,seed.point);const bound=isCover?admitCover(context.model,proposal):admitBound(context.model,context.target,proposal);policy.archive.push({point:seed.point,bound,complexity:isCover?proposal.groups.length:seed.point.reduce((n,x)=>n+x,0),score:0});}policy.candidates=[];}}
  const indices=pending?.indices??context.grid.map((_,i)=>i);pending=null;void search(indices,8);
 }catch(e){postMessage({type:'error',error:String(e)});}
};
