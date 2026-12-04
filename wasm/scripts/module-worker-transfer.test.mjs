import test from 'node:test';
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {runInNewContext} from 'node:vm';
import {webcrypto} from 'node:crypto';
import {executionLoop} from '../www/execution-loop.js';
test('worker transfers only owned readout snapshots, retaining provider memory and request isolation',async()=>{
 const memory=new Uint8Array([1,2,3]),sent=[],snapshots=[];
 const reservations=[],provider={descriptor:{kind:'test'},reserveIo(capacity){reservations.push(capacity);return capacity;},callWithDiagnostic(_op,_handle,input){memory[0]=input[0]??0;const output=memory.slice(0,input.length?3:0);snapshots.push(output);return {status:input[0]===9?1:0,output,...(input[0]===9?{diagnostic:{kind:'diagnostic_unavailable',status:1,operation:5,reason:'missing_readout'}}:{})};},close(){}};
 const self={postMessage(message,transfer=[]){sent.push(structuredClone(message,{transfer}));}};
 const source=(await readFile(new URL('../www/module-worker.js',import.meta.url),'utf8')).replace(/^import .*;\n/gm,'');
 runInNewContext(source,{self,crypto:webcrypto,performance,init:async()=>{},inspectManifest:x=>x,ModuleProvider:{load:async()=>provider},Map,Promise,Error});
 const invoke=async data=>{self.onmessage({data});await new Promise(setImmediate);return sent.at(-1);};
 const loaded=await invoke({id:1,op:'load'}),generation=loaded.result.generation,handle=loaded.result.handle;
 for(const [id,input] of [[2,new Uint8Array([7])],[3,new Uint8Array([9])],[4,new Uint8Array()]]){
  const response=await invoke({id,op:'call',provider:handle,generation,operation:5,input,capacity:3});
  assert.equal(response.id,id);assert.equal(snapshots.at(-1).buffer.byteLength,0);
  assert.equal(memory.buffer.byteLength,3);assert.deepEqual([...response.result.output],input.length?[input[0],2,3]:[]);
 }
 assert.equal(sent[2].result.status,1);
 assert.deepEqual(sent[2].result.diagnostic,{kind:'diagnostic_unavailable',status:1,operation:5,reason:'missing_readout'});
 assert.deepEqual([...sent[1].result.output],[7,2,3]);
 const clock=await invoke({id:5,op:'clock',provider:handle,generation});assert.equal(typeof clock.result,'number');
 const reserved=await invoke({id:6,op:'reserve-io',provider:handle,generation,capacity:8192});
 assert.equal(reserved.result,8192);assert.deepEqual(reservations,[8192]);assert.equal(memory.buffer.byteLength,3);
 const refused=await invoke({id:7,op:'reserve-io',provider:handle,generation:'stale',capacity:16384});assert.match(refused.error,/stale host generation/);assert.deepEqual(reservations,[8192]);
 const stale=await invoke({id:8,op:'call',provider:handle,generation:'stale'});assert.match(stale.error,/stale host generation/);
});
test('failed checkpoint publishes its retrieved diagnostic before another step',async()=>{
 const sent=[];let calls=0;
 const provider={descriptor:{execution_contract:{readouts:[{id:0,output_format:'execution-checkpoint.le.v1',output_stride:64,effect:'advance'}]}},
  callWithDiagnostic(){calls++;return {status:3,output:new Uint8Array(),diagnostic:{kind:'diagnostic_unavailable',status:3,operation:3,reason:'readout_rejected'}};},close(){}};
 const self={postMessage(message){sent.push(message);}};
 const source=(await readFile(new URL('../www/module-worker.js',import.meta.url),'utf8')).replace(/^import .*;\n/gm,'');
 runInNewContext(source,{self,crypto:webcrypto,performance,init:async()=>{},inspectManifest:x=>x,ModuleProvider:{load:async()=>provider},executionLoop,Map,Promise,Error,Uint8Array,DataView});
 const invoke=async data=>{self.onmessage({data});await new Promise(setImmediate);return sent.at(-1);};
 const loaded=await invoke({id:1,op:'load'});
 const input=new Uint8Array(12);
 const failed=await invoke({id:2,op:'execute-loop',provider:loaded.result.handle,generation:loaded.result.generation,handle:1n,input,maxBatch:1,hz:8});
 assert.equal(calls,1);assert.equal(failed.error_detail.kind,'provider_refusal');
 assert.equal(failed.error_detail.status,3);
 assert.deepEqual(failed.error_detail.diagnostic,{kind:'diagnostic_unavailable',status:3,operation:3,reason:'readout_rejected'});
});
