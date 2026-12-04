import {compileComposition} from '/ergodis/shortcut-alt-assets/compiler-client.js';
import {DatalogClient,canonicalFacts,derivations} from '/ergodis/core/datalog-client.js';
import {COLUMNS,STRIPES,sourceFor,replay,serviceProgram,replayServices,PLAYER} from './model.js';
export class RecoveryEngine {
  constructor(){this.atlas=[];this.datalog=null;this.queue=Promise.resolve();}
  close(){this.datalog?.close();}
  async prepare(progress=()=>{}) {
    this.datalog?.close();this.datalog=null;this.queue=Promise.resolve();this.atlas=[];const started=performance.now();let compileMs=0,tableBytes=0;
    for(let mask=0;mask<16;mask++) {
      progress(`Compiling availability ${mask+1}/16…`,mask);
      const {source,available}=sourceFor(mask),result=await compileComposition(source);
      const instance=await WebAssembly.instantiate(await WebAssembly.compile(new Uint8Array(result.emitted.wasm)));
      const row={mask,source,available,result,instance};
      row.plans=COLUMNS.map((_,rack)=>this.kernel(row,rack));
      row.dataLost=[0,1].some(rack=>!row.plans[rack].reachable);
      this.atlas.push(row);compileMs+=result.compile_ms;tableBytes+=result.emitted.costs.length*8;
    }
    for(let mask=0;mask<16;mask++) {
      progress(`Checking dependency and access rules ${mask+1}/16…`,mask+16);
      this.atlas[mask].services=await this.services(mask,false);
    }
    this.preparation={wall_ms:performance.now()-started,compile_ms:compileMs,table_bytes:tableBytes,availability_states:16,plans:64,reachable_plans:this.atlas.reduce((sum,row)=>sum+row.plans.filter(plan=>plan.reachable).length,0),stripes:STRIPES};
    return this.preparation;
  }
  kernel(row,rack) {
    const {emitted}=row.result,target=COLUMNS[rack];
    if(target.some((bit,index)=>bit&&!emitted.active_rows.includes(index)))return {reachable:false,cost:null,reads:[]};
    const key=emitted.active_rows.reduce((key,index,bit)=>key|(target[index]<<bit),0),cost=row.instance.exports.cost(key)>>>0;
    if(cost===0xffffffff)return {reachable:false,cost:null,reads:[]};
    const encoded=row.instance.exports.plan(key)>>>0,labels=(row.available.length?row.available:[-1]).map((_,block)=>[(encoded>>>block)&1]);
    const answer=replay(row.mask,rack,labels,row.available);if(answer.cost!==cost)throw Error('Kernel cost disagrees with witness.');return answer;
  }
  prepared(mask,rack,route) {
    const start=performance.now(),row=this.atlas[mask],plan=route==='kernel'?this.kernel(row,rack):row.plans[rack];
    if(!plan.reachable)return {...plan,ms:performance.now()-start,route};
    // Each stripe has separate data; lift and replay the selected repair for every stripe.
    for(let stripe=0;stripe<STRIPES;stripe++){
      const labels=row.available.map(helper=>[Number(plan.reads.includes(helper))]);replay(mask,rack,labels,row.available);
    }
    return {...plan,ms:performance.now()-start,route,units:STRIPES,totalReads:plan.cost*STRIPES};
  }
  async fresh(mask,rack) {
    const row=this.atlas[mask],query=COLUMNS[rack],native=await compileComposition(row.source,{jobs:{sources:[row.source],queries:[query],cases:Array.from({length:STRIPES},()=>({source:0,query:0}))}});
    const start=performance.now();let plan;
    for(const answer of native.answers) {
      if(answer.reachable!==row.plans[rack].reachable||(answer.reachable&&answer.cost!==row.plans[rack].cost))throw Error('Fresh Rust solve disagrees with prepared optimum.');
      plan=answer.reachable?replay(mask,rack,answer.local_labels,row.available):{reachable:false,cost:null,reads:[]};
    }
    return {...plan,ms:native.solve_ms+performance.now()-start,route:'fresh',units:STRIPES,totalReads:plan.reachable?plan.cost*STRIPES:0};
  }
  services(mask,terminal=false) {
    const task=async()=>{
      if(!this.datalog)this.datalog=new DatalogClient();
      const program=canonicalFacts(serviceProgram(mask,this.atlas[mask].dataLost,terminal));
      const result=await this.datalog.evaluate({max_rows:128,program});
      const checked=await this.datalog.check();if(!checked.accepted||!checked.confirmed)throw Error('Service certificate was not independently confirmed.');
      const list=derivations(program,result.certificate).list;
      const down=list.filter(row=>row.relation==='down').map(row=>row.tuple[0]).sort((a,b)=>a-b);
      if(JSON.stringify(down)!==JSON.stringify(replayServices(mask,this.atlas[mask].dataLost)))throw Error('Dependency replay disagrees with Datalog.');
      const production=list.some(row=>row.relation==='can_access'&&row.tuple[0]===PLAYER&&row.tuple[1]===5);
      if(production!==terminal)throw Error('Nested production access does not match its policy.');
      return {down,production,checked:true,evaluate_ms:result.evaluateMs,check_ms:checked.checkMs,certificate:checked.record,derivations:list.map(row=>({relation:row.relation,tuple:[...row.tuple],rule:row.rule,premises:[...row.premises]}))};
    };
    const next=this.queue.then(task,task);this.queue=next.catch(()=>{});return next;
  }
}
