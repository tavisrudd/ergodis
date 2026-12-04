import test from 'node:test';
import assert from 'node:assert/strict';
import {readySchedule,longestChain,replay,lowerBound} from '../www/rollout-model.js';
const tasks=[{kind:'rebuild',predecessors:[]},{kind:'rebuild',predecessors:[]},{kind:'rebuild',predecessors:[1]},{kind:'deploy',predecessors:[2]}];
test('ready-task order can delay a critical chain despite a valid schedule',()=>{
 const ordinary=readySchedule(tasks,[1,1]),better=[[1],[2],[0,3]];
 assert.equal(replay(tasks,[1,1],ordinary),null);assert.equal(replay(tasks,[1,1],better),null);
 assert.equal(ordinary.length,4);assert.deepEqual(longestChain(tasks),[1,2,3]);assert.equal(lowerBound(tasks,[1,1])[0],3);
 assert.equal(readySchedule(tasks,[2,1]).length,3);
});
test('empty and cyclic schedules remain explicit',()=>{
 assert.deepEqual(readySchedule([],[1,1]),[]);assert.deepEqual(longestChain([]),[]);
 const cycle=[{kind:'rebuild',predecessors:[1]},{kind:'rebuild',predecessors:[0]}];
 assert.throws(()=>readySchedule(cycle,[1,1]),/cycle/);assert.throws(()=>longestChain(cycle),/cycle/);
});
