// Geometry checks for artifacts admitted and compiled by the trusted Rust path.
// This wrapper validates memory access; a JSON claim is not arithmetic proof.
export function validateRepairLayout(width,input,inputLength,output,outputLength,memoryBytes,heapBase=0){
  if(!Number.isInteger(width)||width<2||width>256||(width&(width-1)))throw Error('Unsupported batch width');
  if(![input,inputLength,output,outputLength,memoryBytes,heapBase].every(x=>Number.isSafeInteger(x)&&x>=0&&x<=0x100000000))throw Error('Invalid memory range');
  if(inputLength!==width||outputLength!==width||input%4||output%8)throw Error('Invalid batch shape or alignment');
  const inputEnd=input+4*width,outputEnd=output+8*width;
  if(input<heapBase||output<heapBase||inputEnd>memoryBytes||outputEnd>memoryBytes||(input<outputEnd&&output<inputEnd))throw Error('Out of range or overlapping buffers');
}
export function bindRepairBatch(api,admitted,expectedSource,width,inputs,outputs){
  if((admitted.candidate.source_sha256.length!==32||expectedSource.length!==32||!admitted.candidate.source_sha256.every((v,i)=>v===expectedSource[i]))||!admitted.batch_widths.includes(width))throw Error('Wrong source or batch contract');
  if(!(inputs instanceof Uint32Array)||!(outputs instanceof BigInt64Array)||inputs.buffer!==api.memory.buffer||outputs.buffer!==api.memory.buffer)throw Error('Buffers must belong to this WASM memory');
  const buffer=api.memory.buffer,heapBase=Number(api.__heap_base.value);
  validateRepairLayout(width,inputs.byteOffset,inputs.length,outputs.byteOffset,outputs.length,buffer.byteLength,heapBase);
  const kernel=api['repair_batch'+width];
  if(typeof kernel!=='function')throw Error('Missing admitted export');
  const input=inputs.byteOffset,output=outputs.byteOffset;
  return Object.freeze({run(){
    if(api.memory.buffer!==buffer)throw Error('Memory grew; bind fresh views before execution');
    kernel(input,output);
  }});
}
