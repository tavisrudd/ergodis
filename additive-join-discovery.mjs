// Generic recognition: four interchangeable finite choices with exact additive
// equality semantics. Values and targets come from the source, never a witness.
export function proposeAdditiveJoin(source,{maxBytes=1280*1024*1024}={}){
 if(source?.kind!=='interchangeable-additive-equalities.v1'||source.choices!==4)return null;
 const {rows,targets}=source,width=targets?.length,n=rows?.length;
 if(!Array.isArray(rows)||!n||n>262144||!Array.isArray(targets)||!width||width>32||targets.some(x=>!Number.isInteger(x)||x< -2147483648||x>2147483647)||rows.some(r=>!Array.isArray(r)||r.length!==width||r.some(x=>!Number.isInteger(x)||x< -2147483648||x>2147483647)))return null;
 const pairs=n*(n+1)/2,bytes=pairs*8+n*(width*4+4)+width*4;
 // Structural complexity estimates, not fixture timings or known solutions.
 const tuples=n*(n+1)*(n+2)*(n+3)/24,buildWork=pairs*Math.max(1,Math.log2(pairs));
 if(buildWork>=tuples)return null;
 if(bytes>maxBytes&&maxBytes<128*1024*1024)return null;
 if(bytes>maxBytes)return {kind:"partitioned-additive-pair-join.v1",sourceRows:n,width,pairs,workspace_bytes:128*1024*1024,estimated_unreduced_tuples:tuples};
 return {kind:'additive-pair-join.v1',sourceRows:n,width,pairs,workspace_bytes:bytes,estimated_build_work:buildWork,estimated_unreduced_tuples:tuples};
}
export function admitAdditiveJoin(source,proposal){
 const expected=proposeAdditiveJoin(source);
 if(!expected||JSON.stringify(expected)!==JSON.stringify(proposal))throw Error('Source does not admit proposed equality join');
 return expected;
}

// Compare the flat proposal fields without building text in a paid window.
// Field order and exact scalar values match the legacy JSON comparison.
export function admitAdditiveJoinFields(source,proposal){
 const expected=proposeAdditiveJoin(source),keys=expected&&Object.keys(expected),supplied=proposal&&Object.keys(proposal);
 if(!keys||!supplied||keys.length!==supplied.length||keys.some((key,i)=>supplied[i]!==key||expected[key]!==proposal[key]))throw Error('Source does not admit proposed equality join');
 return expected;
}

export function distinctChoices(rows){
 const seen=new Set();return rows.filter(row=>{const key=JSON.stringify(row);if(seen.has(key))return false;seen.add(key);return true;});
}
