// Execution consumes direct prepared columns; display JSON supplies code text only.
import {bindRepairBatch} from '/ergodis/walkthrough-assets/checked-repair.mjs';
export const hex = bytes => Array.from(bytes, x=>x.toString(16).padStart(2,'0')).join('');
export async function verified(url, expected) {
  const response=await fetch(url);if(!response.ok)throw Error(`Artifact HTTP ${response.status}`);
  const bytes=await response.arrayBuffer();
  if(hex(new Uint8Array(await crypto.subtle.digest('SHA-256',bytes)))!==expected)throw Error('Artifact content mismatch');
  return bytes;
}
export async function prepareKernel(artifact) {
  if(artifact.family==='css')return prepareCssKernel(artifact);
  const bytes=await verified(`/ergodis/walkthrough-assets/kernels/${artifact.name}.ekp`,artifact.prepared_sha256);
  const v=new DataView(bytes),u=new Uint8Array(bytes);let at=0;
  const take=n=>{if(n<0||at+n>u.length)throw Error('Truncated prepared record');const b=u.subarray(at,at+n);at+=n;return b;};
  const read=(fn,n)=>{const p=at;take(n);return v[fn](p,true);};
  const u8=()=>take(1)[0],u16=()=>read('getUint16',2),u32=()=>read('getUint32',4),u64=()=>read('getBigUint64',8),i64=()=>read('getBigInt64',8);
  const align=()=>{if(take((-at)&7).some(x=>x))throw Error('Noncanonical padding');};
  if(new TextDecoder().decode(take(27))!=='ergodis-prepared-kernel.v1\0')throw Error('Prepared schema');
  const digest=hex(take(32));
  if(hex(new Uint8Array(await crypto.subtle.digest('SHA-256',u.subarray(at))))!==digest)throw Error('Prepared content binding');
  const family=u8(),index=u16(),mlir=hex(take(32));align();
  if(artifact.name!==`${family===1?'repair':'rules'}-${index}`||index>=128||![1,2].includes(family))throw Error('Prepared identity');
  if(hex(new Uint8Array(await crypto.subtle.digest('SHA-256',new TextEncoder().encode(artifact.mlir))))!==mlir)throw Error('Displayed MLIR differs from execution source');
  let model;
  if(family===1){
    const sourceStart=at,capacities=Array.from({length:9},u32),demand=u32(),source=Array.from(take(32));
    const count={coefficient:u8(),offset:Number(u64())};
    const guard=()=>{const tag=u8(),n=u64();if(tag<2&&n===0n)return ['Never','Always'][tag];if(tag===2&&n<=0x1fffffffffffffn)return {GreaterThan:Number(n)};throw Error('Guard encoding');};
    const first=guard(),second=guard(),priority=u8(),length=u16();
    if(priority!==1||length<1||length>512||count.coefficient>2||count.offset>8*0xffffffff)throw Error('Repair domain');
    const prefix=new TextEncoder().encode('prepared-repair-u32-first-error.v1'),identity=new Uint8Array(prefix.length+40);identity.set(prefix);identity.set(u.subarray(sourceStart,sourceStart+40),prefix.length);
    if(hex(new Uint8Array(await crypto.subtle.digest('SHA-256',identity)))!==hex(source))throw Error('Repair source identity');
    align();const queries=Array.from({length},()=>({extra:u32(),requested:u32(),count:i64(),meets:i64()}));
    model={family,capacities,demand,queries,discovery:{candidate:{source_sha256:source,count,first,second},batch_widths:[2,4,8,16,32,64,128,256]}};
  }else{
    const domain=u32(),edgeCount=u32(),seedCount=u32(),count=u32();
    if(domain<1||domain>1000000||edgeCount>12000000||seedCount>1000000||count>domain)throw Error('Rules domain');
    const words=n=>Uint32Array.from({length:n},u32),edges=words(edgeCount*2),seeds=words(seedCount),affected=words(count);
    if(edges.some(x=>x>=domain)||seeds.some(x=>x>=domain)||affected.some((x,i)=>x>=domain||(i&&affected[i-1]>=x)))throw Error('Rules columns');
    model={family,domain,edges,seeds,affected};
  }
  if(at!==u.length)throw Error('Trailing prepared data');
  const module=await WebAssembly.compile(await verified(`/ergodis/walkthrough-assets/kernels/${artifact.name}.wasm`,artifact.wasm_sha256));
  if(WebAssembly.Module.imports(module).length)throw Error('Unexpected kernel imports');
  const api=(await WebAssembly.instantiate(module)).exports;
  return {model,api,bytes:bytes.byteLength};
}
export function checkKernel({model:m,api}) {
  if(m.family===3)return checkCssKernel(m,api);
  if(m.family===1){
    for(const q of m.queries)if(api.repair_count(q.extra)!==q.count||api.repair_meets(q.extra,q.requested)!==q.meets)throw Error('Count or refusal differs from Rust reference');
    const input=Number(api.__heap_base.value),output=Math.ceil((input+1024)/8)*8,end=output+2048;
    if(end>api.memory.buffer.byteLength)api.memory.grow(Math.ceil((end-api.memory.buffer.byteLength)/65536));
    const inputs=new Uint32Array(api.memory.buffer,input,256),outputs=new BigInt64Array(api.memory.buffer,output,256);
    for(let i=0;i<256;i++)inputs[i]=m.queries[i%m.queries.length].extra;
    const bound=bindRepairBatch(api,m.discovery,m.discovery.candidate.source_sha256,256,inputs,outputs);bound.run();
    for(let i=0;i<256;i++)if(outputs[i]!==m.queries[i%m.queries.length].count)throw Error('Batch differs from Rust reference');
    outputs.fill(-999n);let refused=false;
    try{bindRepairBatch(api,m.discovery,m.discovery.candidate.source_sha256,256,inputs.subarray(1),outputs);}catch{refused=true;}
    if(!refused||!outputs.every(x=>x===-999n))throw Error('Boundary failed before-write refusal');
    return `${m.queries.length} count/threshold cases and 256 batch outputs agree with Rust; short input refused before any output write. Witness reconstruction is separate.`;
  }
  const n=m.domain,marks=Number(api.__heap_base.value),queue=Math.ceil((marks+n)/4)*4,end=queue+4*n;
  if(end>api.memory.buffer.byteLength)api.memory.grow(Math.ceil((end-api.memory.buffer.byteLength)/65536));
  // The two disjoint bounded views are constructed here, before calling raw WASM.
  const membership=new Uint8Array(api.memory.buffer,marks,n),queued=new Uint32Array(api.memory.buffer,queue,n);
  const reverse=Array.from({length:n},()=>[]);for(let i=0;i<m.edges.length;i+=2)reverse[m.edges[i+1]].push(m.edges[i]);
  const found=new Set(m.seeds),frontier=Array.from(found);for(const q of frontier)for(const p of reverse[q])if(!found.has(p)){found.add(p);frontier.push(p);}
  const expected=Array.from(found).sort((a,b)=>a-b);
  for(let run=0;run<3;run++){
    const count=api.affected(marks,queue),actual=Array.from(queued.subarray(0,count)).sort((a,b)=>a-b);
    if(count>n||actual.length!==expected.length||actual.some((x,i)=>x!==expected[i])||membership.some((x,i)=>!!x!==found.has(i))||expected.some((x,i)=>x!==m.affected[i])||expected.length!==m.affected.length)throw Error('Closure disagrees with original edges or Rust reference');
  }
  return `All ${n} memberships and ${expected.length} affected IDs agree with independent graph traversal and Rust, across three workspace reuses. This kernel returns membership, without a derivation certificate.`;
}

