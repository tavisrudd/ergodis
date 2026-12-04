// Private, explicitly packaged runtime adapter. Arbitrary provider imports remain rejected.
import {ModuleProvider,inspectDescriptor,DESCRIPTOR_CAPACITY,MAX_IO_CAPACITY} from '/ergodis/core/module-host.js';
import {installOwnerBroker} from './css-thread-broker.mjs';
import {inspectThreadManifest as inspect,threadRuntimeForSchema} from './thread-runtime.mjs';
installOwnerBroker();
const generation=crypto.randomUUID();let provider,pending=Promise.resolve();
const digest=async bytes=>Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',bytes)),x=>x.toString(16).padStart(2,'0')).join('');
self.onmessage=({data})=>{pending=pending.then(async()=>{
 const start=performance.now();try{let result,compilationMs;
 if(data.op==='inspect')result=inspect(data.manifest);
 else if(data.op==='load'){
  if(provider)throw Error('Already loaded');const m=inspect(data.manifest),config=threadRuntimeForSchema(m.schema),base=config.base;
  if(await digest(data.bytes)!==m.sha256)throw Error('Thread payload digest mismatch');
  await Promise.all(m.assets.map(async a=>{const response=await fetch(base+a.path);if(!response.ok||await digest(await response.arrayBuffer())!==a.sha256)throw Error('Runtime asset digest mismatch');}));
  const runtime=await import(config.entry);
  const e=await runtime.default({module_or_path:data.bytes});await runtime.initErgodisThreadPool(data.threads);
  if(!(e.memory.buffer instanceof SharedArrayBuffer)||e.ergodis_abi()!==1)throw Error('Shared provider ABI mismatch');
  const capacity=Math.max(DESCRIPTOR_CAPACITY,data.capacity),ioLimit=data.ioLimit??capacity;
  if(!Number.isSafeInteger(capacity)||capacity>MAX_IO_CAPACITY||!Number.isInteger(ioLimit)||ioLimit<capacity||ioLimit>MAX_IO_CAPACITY)throw Error('I/O capacity');
  provider=new ModuleProvider();Object.assign(provider,{e,context:e.ergodis_create(1),capacity,ioLimit,buffers:[]});
  for(const [name,size]of [['input',capacity],['output',capacity],['written',4]]){provider[name]=e.ergodis_alloc(size);provider.buffers.push([provider[name],size]);}
  const descriptor=provider.call(0,0n,new Uint8Array(),DESCRIPTOR_CAPACITY);if(descriptor.status)throw Error('Descriptor rejected');
  provider.descriptor=inspectDescriptor(JSON.parse(new TextDecoder().decode(descriptor.output)),m);
  result={handle:1,generation,descriptor:provider.descriptor};
 }else{
  if(data.generation!==generation||data.provider!==1||!provider)throw Error('Stale threaded session');
  if(data.op==='reserve-io')result=provider.reserveIo(data.capacity);
  else if(data.op==='clock')result=performance.timeOrigin+performance.now();
  else if(data.op==='call'){result=provider.call(data.operation,data.handle,data.input,data.capacity);if(data.operation===1)compilationMs=performance.now()-start;}
  else if(data.op==='close'){provider.close();provider=null;result=null;}
  else throw Error('Unsupported threaded operation');
 }
 self.postMessage({id:data.id,result,compilationMs,completedAt:performance.timeOrigin+performance.now(),operationMs:performance.now()-start},data.op==='call'?[result.output.buffer]:[]);
 }catch(error){self.postMessage({id:data.id,error:String(error)});}
 });};
