import {symmetricCorrelationSource} from './hadamard-source.mjs';
import {proposeAdditiveJoin} from './additive-join-discovery.mjs';
postMessage({type:'ready'});
self.onmessage=({data:{m,mixed=false}})=>{try{
 const proposal=proposeAdditiveJoin(symmetricCorrelationSource(m,{mixed}));
 if(proposal)postMessage({type:'proposal',...proposal,ready:performance.timeOrigin+performance.now()});
 postMessage({type:'done'});
}catch(e){postMessage({type:'error',error:String(e)});}};
