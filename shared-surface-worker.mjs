// The coordinator owns layer barriers. Tile workers only write their assigned
// next-layer and choice ranges and read the completed previous layer.
const generation=crypto.randomUUID();
let kernel,manifest,model,memory,pool=[],layer=0,queries=0,run=0,cancelled=false,diagnostics=false;
function tileCall(worker,data){return new Promise((resolve,reject)=>{
 const timer=setTimeout(()=>{worker.terminate();reject(Error('Shared surface child timed out'));},120000);
 const fail=error=>{clearTimeout(timer);reject(error);};
 worker.onmessage=({data})=>{clearTimeout(timer);data.error?reject(Error(data.error)):resolve(data);};
 worker.onerror=e=>fail(Error(e.message));worker.onmessageerror=()=>fail(Error('Unreadable shared surface child response'));
 try{worker.postMessage(data);}catch(error){fail(error);}
});}

function bytes(count=0,target=0,capacities=[]){
 const m=manifest,d=m.maxima.length,jobs=m.retained_families.length,stride=8+8*d+jobs*(4+4*d),base=128+4*d;
 const out=new Uint8Array(base+count*stride),v=new DataView(out.buffer),u=(at,n)=>v.setUint32(at,n,true),wide=(at,n)=>v.setBigUint64(at,BigInt(n),true);
 [1,cancelled?3:layer<jobs?0:1,run,m.table_layout==='count-resource'?1:0,pool.length||1,d,model.families.length,jobs,m.family_substitution_upper??0xffffffff,layer,count,stride,m.shape.varying_dimensions].forEach((n,i)=>u(4*i,n));
 [m.layer_updates.slice(0,layer).reduce((a,b)=>a+b,0),queries,m.cells,m.shape.estimated_surface_updates,m.shape.estimated_general_scan,m.shape.workspace_bytes].forEach((n,i)=>wide(64+8*i,n));
 m.maxima.forEach((n,i)=>u(128+4*i,n));
 const input=new Uint32Array(memory.buffer,m.capacities,d),witness=new Uint32Array(memory.buffer,m.witness,jobs);
 for(let q=0;q<count;q++){
  input.set(capacities[q]);const scheduled=kernel.query();
  if(scheduled<0)throw Error('Compiled query outside domain');
  if(kernel.bound()<scheduled)throw Error('Compiled bound disagrees with exact table');
  const at=base+q*stride;u(at,scheduled);u(at+4,scheduled);let j=0;const totals=Array(d).fill(0);
  for(let i=0;i<jobs;i++)if(witness[i]!==0xffffffff){const demand=m.retained_families[i],loads=model.families[demand]?.[witness[i]];if(!loads)throw Error('Compiled witness outside source');const a=at+8+8*d+j*(4+4*d);u(a,demand);loads.forEach((n,r)=>{u(a+4+4*r,n);totals[r]+=n;});j++;}
  if(j!==scheduled)throw Error('Compiled witness count mismatch');totals.forEach((n,r)=>wide(at+8+8*r,n));queries++;
 }
 wide(72,queries);return out;
}
self.onmessage=async({data})=>{
 const operationStarted=performance.now();
 const receivedAt=diagnostics?performance.timeOrigin+performance.now():0;
 try{
  if(data.op==='prepare'){
   ({manifest,model}=data);diagnostics=Boolean(data.diagnostics);if(!Array.isArray(manifest.layer_updates))throw Error('Scheduling assets changed. Reload this page to load the updated compiler.');memory=data.memory??new WebAssembly.Memory({initial:manifest.pages,maximum:manifest.pages,shared:true});
   const module=data.module??await WebAssembly.compile(data.bytes);kernel=(await WebAssembly.instantiate(module,{env:{memory}})).exports;
   const n=Math.min(data.threads??1,Math.max(1,Math.ceil(manifest.cells/manifest.tile_cells)));
   if(!data.tile&&n>1)for(let i=0;i<n;i++){const worker=new Worker(new URL('./shared-surface-worker.mjs',import.meta.url),{type:'module'});pool.push(worker);await tileCall(worker,{op:'prepare',manifest,model,module,memory,threads:1,tile:true});}
   self.postMessage({ready:true,workers:pool.length||1});return;
  }
  if(data.op==='ready'){
   if(!kernel||run!==0||data.kernel_sha256!==manifest.reductions.kernel_sha256||data.spec_sha256!==manifest.spec_sha256)throw Error('Stale shared-surface readiness request');
   for(const name of ['init','build','query','bound',...manifest.retained_families.flatMap((_,i)=>['layer_'+i,'serial_layer_'+i])])if(typeof kernel[name]!=='function')throw Error('Missing shared-surface export: '+name);
   // Empty tile ranges and an out-of-domain query cannot build a table or
   // extract a witness. Serial entry points have no inert mode yet.
   for(let i=0;i<manifest.retained_families.length;i++)kernel['layer_'+i](manifest.previous,manifest.next,0,0);
   const capacities=new Uint32Array(memory.buffer,manifest.capacities,manifest.maxima.length),saved=capacities.slice();
   try{capacities[0]=manifest.maxima[0]+1;if(kernel.query()!==-1)throw Error('Shared-surface query guard failed');}
   finally{capacities.set(saved);}
   if(!Number.isInteger(kernel.bound()))throw Error('Shared-surface bound probe failed');
   // Probe shared-memory recipients in order so temporary input words never race.
   const children=[];for(const worker of pool)children.push(await tileCall(worker,data));
   self.postMessage({ready:true,operationMs:performance.now()-operationStarted,...(diagnostics?{timing:{receivedAt,finishedAt:performance.timeOrigin+performance.now()}}:{}),generation,kernel_sha256:manifest.reductions.kernel_sha256,spec_sha256:manifest.spec_sha256,contexts:1+children.reduce((sum,child)=>sum+child.contexts,0),coverage:['empty-tile-range','query-domain-guard','bound-entry'],unprobed:['init','build','serial-layer-entry','solver-loops'],children});return;
  }
  if(data.op==='tile'){kernel[data.function](data.previous,data.next,data.start,data.end);self.postMessage({done:true});return;}
  if(data.op==='start'){run=data.run;layer=0;queries=0;cancelled=false;kernel.init();}
  else if(data.op==='advance'){
   const end=Math.min(layer+data.layers,manifest.retained_families.length);
   for(;layer<end;layer++){
    const previous=layer%2?manifest.next:manifest.previous,next=layer%2?manifest.previous:manifest.next;
    if(!pool.length)(kernel['serial_layer_'+layer]??kernel['layer_'+layer])(previous,next,0,manifest.cells);
    else{
     const tiles=Math.ceil(manifest.cells/manifest.tile_cells),per=Math.ceil(tiles/pool.length)*manifest.tile_cells;
     await Promise.all(pool.map((worker,i)=>tileCall(worker,{op:'tile',function:'layer_'+layer,previous,next,start:Math.min(i*per,manifest.cells),end:Math.min((i+1)*per,manifest.cells)})));
    }
   }
  }else if(data.op==='cancel')cancelled=true;
  else if(data.op!=='query')throw Error('Unknown shared-surface operation');
  if(data.op==='query'&&(cancelled||layer!==manifest.retained_families.length))throw Error('Shared table is not ready');
  const output=bytes(data.capacities?.length??0,data.target,data.capacities),reply=diagnostics?{output,operationMs:performance.now()-operationStarted,timing:{receivedAt,finishedAt:performance.timeOrigin+performance.now()}}:{output,operationMs:performance.now()-operationStarted};self.postMessage(reply,[output.buffer]);
 }catch(error){self.postMessage({error:error.message});}
};
