// Private objective-bound proposal. Source checking and suffix compilation
// happen independently in the native/WASM solver provider.
import init from '/ergodis/core/pkg/ergodis_wasm.js';
import {proposeFitCharges} from './capacity-reduction.mjs';
await init();
postMessage({type:'ready'});
self.onmessage=({data:{model}})=>{
 try {
  // The objective-aligned corner dominates every binary-weight subvector for
  // every original option, hence also every family's minimum charge. Proposing
  // the other corners cannot strengthen this grammar; no fake later generations.
  const {weights:point,charges}=proposeFitCharges(model);
  postMessage({type:'proposal',generation:0,point,charges,formula:'Each remaining job incurs at least its minimum total-resource load; selecting k jobs costs at least the k smallest remaining charges.',ready:performance.timeOrigin+performance.now()});
  postMessage({type:'done',proposals:1,exhausted:true,reason:'Objective coefficients dominate the nonnegative binary-weight grammar.'});
 }catch(e){postMessage({type:'error',error:String(e)});}
};
