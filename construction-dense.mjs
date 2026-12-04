export const HADAMARD_FORMAT='hadamard-construction.le.v1';
// Fixed progress telemetry is separate from the complete construction artifact.
export function hadamardCheckpoint(bytes){
 if(!(bytes instanceof Uint8Array)||bytes.length!==128)throw Error('Invalid construction checkpoint extent');
 const v=new DataView(bytes.buffer,bytes.byteOffset,bytes.byteLength),u=at=>v.getUint32(at,true),wide=at=>v.getBigUint64(at,true),state=u(4),m=u(12),tested=wide(16),rejected=wide(76);
 if(u(0)!==1||state>3||u(8)<1||u(8)>256||m<3||m>35||u(84)>1||u(88)>1||rejected>tested||bytes.subarray(108).some(x=>x!==0))throw Error('Invalid construction checkpoint');
 const partition=u(88)?[u(92),u(96),wide(100).toString()]:null;
 if(partition&&(partition[1]===0||partition[0]>=partition[1]))throw Error('Invalid construction partition');
 if(!partition&&bytes.subarray(92,108).some(x=>x!==0))throw Error('Unexpected construction partition');
 return {state:['running','found','exhausted','cancelled'][state],parallel_partitions:u(8),order:4*m,block_order:m,tested:tested.toString(),pruned:wide(24).toString(),total:(wide(32)+(wide(40)<<64n)).toString(),epoch:wide(48).toString(),level:u(56),tuple:[u(60),u(64),u(68),u(72)],matrix:null,hash_rejected:rejected.toString(),full_equality_checks:(tested-rejected).toString(),needs_compile:!!u(84),partition};
}
export function hadamardControl(name,values=[]){
 const selectors={prepare:8,advance:0,status:2,cancel:3,'configure-parallel':4,'install-equality-join':6,'compile-next-partition':7};
 if(!Object.hasOwn(selectors,name))throw Error('Unknown construction control');
 const bytes=new Uint8Array(4*(values.length+1)),v=new DataView(bytes.buffer);
 [selectors[name],...values].forEach((value,i)=>{if(!Number.isSafeInteger(value)||value<0||value>0xffffffff)throw Error('Invalid construction control word');v.setUint32(4*i,value,true);});
 return bytes;
}