async function prepareCssKernel(artifact){
  const bytes=await verified(`/ergodis/walkthrough-assets/kernels/${artifact.name}.ekp`,artifact.prepared_sha256),v=new DataView(bytes),raw=new Uint8Array(bytes);
  const magic=new TextEncoder().encode('ergodis-css-kernel.v1\0');
  if(raw.length>4096||new TextDecoder().decode(raw.subarray(0,magic.length))!=='ergodis-css-kernel.v1\0')throw Error('CSS prepared schema');
  const body=magic.length+32;
  if(raw.length<body+8||hex(new Uint8Array(await crypto.subtle.digest('SHA-256',raw.subarray(body))))!==hex(raw.subarray(magic.length,body)))throw Error('CSS prepared binding');
  const n=v.getUint32(body,true),columns=body+4,end=columns+16*n;
  if(n<1||n>128||end+4>raw.length)throw Error('CSS column shape');
  const count=v.getUint32(end,true);
  if(count<1||count>8||raw.length!==end+4+8*count)throw Error('CSS reference shape');
  const syndrome=Array.from({length:n},(_,i)=>v.getBigUint64(columns+8*i,true));
  const logical=Array.from({length:n},(_,i)=>v.getBigUint64(columns+8*n+8*i,true));
  const queries=Array.from({length:count},(_,i)=>({radius:v.getUint32(end+4+8*i,true),distance:v.getUint32(end+8+8*i,true)}));
  if(queries.some(q=>q.radius<1||q.radius>Math.min(n,8)||q.distance>q.radius))throw Error('CSS query domain');
  if(hex(new Uint8Array(await crypto.subtle.digest('SHA-256',new TextEncoder().encode(artifact.mlir))))!==artifact.mlir_sha256)throw Error('CSS displayed MLIR binding');
  const module=await WebAssembly.compile(await verified(`/ergodis/walkthrough-assets/kernels/${artifact.name}.wasm`,artifact.wasm_sha256));
  if(WebAssembly.Module.imports(module).length)throw Error('CSS kernel has runtime imports');
  return {model:{family:3,n,syndrome,logical,queries},api:(await WebAssembly.instantiate(module)).exports,bytes:bytes.byteLength};
}
function checkCssKernel(m,api){
  const frames=Math.ceil(Number(api.__heap_base.value)/8)*8,out=frames+512,end=out+64;
  if(end>api.memory.buffer.byteLength)api.memory.grow(Math.ceil((end-api.memory.buffer.byteLength)/65536));
  const stack=new BigUint64Array(api.memory.buffer,frames,64),result=new BigUint64Array(api.memory.buffer,out,8);
  if(stack.byteOffset+stack.byteLength>result.byteOffset||end>api.memory.buffer.byteLength)throw Error('CSS workspace bounds');
  for(const query of m.queries){
    const status=api.css_search(query.radius,2000000n,frames,out);
    if(status!==query.distance||result[0]!==BigInt(status)||result[4]!==1n)throw Error('CSS bounded search differs from Rust');
    if(status>0){
      let syndrome=0n,logical=0n,weight=0;
      for(let i=0;i<m.n;i++)if(result[1+(i>>6)]&(1n<<BigInt(i&63))){syndrome^=m.syndrome[i];logical^=m.logical[i];weight++;}
      if(weight!==status||syndrome!==0n||logical===0n)throw Error('CSS original-coordinate witness failed');
    }
  }
  result.fill(999n);
  if(api.css_search(0,1n,frames,out)!==-1||!result.every(x=>x===999n))throw Error('Invalid CSS query wrote output');
  if(api.css_search(Math.min(6,m.n),1n,frames,out)!==-2||result[3]!==1n||result[4]!==0n)throw Error('CSS work limit lost incomplete status');
  return `${m.queries.length} bounded quantum searches agree with Rust; each returned witness passes original physical and logical checks. Invalid queries and incomplete work limits retain distinct statuses.`;
}
