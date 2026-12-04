// Control checkpoints are telemetry; only the common writer emits a certificate.
export const FIT_RUN_FORMAT='scheduling-fit-run.le.v1';
export function fitRunCapacity(families,dimensions,records=256){
 if(!Number.isInteger(families)||families<0||families>4096||!Number.isInteger(dimensions)||dimensions<1||dimensions>64||!Number.isInteger(records)||records<0)throw Error('Fit dense capacity shape');
 const bytes=96+104+16*dimensions+families*(4+4*dimensions)+32+records*(8+8*families)+16+8*dimensions+8*families;
 if(!Number.isSafeInteger(bytes)||bytes>32*1024*1024)throw Error('Fit dense output exceeds the provider limit');
 return bytes;
}
export function fitCheckpoint(bytes,run){
 if(!(bytes instanceof Uint8Array)||bytes.length!==64)throw Error('Fit checkpoint size');
 const v=new DataView(bytes.buffer,bytes.byteOffset,bytes.byteLength),state=['yielded','complete','budget-exhausted','cancelled'][v.getUint32(4,true)];
 if(v.getUint32(0,true)!==1||!state||v.getUint32(8,true)!==run||v.getUint32(12,true)>1||v.getBigUint64(56,true)!==0n)throw Error('Fit checkpoint shape');
 const u64=offset=>v.getBigUint64(offset,true).toString();
 return {run,state,applied_epoch:u64(32),bound_prunes:u64(40),cost:u64(24),changed:u64(48),result:{nodes:u64(16),feasible:!!v.getUint32(12,true),total_capacity:u64(24)}};
}
