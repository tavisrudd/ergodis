import {readFile} from 'node:fs/promises';
import assert from 'node:assert/strict';
import test from 'node:test';
const source=await readFile(new URL('./module-host.js',import.meta.url),'utf8');
const {inspectManifest,inspectDescriptor,validReadout,ModuleProvider,DESCRIPTOR_CAPACITY}=await import('data:text/javascript;base64,'+Buffer.from(source).toString('base64'));
const corpus=JSON.parse(await readFile(new URL('../../crates/modules/tests/host-contract.json',import.meta.url),'utf8'));
test('bounded readout catalogs admit sixty-four distinct entries',()=>{
 for(const [count,accepted] of [[0,false],[32,true],[33,true],[64,true],[65,false]]){
  const readouts=Array.from({length:count},(_,id)=>({id,name:`readout-${id}`,input_format:'empty.v1',output_format:'result.le.v1',output_stride:4,effect:'readout'}));
  const value={capability:corpus.base_manifest.capability,schema:corpus.base_manifest.schema,execution_contract:{version:1,selector:'u32-le-prefix',readouts}};
  if(accepted)assert.deepEqual(inspectDescriptor(value,corpus.base_manifest),value);else assert.throws(()=>inspectDescriptor(value,corpus.base_manifest));
 }
});
for(const c of corpus.manifests)test('manifest: '+c.name,()=>{
 const value={...structuredClone(corpus.base_manifest),...c.set};for(const key of c.remove)delete value[key];
 if(c.accepted)assert.deepEqual(inspectManifest(value),value);else assert.throws(()=>inspectManifest(value));
});
test('manifest size limit precedes execution',()=>assert.throws(()=>inspectManifest({...corpus.base_manifest,capability:'x'.repeat(65536)}),/capacity/));
test('descriptor envelope admits large catalogs but rejects oversized metadata',()=>{
 const value={capability:corpus.base_manifest.capability,schema:corpus.base_manifest.schema,legal_notice:'x'.repeat(5000)};
 assert.deepEqual(inspectDescriptor(value,corpus.base_manifest),value);
 const boundary=DESCRIPTOR_CAPACITY-new TextEncoder().encode(JSON.stringify({...value,legal_notice:''})).length;
 value.legal_notice='x'.repeat(boundary);assert.deepEqual(inspectDescriptor(value,corpus.base_manifest),value);
 value.legal_notice+='x';assert.throws(()=>inspectDescriptor(value,corpus.base_manifest),/capacity/);
});
for(const c of corpus.readouts)test('readout: '+c.name,()=>assert.equal(validReadout(c.status,c.written,c.capacity),c.accepted));
test('invalid provider output closes instance before another call',()=>{
 const p=new ModuleProvider(),memory=new WebAssembly.Memory({initial:1});
 p.context=1;p.capacity=64;p.input=0;p.output=64;p.written=128;p.buffers=[];
 p.e={memory,ergodis_invoke(){new DataView(memory.buffer).setUint32(128,1,true);return 1;}};
 assert.throws(()=>p.call(3,1n,new Uint8Array(),8),/output contract/);
 assert.throws(()=>p.call(3,1n,new Uint8Array(),8),/closed/);
});
test('diagnostic descriptor has an exact bounded contract',()=>{
 const manifest=corpus.base_manifest;
 const entry={id:9,name:'last-diagnostic',input_format:'empty.v1',output_format:'ergodis-diagnostic.v1',output_max_bytes:4096,effect:'readout'};
 const descriptor={capability:manifest.capability,schema:manifest.schema,execution_contract:{version:1,selector:'u32-le-prefix',readouts:[entry]}};
 assert.deepEqual(inspectDescriptor(descriptor,manifest),descriptor);
 for(const change of [{output_max_bytes:8192},{input_format:'empty'},{effect:'advance'},{name:'other'}]) {
  const forged=structuredClone(descriptor);Object.assign(forged.execution_contract.readouts[0],change);
  assert.throws(()=>inspectDescriptor(forged,manifest));
 }
});
test('same-instance failure readout preserves status and reports unavailable',()=>{
 const p=new ModuleProvider(),calls=[];
 p.context=1;p.descriptor={execution_contract:{readouts:[{id:9,name:'last-diagnostic'}]}};
 const payload=new TextEncoder().encode(JSON.stringify({schema:'ergodis-diagnostic.v1',code:'ERG.CORE.SYNTAX',operation:'prepare',severity:'error',subject:{kind:'source'},context:[],diagnostic_id:'0'.repeat(64)}));
 p.call=(op,handle,input,capacity)=>{calls.push([op,handle,capacity]);return op===1?{status:3,output:new Uint8Array()}:{status:0,output:payload};};
 const failure=p.callWithDiagnostic(1,0n,new Uint8Array(),8);
 assert.equal(failure.status,3);assert.equal(failure.diagnostic.code,'ERG.CORE.SYNTAX');
 assert.deepEqual(calls.map(call=>call[0]),[1,3]);assert.equal(calls[1][1],0n);
 p.call=(op)=>op===1?{status:2,output:new Uint8Array()}:{status:4,output:new Uint8Array()};
 const unavailable=p.callWithDiagnostic(1,0n,new Uint8Array(),8);
 assert.deepEqual(unavailable.diagnostic,{kind:'diagnostic_unavailable',status:2,operation:1,reason:'readout_rejected'});
 p.descriptor={};
 assert.equal(p.callWithDiagnostic(1,0n,new Uint8Array(),8).diagnostic.reason,'missing_readout');
});

