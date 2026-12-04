import {runAllocationSpecialization} from './allocation-specialized.mjs';
// Exact specialization: all independent groups required, zero initial capacity,
// additive unit resource costs. No workload IDs, expected costs, or learned rules.
export function solveIndependentChoices(model){
 if(!Array.isArray(model.capacities)||!model.capacities.length||model.capacities.some(x=>x!==0)||!Array.isArray(model.families)||!model.families.length)throw Error('Independent-choice specialization does not apply');
 let cost=0,options_scanned=0;
 const assignment=model.families.map((options,demand)=>{
  if(!Array.isArray(options)||!options.length)throw Error('Empty required family');
  let best,min=Infinity;
  for(const loads of options){if(!Array.isArray(loads)||loads.length!==model.capacities.length||loads.some(x=>!Number.isSafeInteger(x)||x<0))throw Error('Invalid resource load');const total=loads.reduce((a,b)=>a+b,0);if(!Number.isSafeInteger(total))throw Error('Cost overflow');options_scanned++;if(total<min){best=loads;min=total;}}
  cost+=min;if(!Number.isSafeInteger(cost))throw Error('Cost overflow');return {demand,loads:best.slice()};
 });
 return {cost,options_scanned,assignment};
}
export function verifyIndependentChoices(model,result){
 const minimum=solveIndependentChoices(model);
 if(!Number.isFinite(result.elapsed_s)||result.elapsed_s<0||result.cost!==minimum.cost||result.options_scanned!==minimum.options_scanned||!Array.isArray(result.assignment)||result.assignment.length!==model.families.length)throw Error('Invalid direct-choice result');
 const seen=new Set();let cost=0;
 for(const a of result.assignment){if(!Number.isSafeInteger(a.demand)||seen.has(a.demand)||!model.families[a.demand]?.some(o=>JSON.stringify(o)===JSON.stringify(a.loads)))throw Error('Invalid direct-choice witness');seen.add(a.demand);cost+=a.loads.reduce((x,y)=>x+y,0);}
 if(cost!==minimum.cost)throw Error('Nonoptimal direct-choice witness');return result;
}
export async function runIndependentChoices(model,options){
 if(model.capacities.some(x=>x!==0))throw Error('Independent-choice specialization requires zero initial capacities');
 const result=await runAllocationSpecialization(model,options),started=performance.now();
 const checked=verifyIndependentChoices(model,result);
 return {...checked,independent_check_ms:performance.now()-started};
}
