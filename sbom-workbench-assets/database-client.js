export class DatabaseClient {
  constructor({workerURL=new URL('./database-worker.js',import.meta.url),onFailure=()=>{}}={}) {
    this.next=0;this.pending=new Map();this.onFailure=onFailure;
    this.worker=new Worker(workerURL,{type:'module'});
    this.worker.onmessage=({data})=>{
      if(data.fatal){const error=Error('DuckDB worker failed. Reload the page to retry.');error.code='duckdb-worker';this.close(error);this.onFailure(error);return;}
      const p=this.pending.get(data.id);if(!p)return;this.pending.delete(data.id);
      data.error?p.reject(Error(data.error)):p.resolve(data.result);
    };
    this.worker.onerror=event=>{if(this.closed)return;const error=Error('Database worker failed'+(event.message?': '+event.message:''));this.close(error);this.onFailure(error);};
    this.worker.onmessageerror=()=>{if(this.closed)return;const error=Error('Unreadable database worker response');this.close(error);this.onFailure(error);};
  }
  call(op,args={}) {
    if(this.closed)return Promise.reject(this.closeError);
    const id=++this.next;
    return new Promise((resolve,reject)=>{
      this.pending.set(id,{resolve,reject});
      try{this.worker.postMessage({...args,id,op});}catch(error){this.pending.delete(id);reject(error);}
    });
  }
  close(error=Error('Closed')) {
    if(this.closed)return;this.closed=true;this.closeError=error;this.worker.terminate();
    for(const p of this.pending.values())p.reject(error);this.pending.clear();
  }
}
