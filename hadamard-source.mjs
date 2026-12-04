import {distinctChoices} from './additive-join-discovery.mjs';
export function symmetricCorrelationSource(m,{mixed=false}={}){
 if(!Number.isInteger(m)||m<3||m>35||mixed&&m%2===0)throw Error('Invalid source order');
 const rows=[];
 for(let choice=0;choice<2**Math.floor(m/2)*(mixed?2:1);choice++){
  const skew=mixed&&choice>=2**Math.floor(m/2);
  const row=Array.from({length:m},(_,i)=>i===0?1:(choice>>(Math.min(i,m-i)-1)&1?-1:1)*(skew&&i>m/2?-1:1));
  const features=Array.from({length:Math.floor(m/2)},(_,j)=>row.reduce((sum,x,i)=>sum+x*row[(i+j+1)%m],0));if(mixed)features.push(skew?1:0);rows.push(features);
 }
 return {kind:'interchangeable-additive-equalities.v1',choices:4,rows:distinctChoices(rows),targets:[...Array(Math.floor(m/2)).fill(0),...(mixed?[1]:[])]};
}
