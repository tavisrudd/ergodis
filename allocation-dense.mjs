// Same little-endian fields as execution checkpoints, extended with fixed
// batch slots containing original demand IDs, loads and exact totals.
export function decodeAllocationDomain(bytes,target=0){
 const v=new DataView(bytes.buffer,bytes.byteOffset,bytes.byteLength),u=at=>v.getUint32(at,true),n=at=>{const x=v.getBigUint64(at,true);if(x>BigInt(Number.MAX_SAFE_INTEGER))throw Error('Dense domain integer exceeds host range');return Number(x);};
 if(bytes.length<128||u(0)!==1||![0,1,3].includes(u(4))||u(12)>1)throw Error('Invalid dense domain header');
 const d=u(20),jobs=u(28),count=u(40),stride=u(44),base=128+4*d;
 if(d<1||d>16||jobs>4096||count>16||stride!==8+8*d+jobs*(4+4*d)||bytes.length!==base+count*stride)throw Error('Invalid dense domain extent');
 const results=[];
 for(let q=0;q<count;q++){
  const at=base+q*stride,scheduled=u(at),witnesses=u(at+4);
  if(scheduled!==witnesses||witnesses>jobs)throw Error('Invalid dense witness count');
  const assignment=[];
  for(let j=0;j<witnesses;j++){const a=at+8+8*d+j*(4+4*d);assignment.push({demand:u(a),loads:Array.from({length:d},(_,r)=>u(a+4+4*r))});}
  results.push({kind:'schedule',scheduled,complete:true,target_met:scheduled>=target,assignment,total_loads:Array.from({length:d},(_,r)=>String(n(at+8+8*r)))});
 }
 const upper=u(32);
 return {run:u(8),state:({0:'yielded',1:'complete',3:'cancelled'})[u(4)],representation:'capacity-domain',table_layout:u(12)?'count-resource':'resource-resource',parallel_workers:u(16),maxima:Array.from({length:d},(_,r)=>u(128+4*r)),representation_shape:{varying_dimensions:u(48),cells:n(80),estimated_surface_updates:n(88),estimated_general_scan:n(96),workspace_bytes:n(104)},family_substitution:upper===0xffffffff?null:{original_families:u(24),retained_families:jobs,cardinality_upper:upper,checked:true},surface_updates:String(n(64)),completed_layers:u(36),layers:jobs,queries:String(n(72)),result:count===1?results[0]:null,results:count?results:null};
}
