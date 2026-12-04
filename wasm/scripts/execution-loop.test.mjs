import test from 'node:test';
import assert from 'node:assert/strict';
import {executionLoop} from '../www/execution-loop.js';
function checkpoint(state=0,n=0){const output=new Uint8Array(64),v=new DataView(output.buffer);v.setUint32(0,1,true);v.setUint32(4,state,true);v.setBigUint64(16,BigInt(n),true);return {status:0,output};}
for(const hz of [8,12])test(`worker checkpoints cap interim publication at ${hz} Hz and finish immediately`,()=>{
 let time=0,n=0;const tasks=[],posts=[];
 executionLoop({hz,now:()=>time,schedule:f=>tasks.push(f),step:()=>{time+=3;return checkpoint(++n===100?1:0,n);},publish:p=>posts.push({...p,time})});
 while(tasks.length)tasks.shift()();
 assert.equal(n,100);assert.equal(posts.at(-1).terminal,true);assert.equal(posts.at(-1).time,300);
 assert.equal(posts.filter(p=>p.terminal).length,1);
 const interim=posts.filter(p=>!p.terminal);assert.ok(interim.length>0);
 for(let i=0;i<interim.length;i++)assert.ok(interim[i].time-(interim[i-1]?.time??0)>=1000/hz);
});
test('controller admits work between advances and never advances after cancellation',()=>{
 let epoch=0,n=0;const tasks=[],seen=[],posts=[];
 const cancel=executionLoop({schedule:f=>tasks.push(f),step:()=>{seen.push(epoch);return checkpoint(0,++n);},publish:p=>posts.push(p)});
 tasks.shift()();epoch=1;tasks.shift()();cancel();tasks.shift()();
 assert.deepEqual(seen,[0,1]);assert.equal(posts.length,0);
});
for(const state of [1,2,3])test(`terminal state ${state} is immediate without an interim post`,()=>{
 const tasks=[],posts=[];executionLoop({schedule:f=>tasks.push(f),step:()=>checkpoint(state),publish:p=>posts.push(p)});tasks.shift()();
 assert.equal(posts.length,1);assert.equal(posts[0].terminal,true);assert.equal(tasks.length,0);
});
test('malformed provider output fails once and stops scheduling',()=>{
 const tasks=[],posts=[];executionLoop({schedule:f=>tasks.push(f),step:()=>({status:0,output:new Uint8Array(2)}),publish:p=>posts.push(p)});tasks.shift()();
 assert.match(String(posts[0].error),/checkpoint size/);assert.equal(tasks.length,0);
});
test('first 20ms retains actual fine checkpoints in one terminal delivery',()=>{
 let time=0,n=0;const tasks=[],posts=[];
 executionLoop({now:()=>time,schedule:f=>tasks.push(f),step:()=>{time+=1;return checkpoint(++n===18?1:0,n);},publish:p=>posts.push(p)});
 while(tasks.length)tasks.shift()();
 assert.equal(posts.length,1);assert.deepEqual([...posts[0].history.times],Array.from({length:18},(_,i)=>i+1));
 const v=new DataView(posts[0].history.bytes.buffer);for(let i=0;i<18;i++)assert.equal(v.getBigUint64(i*64+16,true),BigInt(i+1));
});
test('early ring wraps without waiting, reports loss and retains chronological samples',()=>{
 let time=0,n=0;const tasks=[],posts=[];
 executionLoop({now:()=>time,schedule:f=>tasks.push(f),step:()=>{time+=0.01;return checkpoint(++n===600?1:0,n);},publish:p=>posts.push(p)});
 while(tasks.length)tasks.shift()();
 const h=posts[0].history,v=new DataView(h.bytes.buffer);assert.equal(h.times.length,512);assert.equal(h.dropped,88);
 assert.equal(v.getBigUint64(16,true),89n);assert.equal(v.getBigUint64(511*64+16,true),600n);
 for(let i=1;i<h.times.length;i++)assert.ok(h.times[i]>h.times[i-1]);
});

test('ready request can advance immediately without an extra initial task',()=>{
 const tasks=[],posts=[];executionLoop({startImmediately:true,schedule:f=>tasks.push(f),step:()=>checkpoint(1),publish:p=>posts.push(p)});assert.equal(tasks.length,0);assert.equal(posts.length,1);assert.equal(posts[0].terminal,true);
});

for (const actual of [1,2,3]) test(`search-progress version two rejects mixed schema ${actual}`,()=>{
 const tasks=[],posts=[];
 executionLoop({checkpointVersion:2,schedule:f=>tasks.push(f),step:()=>{const r=checkpoint(1);new DataView(r.output.buffer).setUint32(0,actual,true);return r;},publish:p=>posts.push(p)});
 tasks.shift()();assert.equal(posts.length,1);assert.equal(posts[0].terminal,true);
 assert.equal(!!posts[0].error,actual!==2);
});