const descriptors=JSON.parse(await readFile(new URL('../../crates/modules/tests/execution-contract.json',import.meta.url),'utf8'));
for(const c of descriptors.cases)test('descriptor: '+c.name,()=>{
 const value={capability:corpus.base_manifest.capability,schema:corpus.base_manifest.schema};
 if(Object.hasOwn(c,'contract'))value.execution_contract=c.contract;
 if(c.accepted)assert.deepEqual(inspectDescriptor(value,corpus.base_manifest),value);else assert.throws(()=>inspectDescriptor(value,corpus.base_manifest));
});

// A fake ABI allocator exposes ownership without a solver or payload fixture.
function reservationProvider() {
 const p=new ModuleProvider(),memory=new WebAssembly.Memory({initial:2}),freed=[],calls=[];
 let next=128;
 Object.assign(p,{context:7,capacity:4096,ioLimit:8192,buffers:[],descriptor:{schema:'test'}});
 p.e={memory,untilFailure:Infinity,ergodis_alloc(size){if(--this.untilFailure===0)return 0;const ptr=next;next+=size;return ptr;},ergodis_free(ptr,size){freed.push([ptr,size]);},ergodis_destroy(context){calls.push(['destroy',context]);},ergodis_invoke(context,op,handle,input,length,output,capacity,written){calls.push([context,op,handle]);new DataView(memory.buffer).setUint32(written,0,true);return 0;}};
 for(const [key,size] of [['input',4096],['output',4096],['written',4]]){p[key]=p.e.ergodis_alloc(size);p.buffers.push([p[key],size]);}
 return {p,freed,calls};
}
test('explicit I/O reservation is monotone and keeps calls bounded and identities intact',()=>{
 const {p,freed,calls}=reservationProvider(),context=p.context,descriptor=p.descriptor;
 const original=p.buffers.slice();
 assert.throws(()=>p.call(3,23n,new Uint8Array(),4097),/I\/O capacity/);
 assert.equal(p.capacity,4096);assert.deepEqual(p.buffers,original);
 p.call(3,23n,new Uint8Array(),4096);
 assert.equal(p.reserveIo(8192),8192);
 assert.equal(p.context,context);assert.equal(p.descriptor,descriptor);
 assert.equal(p.written,original[2][0]);assert.deepEqual(freed,original.slice(0,2));
 const grown=p.buffers.slice();
 for(const n of [0,4096,8192])assert.equal(p.reserveIo(n),8192);
 assert.deepEqual(p.buffers,grown);assert.equal(freed.length,2);
 for(const n of [-1,1.5,NaN,Infinity,8193,33554433])assert.throws(()=>p.reserveIo(n),/I\/O capacity/);
 assert.throws(()=>p.call(3,23n,new Uint8Array(8193),0),/I\/O capacity/);
 assert.throws(()=>p.call(3,23n,new Uint8Array(),8193),/I\/O capacity/);
 p.call(3,23n,new Uint8Array(8192),8192);
 assert.deepEqual(calls,[[context,3,23n],[context,3,23n]]);
 p.close();assert.deepEqual(freed,[...original.slice(0,2),...grown]);
 assert.throws(()=>p.reserveIo(8192),/closed/);
});
test('failed reservation preserves the prior buffers and releases partial allocations',()=>{
 const {p,freed}=reservationProvider(),original=p.buffers.slice();
 p.e.untilFailure=2;
 assert.throws(()=>p.reserveIo(8192),/allocation/);
 assert.equal(p.capacity,4096);assert.deepEqual(p.buffers,original);
 assert.equal(freed.length,1);assert.equal(freed[0][1],8192);
 p.call(3,23n,new Uint8Array(),4096);
 p.e.untilFailure=Infinity;assert.equal(p.reserveIo(8192),8192);p.close();
});
test('load refuses an invalid declared I/O limit before compiling',async()=>{
 const manifest={...corpus.base_manifest,target:'wasm32-unknown-unknown',imports:[]};
 for(const limit of [4095,33554433,NaN,Infinity,8192.5])await assert.rejects(ModuleProvider.load(manifest,new ArrayBuffer(0),4096,limit),/I\/O capacity/);
});
