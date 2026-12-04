import {ModuleSession} from './application-client.js';

export const CLOCK_SCOPE='clock includes JSON';

const TENSOR_SIDES={'tensor-eight':8,'tensor-sixteen':16},ORTHOGONAL_SIDES={orthogonal:4},POLYNOMIAL_COPIES={polynomial:1,'polynomial-twelve':2};
export function sourceExample(kind='orthogonal') {
 if(TENSOR_SIDES[kind]){const n=TENSOR_SIDES[kind],equations=[];for(let a=0;a<n;a++)for(let b=a+1;b<n;b++)equations.push(Array.from({length:n},(_,c)=>({variables:[a*n+c,b*n+c],coefficient:'1'})));return {sparse:{variables:n*n,equations}};}
 // Each copy of the coupled pair x0·x1 + x2·x3 = 0 and x2·x4 − x3·x5 = 0 uses six fresh signs.
 if(POLYNOMIAL_COPIES[kind]){const copies=POLYNOMIAL_COPIES[kind],equations=[];for(let k=0;k<copies;k++){const shift=mask=>(BigInt(mask)<<BigInt(6*k)).toString();equations.push([[shift(3),'1'],[shift(12),'1']],[[shift(20),'1'],[shift(40),'-1']]);}return {variables:6*copies,equations};}
 const n=ORTHOGONAL_SIDES[kind]??4,equations=[];
 for(let a=0;a<n;a++)for(let b=a+1;b<n;b++)equations.push(Array.from({length:n},(_,c)=>[((1n<<BigInt(a*n+c))|(1n<<BigInt(b*n+c))).toString(),'1']));
 return {variables:n*n,equations};
}
export function verifyOriginal(source, assignment) {
 if(source.sparse){const s=source.sparse;if(!Array.isArray(assignment)||assignment.length!==s.variables||assignment.some(v=>typeof v!=='boolean'))throw Error('Assignment shape');for(const eq of s.equations){let sum=0n;for(const t of eq){const negative=t.variables.reduce((p,v)=>p!==assignment[v],false);sum+=(negative?-1n:1n)*BigInt(t.coefficient);}if(sum!==0n)throw Error('Original equation failed');}return true;}
 const a=BigInt(assignment);
 if(a<0n||a>=(1n<<BigInt(source.variables)))throw Error('Assignment outside source');
 for(const eq of source.equations){let sum=0n;for(const [mask,c] of eq){let bits=BigInt(mask)&a,negative=false;while(bits){negative=!negative;bits&=bits-1n;}sum+=(negative?-1n:1n)*BigInt(c);}if(sum!==0n)throw Error('Original equation failed');}
 return true;
}
export async function showParameterization(root,{signal,kind='orthogonal'}={}) {
 const source=sourceExample(kind),tensor=!!source.sparse,variables=(source.sparse??source).variables,dimension=tensor?Math.sqrt(variables):ORTHOGONAL_SIDES[kind]??0,enc=new TextEncoder(),dec=new TextDecoder();
 root.innerHTML='<section class="card"><h2>Discover a smaller representation</h2><p class="synthesis-status" role="status">Preparing…</p><p class="synthesis-input"></p><div class="synthesis-result"></div><p class="muted">Experimental signed-sharing grammar. The supplied source contains polynomial constraints and ±1 variables; no solution or block template is supplied. This small development example demonstrates discovery and checking, not a speed record.</p></section><section class="card"><h2>Proof certificates</h2><button class="synthesis-verify" hidden>Verify embeddings and solution</button><p class="synthesis-verification" role="status"></p><details><summary>Discovered map and proof structure</summary><pre class="synthesis-map" style="white-space:pre-wrap;font-size:.85rem"></pre></details><details><summary>Full source and certificates</summary><pre class="synthesis-certs" style="white-space:pre-wrap;font-size:.8rem"></pre></details></section>';
 const status=root.querySelector('.synthesis-status');
 if(tensor)root.querySelector('.muted').textContent='Input: original constraints and array shape. The declared general grammar explores tensor factorizations of array axes; no factor entries or solution matrix are supplied. This is a restricted-family discovery experiment.';
 root.querySelector('.synthesis-input').textContent=tensor?`Input: ${variables} independent signs; ${source.sparse.equations.length} row-orthogonality equations; array shape ${dimension} × ${dimension}.`:dimension?`Input: ${variables} independent signs; ${source.equations.length} row-orthogonality equations for a ${dimension} × ${dimension} matrix.`:`Input: ${variables} independent signs; ${source.equations.length} coupled polynomial equations.`;
 const session=new ModuleSession('parameterization','sign-polynomial-source.v1',{onPreparation:s=>{status.textContent=s;}});
 const call=async(name,data)=>JSON.parse(dec.decode(await session.executeReadout(name,enc.encode(JSON.stringify(data)),1,undefined,4*1024*1024)));
 session.bindAbort(signal);
 try {
  await session.prepare(enc.encode(JSON.stringify(source)),4*1024*1024);signal?.throwIfAborted();
  await session.markReady();
  let start=performance.now();status.textContent=tensor?'Exploring array factorizations…':'Searching for signed-sharing maps…';
  const discovery=await call(tensor?'discover-array':'discover',tensor?{shape:[dimension,dimension],budget:128,policy:'prime-axis-partitions.v1'}:{candidate_budget:5000,feasibility_limit:1000000});
  const discoveryMs=performance.now()-start;signal?.throwIfAborted();
  let certificate=discovery.accepted.at(-1);if(!certificate)throw Error('No improving map found within the budget');
  start=performance.now();let solution,visited=0n,searched=0;const rejections=[];
  for(const candidate of tensor?discovery.accepted:[certificate]){if(tensor&&candidate.program.parameters>24)continue;signal?.throwIfAborted();status.textContent=`Searching checked family ${++searched}…`;const r=await call(tensor?'array-witness':'find-witness',{certificate:candidate,budget:tensor?1048576:65536});visited+=BigInt(r.visited);if(r.rejection_certificate)rejections.push({candidate:discovery.accepted.indexOf(candidate),proof:r.rejection_certificate});if(r.lifted_assignment!==null){certificate=candidate;solution=r;break;}}
  const solveMs=performance.now()-start;if(!solution)throw Error('No witness within the checked-family portfolio budget');
  if(solution.lifted_assignment===null)throw Error('No witness in the discovered family within the budget');
  verifyOriginal(source,solution.lifted_assignment);signal?.throwIfAborted();
  start=performance.now();const control=tensor?null:await call('find-witness',{certificate:null,budget:65536});const controlMs=tensor?null:performance.now()-start;
  signal?.throwIfAborted();if(control?.lifted_assignment!=null)verifyOriginal(source,control.lifted_assignment);
  status.textContent='Solution found · original constraints verified';
  const result=root.querySelector('.synthesis-result');
  if(dimension){const matrix=document.createElement('pre'),a=tensor?solution.lifted_assignment:BigInt(solution.lifted_assignment);matrix.setAttribute('aria-label','Verified sign matrix');matrix.style.cssText='font-size:1.15rem;line-height:1.5;letter-spacing:.4em;overflow-x:auto';matrix.textContent=Array.from({length:dimension},(_,r)=>Array.from({length:dimension},(_,c)=>(tensor?a[r*dimension+c]:(a&(1n<<BigInt(r*dimension+c))))?'−':'+').join(' ')).join('\n');result.append(matrix);}
  for(const text of [`${variables} source variables → ${certificate.program.parameters} free parameter${certificate.program.parameters===1?'':'s'} · ${discovery.accepted.length} checked maps`,`${discoveryMs.toFixed(2)} ms discovery + ${solveMs.toFixed(2)} ms residual search · ${CLOCK_SCOPE}${controlMs===null?'':`; ordinary search ${controlMs.toFixed(2)} ms`}`,tensor?`${searched} families examined · ${rejections.length} rejected by parity proofs · ${visited.toLocaleString()} assignments across the portfolio`:`${discovery.candidates_checked} proposals checked · ${discovery.feasibility_assignments} feasibility assignments · ${solution.visited} final assignment${solution.visited==='1'?'':'s'}`, 'Proof scope: a restricted witness family. This does not prove coverage of all original solutions.']){const p=document.createElement('p');p.textContent=text;result.append(p);}
  root.querySelector('.synthesis-map').textContent=certificate.program.outputs.map((x,i)=>`x${i} = ${x.negative?'−':''}${tensor?(x.parameters.map(p=>`p${p}`).join(' × ')||'1'):(x.parameter===null?'1':`p${x.parameter}`)}`).join('\n');
  root.querySelector('.synthesis-certs').textContent=JSON.stringify({source,discovery,solution,rejections},null,2);
  const button=root.querySelector('.synthesis-verify');button.hidden=false;
  button.onclick=async()=>{button.disabled=true;const out=root.querySelector('.synthesis-verification'),begin=performance.now();try{for(const c of discovery.accepted)await call(tensor?'check-array':'check-embedding',{certificate:c,assignment:null});for(const r of rejections)await call('check-array',{certificate:discovery.accepted[r.candidate],assignment:null,rejection_certificate:r.proof});await call(tensor?'check-array':'check-embedding',{certificate,assignment:solution.assignment});verifyOriginal(source,solution.lifted_assignment);signal?.throwIfAborted();out.textContent=`${discovery.accepted.length} embeddings, ${rejections.length} rejection proofs and original witness verified in ${(performance.now()-begin).toFixed(2)} ms`;}catch(e){out.textContent=e.message;}finally{button.disabled=false;}};
  root.choiceDispose=()=>session.close();
  return {kind:'parameterization-discovery',clock_scope:CLOCK_SCOPE,source,discovery,certificate,solution,control,rejections,searched_families:searched,visited:visited.toString(),discovery_ms:discoveryMs,solve_ms:solveMs,control_ms:controlMs};
 }catch(e){session.close();throw e;}
}
