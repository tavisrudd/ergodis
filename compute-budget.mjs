// One page-wide budget for compute workers, shared across solver/discovery pools.
export function computeBudget({hardwareConcurrency=globalThis.navigator?.hardwareConcurrency, fraction=0.75, override=null}={}) {
  const available=Number.isFinite(hardwareConcurrency)&&hardwareConcurrency>=1?Math.floor(hardwareConcurrency):1;
  if(!Number.isFinite(fraction)||fraction<=0||fraction>1)throw RangeError('CPU fraction must be in (0, 1]');
  if(override!==null&&(!Number.isSafeInteger(override)||override<1||override>Math.min(available,256)))throw RangeError('Invalid compute-worker override');
  return Object.freeze({available,workers:override??Math.min(256,Math.max(1,Math.floor(available*fraction))),fraction,override});
}
export class ComputeWorkerBudget {
  #active=0;
  constructor(options={}) {this.configuration=computeBudget(options);}
  get active(){return this.#active;}
  reserve(workers){
    if(!Number.isSafeInteger(workers)||workers<1||this.#active+workers>this.configuration.workers)throw RangeError('Compute-worker budget exhausted');
    this.#active+=workers;let released=false;
    return ()=>{if(!released){released=true;this.#active-=workers;}};
  }
}
