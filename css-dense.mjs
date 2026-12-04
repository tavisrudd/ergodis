export const CSS_FORMAT='css-distance-result.le.v1';
const kernels=['wide-320','extra-wide-384','large-832','huge-1536','colossal-1792'],reasons=['unit-distance lower bound met','anchor coverage complete','running'];
export function cssCheckpoint(bytes){
 if(!(bytes instanceof Uint8Array)||bytes.length!==128)throw Error('Invalid CSS checkpoint extent');
 const v=new DataView(bytes.buffer,bytes.byteOffset,bytes.byteLength),u=i=>v.getUint32(i,true),optional=i=>u(i)===0xffffffff?null:u(i),n=u(28),anchor=optional(16),done=optional(20),total=optional(24),distance=optional(56),radius=optional(60);
 if(u(0)!==1||u(4)>256||u(8)>1||u(12)>1||n<1||n>1792||u(32)>4||u(48)>2||u(36)>n||u(40)>n||u(44)>n||u(52)>n||u(68)>n||distance!==null&&(distance<1||distance>n)||u(68)!==(distance??0)||radius!==null&&(radius<1||radius>n)||anchor!==null&&anchor>=n||(anchor===null)!==(done===null)||(anchor===null)!==(total===null)||done!==null&&done>total||bytes.subarray(88).some(x=>x!==0))throw Error('Invalid CSS checkpoint');
 return {parallel_partitions:u(4),available_packing:!!u(8),complete:!!u(12),active_anchor:anchor,root_branches_done:done,root_branches_total:total,coordinates:n,kernel:kernels[u(32)],roots_solved:u(36),roots_pending:u(40),unevaluated_representatives:u(44),stop_reason:reasons[u(48)],representatives:u(52),distance,radius,epoch:u(64),candidates:v.getBigUint64(72,true).toString(),packing_bytes:v.getBigUint64(80,true).toString()};
}
export function cssDiscovery(bytes){
 if(!(bytes instanceof Uint8Array)||bytes.length<32)throw Error('Invalid CSS discovery extent');
 const v=new DataView(bytes.buffer,bytes.byteOffset,bytes.byteLength),u=i=>v.getUint32(i,true),n=u(12),nodes=v.getBigUint64(16,true);
 if(u(0)!==1||u(4)>1||u(8)>1||n>1792||bytes.length!==32+4*n||!!u(4)!==(n===0)||u(4)&&u(8)||nodes>BigInt(Number.MAX_SAFE_INTEGER)||bytes.subarray(24,32).some(x=>x!==0))throw Error('Invalid CSS discovery');
 const result={done:!!u(4),search_nodes:Number(nodes)};
 if(n){const images=Array.from({length:n},(_,i)=>u(32+4*i));if(images.some(x=>x>=n)||new Set(images).size!==n)throw Error('Invalid discovery permutation');result.source_preserved=!!u(8);result.proposal={kind:'coordinate-permutation.v1',images,search_nodes:Number(nodes)};}
 return result;
}
