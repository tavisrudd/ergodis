// Observe the nested Worker directly: DuckDB may leave its RPC promises pending.
export function createDuckDBWorker() {
  const worker=new Worker('/ergodis/sbom-vendor/duckdb-browser-eh.worker.js');
  let failed=false;
  const fail=()=>{
    if(failed)return;failed=true;
    self.postMessage({fatal:true,error:'DuckDB worker failed'});
    worker.terminate();self.close();
  };
  worker.addEventListener('error',event=>{event.preventDefault();fail();});
  worker.addEventListener('messageerror',fail);
  return worker;
}
