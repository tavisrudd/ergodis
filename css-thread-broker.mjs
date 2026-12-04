// Cold-start-only prototype: the page owns every pool Worker so cancellation
// never depends on a solver/owner processing another JavaScript message.
export function installOwnerBroker() {
  globalThis.Worker = class BrokerWorker extends EventTarget {
    constructor(url, options) {
      super();
      const channel = new MessageChannel();
      this.port = channel.port1;
      this.port.onmessage = ({data}) => {
        if(data.kind==='message')this.dispatchEvent(new MessageEvent('message',{data:data.data}));
        else this.dispatchEvent(new ErrorEvent('error',{message:data.message}));
      };
      self.postMessage({kind:'pool-spawn',url:String(url),options,port:channel.port2},[channel.port2]);
    }
    postMessage(data, transfer) {this.port.postMessage({kind:'post',data},transfer);}
    terminate() {this.port.postMessage({kind:'terminate'});this.port.close();}
  };
}
import {ComputeWorkerBudget} from './compute-budget.mjs';
let budget=new ComputeWorkerBudget();
export function configureComputeWorkers(options={}) {
  if(budget.active)throw Error('Cannot resize an active compute budget');
  budget=new ComputeWorkerBudget(options);return budget.configuration;
}
export function computeWorkerConfiguration(){return budget.configuration;}
export function createOwner(url,threads=1) {
  const release=budget.reserve(threads);
  let owner;
  try{owner=new Worker(url,{type:'module'});}catch(error){release();throw error;}
  const children=new Set(),ports=new Set();
  const terminate=owner.terminate.bind(owner);let closed=false;
  owner.addEventListener('message',event=>{
    const {data}=event;if(data.kind!=='pool-spawn')return;
    event.stopImmediatePropagation();
    const {port}=data;
    if(closed){port.close();return;}
    ports.add(port);
    const fail=error=>{
      owner.dispatchEvent(new ErrorEvent('error',{message:String(error)}));
      owner.terminate();
    };
    try {
      const address=new URL(data.url,location.href);
      if(address.origin!==location.origin||!(address.protocol==='blob:'||/\/(css|hadamard|scheduling)-thread-runtime\/pkg\/snippets\//.test(address.pathname))||children.size>=threads||data.options?.type!=='module')throw Error('unapproved pool worker');
      const child=new Worker(address,data.options);children.add(child);
      child.onmessage=({data})=>{try{port.postMessage({kind:'message',data});}catch(error){fail(error);}};
      child.onerror=event=>fail(event.message);
      port.onmessage=({data})=>{
        if(closed)return;
        try {
          if(data.kind==='post')child.postMessage(data.data);
          else if(data.kind==='terminate'){child.terminate();children.delete(child);port.close();ports.delete(port);}
          else throw Error('invalid pool message');
        }catch(error){fail(error);}
      };
      port.onmessageerror=()=>fail('pool message could not be decoded');
    }catch(error){fail(error);}
  });
  owner.terminate=()=>{
    if(closed)return;closed=true;
    for(const child of children)child.terminate();children.clear();
    for(const port of ports)port.close();ports.clear();
    terminate();release();
  };
  owner.addEventListener('error',()=>owner.terminate());
  return owner;
}

// Warm completed pools are evicted before another family reserves compute workers.
const idleResources = new Map();
export function retainIdleResource(family, release) { idleResources.set(family, release); }
export function releaseOtherIdleResources(family) {
  for (const [key, release] of idleResources) if (key !== family) {
    idleResources.delete(key); release();
  }
}
