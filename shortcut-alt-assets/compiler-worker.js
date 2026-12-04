import {ModuleProvider} from '/ergodis/core/module-host.js';
const encode=value=>new TextEncoder().encode(JSON.stringify(value));
const decode=bytes=>JSON.parse(new TextDecoder().decode(bytes));
const word=value=>{const bytes=new Uint8Array(4);new DataView(bytes.buffer).setUint32(0,value,true);return bytes;};
const handle=bytes=>new DataView(bytes.buffer,bytes.byteOffset).getBigUint64(0,true);
self.onmessage=async({data:{source,zeroRows,baseline,solveOnly,query,jobs}})=>{
  let provider;
  const progress=text=>self.postMessage({progress:text});
  try {
    progress('Loading Ergodis Rust compiler…');
    const manifestResponse=await fetch('/ergodis/modules/composition/manifest.json',{cache:'no-store'});
    if(!manifestResponse.ok)throw Error('Compiler manifest load failed: HTTP '+manifestResponse.status);
    const manifest=await manifestResponse.json();
    const artifactResponse=await fetch('/ergodis/modules/composition/'+manifest.artifact);
    if(!artifactResponse.ok)throw Error('Compiler module load failed: HTTP '+artifactResponse.status);
    const bytes=await artifactResponse.arrayBuffer();
    provider=await ModuleProvider.load(manifest,bytes,1<<20);
    const invoke=(op,h,input,capacity)=>{const result=provider.call(op,h,input,capacity);if(result.status)throw Error('Ergodis compiler refused operation '+op+': '+result.status);return result.output;};
    const workspace=plan=>handle(invoke(2,plan,word(1),8));
    if(jobs) {
      // Inputs and the module are loaded before clocks. Each stripe gets a fresh Rust plan.
      const sources=jobs.sources.map(encode),inputs=jobs.queries.map(query=>{
        const body=encode({query}),input=new Uint8Array(body.length+4);input.set(body,4);return input;
      }),answers=[];let solveMs=0;
      for(let i=0;i<jobs.cases.length;i++) {
        const item=jobs.cases[i],start=performance.now();
        const plan=handle(invoke(1,0n,sources[item.source],8)),work=workspace(plan);
        answers.push(decode(invoke(3,work,inputs[item.query],1<<20)));
        invoke(4,work,new Uint8Array(),0);invoke(4,plan,new Uint8Array(),0);
        solveMs+=performance.now()-start;
        if(i%64===0||i+1===jobs.cases.length)self.postMessage({progress:`Ergodis Rust: solved ${i+1} of ${jobs.cases.length} independent stripes…`,completed:i+1,total:jobs.cases.length,solve_ms:solveMs});
      }
      self.postMessage({result:{answers,solve_ms:solveMs,jobs:answers.length}});return;
    }
    let control=null;
    if(baseline) {
      progress('Checking the unshrunk representation against the compiler’s work budget…');
      const start=performance.now(),answer=provider.call(1,0n,encode(source),8);
      if(answer.status===3)control={status:'capacity',ms:performance.now()-start};
      else if(answer.status)throw Error('Unshrunk compilation failed: '+answer.status);
      else {
        const plan=handle(answer.output),compiled=decode(invoke(3,workspace(plan),word(1),65536));
        control={status:'compiled',ms:performance.now()-start,...compiled};
      }
    }
    progress(solveOnly?'Solving the same shrunken model with Ergodis Rust…':zeroRows?'Proving the zero-coordinate reduction and compiling the larger storage model…':'Compiling the admitted storage model…');
    const request=zeroRows?{schema:'zero-constrained-composition.v1',source,zero_rows:zeroRows}:source,encoded=encode(request);
    const start=performance.now(),plan=handle(invoke(1,0n,encoded,8)),compileMs=performance.now()-start;
    const work=workspace(plan);
    if(solveOnly) {
      const body=encode({query}),input=new Uint8Array(body.length+4);input.set(body,4);
      const answer=decode(invoke(3,work,input,1<<20));
      self.postMessage({result:{answer,solve_ms:performance.now()-start}});return;
    }
    const status=decode(invoke(3,work,word(1),65536));
    progress('Extracting exact minimum costs, original-shard witnesses and executable code…');
    const artifactStart=performance.now(),emitted=decode(invoke(3,work,word(3),1<<20));
    self.postMessage({result:{emitted,status,baseline:control,compile_ms:compileMs,artifact_ms:performance.now()-artifactStart}});
  }catch(error){self.postMessage({error:error.message});}
  finally{provider?.close();}
};
