import init, {AllocationKernel} from './pkg/ergodis_wasm.js';
let kernel,source,built=false;
self.onmessage = async ({data}) => {
  const {id,operation} = data;
  try {
    let result;
    if (operation === 'prepare') {
      if (kernel) throw Error('Already prepared');
      await init({module_or_path:data.module});
      const started=performance.now();
      source=JSON.parse(data.input);
      const compiling=performance.now();kernel=new AllocationKernel(data.input);
      if(typeof kernel.queryDense!=='function')throw Error('Allocation runtime needs compact query output; refresh its build');
      const finished=performance.now();result={preparation_ms:finished-started,compilation_ms:finished-compiling,other_setup_ms:compiling-started};
    } else {
      if (!kernel) throw Error('Not prepared');
      if (operation === 'ready') result={at:performance.timeOrigin+performance.now()};
      else if (operation === 'independent') {
        const solve=performance.now();result=JSON.parse(kernel.independentMinimumJson());
        result.execution_and_output_ms=performance.now()-solve;
      }
      else if (operation === 'surface' || operation === 'query') {
        if(operation==='query'&&!built)throw Error('Build the surface before querying');
        const started=performance.now();let messages=0,post_ms=0,last=started;
        const interval=1000/Math.max(1,Math.min(12,Number.isFinite(data.progressHz)?data.progressHz:12));
        const report=(phase,jobs,queries)=>{
          if(!data.reportProgress)return;
          const now=performance.now();if(now-last<interval)return;last=now;
          const posting=performance.now();
          self.postMessage({id,progress:{phase,completed_jobs:jobs,total_jobs:source.families.length,completed_queries:queries,total_queries:data.capacities.length,work_units:typeof kernel.surfaceTransitions==='function'?kernel.surfaceTransitions():0},at:performance.timeOrigin+now});
          post_ms+=performance.now()-posting;messages++;
        };
        if(operation==='surface'){
        if(data.reportProgress&&typeof kernel.resetSurface==='function'&&typeof kernel.advanceSurface==='function'){kernel.resetSurface();let jobs=0;do{jobs=kernel.advanceSurface(4);if(jobs<0)throw Error('Not a capacity surface');report('build',jobs,0);}while(jobs<source.families.length);}
        else kernel.buildSurface();
        built=true;
        }
        const build_ms=operation==='surface'?performance.now()-started:0;
        report('query',source.families.length,0);
        const querying=performance.now();
        const answers=data.capacities.map(capacity=>{
          const words=kernel.queryDense(new Uint32Array(capacity));
          if(words.length<8||words[0]!==1||words[2]!==source.families.length||words[3]!==0||words.length!==8+words[2])throw Error('Invalid compact allocation output');
          const work=words[4]+4294967296*words[5],workspace=words[6]+4294967296*words[7];
          if(!Number.isSafeInteger(work)||!Number.isSafeInteger(workspace))throw Error('Allocation counter exceeds host range');
          return {scheduled:words[1],cost:null,choices:Array.from(words.subarray(8)),work_units:work,workspace_bytes:workspace};
        });
        const query_output_ms=performance.now()-querying,checking=performance.now();
        for(let i=0;i<answers.length;i++){
          const answer=answers[i],loads=new Array(source.dimensions).fill(0);let count=0;
          if(answer.choices.length!==source.families.length)throw Error('Witness shape mismatch');
          for(let j=0;j<answer.choices.length;j++){
            const choice=answer.choices[j];if(choice===0xffffffff)continue;
            const option=source.families[j][choice];if(!option)throw Error('Invalid witness option');
            count++;for(let r=0;r<loads.length;r++)loads[r]+=option[r];
          }
          if(count!==answer.scheduled||loads.some((load,r)=>load>data.capacities[i][r]))throw Error('Invalid allocation witness');
          if((i&31)===31)report('query',source.families.length,i+1);
        }
        const verification_ms=performance.now()-checking;
        result={answers,build_ms,query_output_ms,verification_ms,witnesses_verified:true,progress_messages:messages,progress_post_ms:post_ms,worker_ms:performance.now()-started};
      } else throw Error('Unknown allocation operation');
    }
    self.postMessage({id,result,at:performance.timeOrigin+performance.now()});
  } catch(error) {self.postMessage({id,error:String(error)});}
};
