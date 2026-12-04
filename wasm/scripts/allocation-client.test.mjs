import test from 'node:test';
import assert from 'node:assert/strict';
class WorkerStub {
 static instances=[];
 constructor(){WorkerStub.instances.push(this);this.messages=[];}
 postMessage(data){this.messages.push(data);}
 terminate(){this.terminated=true;}
 reply(data){this.onmessage({data});}
}
globalThis.Worker=WorkerStub;
const {AllocationClient}=await import('../www/allocation-client.js');
test('single flight, request identity and close reject pending work',async()=>{
 const client=new AllocationClient();const worker=WorkerStub.instances.at(-1);
 const pending=client.markReady();await assert.rejects(client.markReady(),/busy/);
 worker.reply({id:999,result:{at:0}});
 worker.reply({id:worker.messages[0].id,result:{at:42}});assert.equal(await pending,42);
 const stopped=client.markReady();client.close();await assert.rejects(stopped,/Closed/);assert(worker.terminated);
});
test('abort and worker failure terminate immediately; invalid uint queries do not post',async()=>{
 const controller=new AbortController(),client=new AllocationClient({signal:controller.signal});
 const worker=WorkerStub.instances.at(-1);
 await assert.rejects(client.surface([[-1]]),/Invalid capacity/);assert.equal(worker.messages.length,0);
 const pending=client.markReady();controller.abort();await assert.rejects(pending,{name:'AbortError'});assert(worker.terminated);
 const failed=new AllocationClient(),other=WorkerStub.instances.at(-1);const request=failed.markReady();
 other.onmessageerror();await assert.rejects(request,/Unreadable/);assert(other.terminated);
});
test('unresponsive worker times out and is not reused',async()=>{
 const client=new AllocationClient({timeoutMs:5}),worker=WorkerStub.instances.at(-1);
 await assert.rejects(client.markReady(),/timed out/);assert(worker.terminated);
 await assert.rejects(client.markReady(),/Closed/);
});
test('progress preserves pending operation; terminal, cancellation and stale IDs stay authoritative',async()=>{
 const samples=[],client=new AllocationClient({onProgress:p=>samples.push(p),progressHz:8}),worker=WorkerStub.instances.at(-1);
 const result=client.surface([[1,2]]),request=worker.messages[0];assert.equal(request.progressHz,8);
 worker.reply({id:request.id+1,progress:{work_units:99},at:1});assert.equal(samples.length,0);
 worker.reply({id:request.id,progress:{work_units:4},at:2});assert.equal(samples[0].work_units,4);
 await assert.rejects(client.markReady(),/busy/);
 worker.reply({id:request.id,result:{answers:[]},at:3});assert.deepEqual((await result).result.answers,[]);
 const pending=client.surface([[1,2]]);client.close();await assert.rejects(pending,/Closed/);
 worker.reply({id:worker.messages.at(-1).id,progress:{work_units:200},at:4});assert.equal(samples.length,1);
});
test('query sends new capacities without asking the worker to build again',async()=>{
 const client=new AllocationClient(),worker=WorkerStub.instances.at(-1);
 await assert.rejects(client.query([[1.5,2]]),/Invalid capacity/);
 const pending=client.query([[3,0]]),request=worker.messages.at(-1);
 assert.equal(request.operation,'query');assert.deepEqual(request.capacities,[[3,0]]);
 worker.reply({id:request.id,result:{answers:[{scheduled:2}],build_ms:0}});
 assert.equal((await pending).result.build_ms,0);client.close();
});
