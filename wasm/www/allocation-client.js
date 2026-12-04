import {compiledCoreModule} from './compiled-module.js';

/** One prepared specialization per disposable Worker, with single-flight RPC. */
export class AllocationClient {
  #worker; #pending; #id=0; #closed=false; #signal; #abort; #timeout; #progress; #progressHz;
  constructor({signal,timeoutMs=30000,onProgress,progressHz=12}={}) {
    this.#progress=onProgress;this.#progressHz=Math.max(1,Math.min(12,Number.isFinite(progressHz)?progressHz:12));
    this.#signal=signal;this.#timeout=timeoutMs;
    this.#worker=new Worker(new URL('./allocation-worker.js',import.meta.url),{type:'module'});
    this.#worker.onmessage=({data})=>{
      if(!this.#pending||data.id!==this.#pending.id)return;
      if(data.error){this.close(Error(data.error));return;}
      if(data.progress){try{this.#progress?.({...data.progress,at:data.at});}catch(error){this.close(error);}return;}
      const pending=this.#pending;this.#pending=null;clearTimeout(pending.timer);pending.resolve(data);
    };
    this.#worker.onerror=event=>this.close(Error(event.message||'Allocation worker failed'));
    this.#worker.onmessageerror=()=>this.close(Error('Unreadable allocation response'));
    this.#abort=()=>this.close(new DOMException('Stopped','AbortError'));
    if(signal?.aborted)this.#abort();else signal?.addEventListener('abort',this.#abort,{once:true});
  }
  prepare(input) {
    return this.#call('prepare',{input:JSON.stringify(input)},true).then(({result})=>result);
  }
  async markReady(){return (await this.#call('ready')).result.at;}
  independent(){return this.#call('independent',{reportProgress:!!this.#progress,progressHz:this.#progressHz});}
  surface(capacities){
    if(!Array.isArray(capacities)||capacities.length>4096||capacities.some(c=>!Array.isArray(c)||c.some(x=>!Number.isInteger(x)||x<0||x>0xffffffff)))return Promise.reject(Error('Invalid capacity queries'));
    return this.#call('surface',{capacities,reportProgress:!!this.#progress,progressHz:this.#progressHz});
  }
  /** Read another capacity from the completed table without rebuilding it. */
  query(capacities){
    if(!Array.isArray(capacities)||capacities.length>4096||capacities.some(c=>!Array.isArray(c)||c.some(x=>!Number.isInteger(x)||x<0||x>0xffffffff)))return Promise.reject(Error('Invalid capacity queries'));
    return this.#call('query',{capacities});
  }
  #call(operation,fields={},load=false){
    if(this.#closed)return Promise.reject(new DOMException('Closed','AbortError'));
    if(this.#pending)return Promise.reject(Error('Allocation client is busy'));
    const id=++this.#id;
    return new Promise((resolve,reject)=>{
      const timer=setTimeout(()=>this.close(Error('Allocation request timed out')),this.#timeout);
      this.#pending={id,resolve,reject,timer};
      const post=module=>{if(this.#closed)return;try{this.#worker.postMessage({id,operation,...fields,...(module?{module}: {})});}catch(error){this.close(error);}};
      if(load)compiledCoreModule().then(post,error=>this.close(error));else post();
    });
  }
  close(error=new DOMException('Closed','AbortError')){
    if(this.#closed)return;this.#closed=true;
    this.#signal?.removeEventListener('abort',this.#abort);this.#worker.terminate();
    if(this.#pending){clearTimeout(this.#pending.timer);this.#pending.reject(error);this.#pending=null;}
  }
}
