// Each compilation owns an isolated Rust provider; termination releases its heap.
export function compileComposition(source,{zeroRows,baseline=false,solveOnly=false,query,jobs,onProgress=()=>{}}={}) {
  return new Promise((resolve,reject)=>{
    let lastStage='Starting the compiler worker';
    const workerUrl=new URL('./compiler-worker.js',import.meta.url);
    // A worker can start long after page load; the live route survives asset revision changes.
    workerUrl.pathname=workerUrl.pathname.replace(/^\/_assets\/[^/]+\//,'/');
    const worker=new Worker(workerUrl,{type:'module'});
    const timer=setTimeout(()=>finish(Error('Ergodis compilation exceeded 120 seconds.')),120000);
    const finish=(error,result)=>{clearTimeout(timer);worker.terminate();error?reject(error):resolve(result);};
    worker.onmessage=event=>{const message=event.data;if(message.progress){lastStage=message.progress;onProgress(message.progress,message);}else finish(message.error?Error(message.error):null,message.result);};
    worker.onerror=event=>finish(Error((event.message||'The compiler worker stopped')+' during '+lastStage+(event.filename?' ('+event.filename+':'+event.lineno+')':'')));
    worker.postMessage({source,zeroRows,baseline,solveOnly,query,jobs});
  });
}
