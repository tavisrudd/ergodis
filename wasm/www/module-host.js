// Coarse, experimental provider host. Domain payloads remain opaque bytes.
let nextNonce = 1;
export const MAX_IO_CAPACITY = 32 << 20;
export const DESCRIPTOR_CAPACITY = 16 * 1024;
export const DIAGNOSTIC_CAPACITY = 4096;
export const DIAGNOSTIC_SCHEMA = 'ergodis-diagnostic.v1';

function diagnosticReadout(descriptor) {
  return descriptor?.execution_contract?.readouts?.find(r => r.name === 'last-diagnostic');
}

function diagnosticUnavailable(status, operation, reason) {
  return {kind: 'diagnostic_unavailable', status, operation, reason};
}

function decodeDiagnostic(bytes) {
  if (!bytes.length || bytes.length > DIAGNOSTIC_CAPACITY) throw Error('diagnostic capacity');
  const value=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(bytes));
  if (!value || typeof value !== 'object' || Array.isArray(value) || value.schema !== DIAGNOSTIC_SCHEMA ||
      typeof value.code !== 'string' || !value.code || typeof value.operation !== 'string' ||
      value.severity !== 'error' || !value.subject || typeof value.subject.kind !== 'string' ||
      !Array.isArray(value.context) || !/^[0-9a-f]{64}$/.test(value.diagnostic_id)) throw Error('invalid diagnostic payload');
  return value;
}
export function inspectManifest(value) {
  if (new TextEncoder().encode(JSON.stringify(value)).length > 65536) throw Error("manifest capacity");
  const keys = ["abi", "capability", "schema", "target", "artifact", "sha256", "imports"];
  if (!value || Object.keys(value).sort().join() !== keys.sort().join() || value.abi !== 1 ||
      typeof value.capability !== "string" || !value.capability || typeof value.schema !== "string" || !value.schema ||
      typeof value.target !== "string" || typeof value.artifact !== "string" || !value.artifact ||
      /[/\\]/.test(value.artifact) || [".", ".."].includes(value.artifact) || !/^[0-9a-f]{64}$/.test(value.sha256) ||
      !Array.isArray(value.imports) || value.imports.some(x => typeof x !== "string")) throw Error("incompatible manifest");
  return structuredClone(value); // No compilation, instantiation, or fetch.
}

export function inspectDescriptor(value, manifest) {
  if (new TextEncoder().encode(JSON.stringify(value)).length > DESCRIPTOR_CAPACITY) throw Error("descriptor capacity");
  if (!value || value.capability !== manifest.capability || value.schema !== manifest.schema) throw Error("descriptor mismatch");
  if (Object.hasOwn(value,"execution_contract")) {
    const c=value.execution_contract;
    const keys=(v,expected)=>v && typeof v==='object' && !Array.isArray(v) && Object.keys(v).sort().join()===expected.sort().join();
    const identifier=v=>typeof v==='string' && /^[A-Za-z0-9._-]{1,96}$/.test(v);
    if (!keys(c,['version','selector','readouts']) || c.version!==1 || c.selector!=='u32-le-prefix' || !Array.isArray(c.readouts) || !c.readouts.length || c.readouts.length>64) throw Error("unsupported execution contract");
    const ids=new Set(), names=new Set();
    for (const r of c.readouts) {
      const fields=['id','name','input_format','output_format'];
      const shape=r && typeof r==='object' && !Array.isArray(r) && fields.every(k=>Object.hasOwn(r,k)) && Object.keys(r).every(k=>[...fields,'output_stride','output_max_bytes','effect'].includes(k));
      const fixed=r?.output_stride!=null, bounded=r?.output_max_bytes!=null, width=fixed?r.output_stride:r?.output_max_bytes;
      if (!shape || (r.effect!=null&&!['readout','solve','start','advance','admit','cancel','discover'].includes(r.effect)) || fixed===bounded || !Number.isInteger(r.id) || r.id<0 || r.id>0xffffffff || !identifier(r.name) || !identifier(r.input_format) || !identifier(r.output_format) || !Number.isInteger(width) || width<1 || width>(32<<20) || ids.has(r.id) || names.has(r.name)) throw Error("invalid readout contract");
      if ((r.name === 'last-diagnostic' || r.output_format === DIAGNOSTIC_SCHEMA) &&
          !(r.name === 'last-diagnostic' && r.input_format === 'empty.v1' && r.output_format === DIAGNOSTIC_SCHEMA &&
            r.effect === 'readout' && !fixed && r.output_max_bytes === DIAGNOSTIC_CAPACITY)) throw Error('invalid diagnostic readout contract');
      ids.add(r.id);names.add(r.name);
    }
  }
  return structuredClone(value);
}

export class ModuleProvider {
  static async load(manifest, bytes, capacity = 1 << 20, ioLimit = MAX_IO_CAPACITY) {
    manifest = inspectManifest(manifest);
    if (manifest.target !== "wasm32-unknown-unknown" || manifest.imports.length) throw Error("target or imports unavailable");
    if (!Number.isInteger(capacity) || capacity < 4096 || capacity > MAX_IO_CAPACITY || !Number.isInteger(ioLimit) || ioLimit < capacity || ioLimit > MAX_IO_CAPACITY) throw Error("I/O capacity");
    if (nextNonce > 0xffffffff) throw Error("instance identities exhausted");
    const digest = Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)), b => b.toString(16).padStart(2, "0")).join("");
    if (digest !== manifest.sha256) throw Error("payload digest mismatch");
    const module = await WebAssembly.compile(bytes);
    if (WebAssembly.Module.imports(module).length) throw Error("unavailable imports");
    const instance = await WebAssembly.instantiate(module, {});
    const e = instance.exports;
    const required = ["ergodis_abi", "ergodis_create", "ergodis_invoke", "ergodis_destroy", "ergodis_alloc", "ergodis_free"];
    if (required.some(name => typeof e[name] !== "function") || !(e.memory instanceof WebAssembly.Memory) || e.ergodis_abi() !== 1) throw Error("provider ABI mismatch");
    const provider = new ModuleProvider();
    provider.e = e; provider.context = e.ergodis_create(nextNonce++);
    if (!provider.context) throw Error("provider creation failed");
    provider.buffers = []; provider.ioLimit = ioLimit;
    try {
      // Descriptor discovery has its own bounded envelope even when this
      // application's requested execution I/O is smaller. Restore that limit
      // before publishing the provider to callers.
      const bufferCapacity=Math.max(capacity,DESCRIPTOR_CAPACITY);
      provider.capacity = bufferCapacity;
      provider.input = e.ergodis_alloc(capacity); provider.buffers.push([provider.input, capacity]);
      provider.output = e.ergodis_alloc(bufferCapacity); provider.buffers.push([provider.output, bufferCapacity]);
      provider.written = e.ergodis_alloc(4); provider.buffers.push([provider.written, 4]);
      const result = provider.call(0, 0n, new Uint8Array(), DESCRIPTOR_CAPACITY);
      if (result.status) throw Error("descriptor rejected");
      provider.descriptor = inspectDescriptor(JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(result.output)),manifest);
      provider.capacity = capacity;
      return provider;
    } catch (error) { provider.close(); throw error; }
  }

  // Explicit cold reservation; calls keep enforcing the currently owned extent.
  reserveIo(capacity) {
    if (!this.context) throw Error("provider instance closed");
    if (!Number.isInteger(capacity) || capacity < 0 || capacity > this.ioLimit) throw Error("I/O capacity");
    if (capacity <= this.capacity) return this.capacity;
    let input = 0, output = 0;
    try {
      input = this.e.ergodis_alloc(capacity);
      if (!input) throw Error("I/O allocation");
      output = this.e.ergodis_alloc(capacity);
      if (!output) throw Error("I/O allocation");
    } catch (error) {
      if (input) this.e.ergodis_free(input, capacity);
      if (output) this.e.ergodis_free(output, capacity);
      throw error;
    }
    const previous = this.buffers.slice(0, 2);
    this.input = input; this.output = output; this.capacity = capacity;
    this.buffers.splice(0, 2, [input, capacity], [output, capacity]);
    for (const [pointer, size] of previous) this.e.ergodis_free(pointer, size);
    return this.capacity;
  }

  call(op, handle, input, capacity) {
    if (!this.context) throw Error("provider instance closed");
    if (!(input instanceof Uint8Array) || input.length > this.capacity || !Number.isInteger(capacity) || capacity < 0 || capacity > this.capacity) throw Error("I/O capacity");
    // Refresh after any previous prepare/allocation that could grow memory.
    new Uint8Array(this.e.memory.buffer, this.input, input.length).set(input);
    let status;
    try {
      status = this.e.ergodis_invoke(this.context, op, BigInt(handle), this.input, input.length, this.output, capacity, this.written);
    } catch (error) {
      // A trap invalidates the whole instance; do not call its destructors.
      this.context = 0; this.buffers = []; this.e = null; throw error;
    }
    const written = new DataView(this.e.memory.buffer).getUint32(this.written, true);
    if (!validReadout(status, written, capacity)) { this.context = 0; this.e = null; throw Error("provider output contract"); }
    return {status, output: new Uint8Array(this.e.memory.buffer, this.output, written).slice()};
  }

  // Synchronous same-instance retrieval completes before the Worker can run
  // another queued message or checkpoint step.
  callWithDiagnostic(op, handle, input, capacity) {
    const result=this.call(op, handle, input, capacity);
    if (result.status === 0) return result;
    const readout=diagnosticReadout(this.descriptor);
    if (!readout) return {...result,diagnostic:diagnosticUnavailable(result.status,op,'missing_readout')};
    try {
      const selector=new Uint8Array(4);
      new DataView(selector.buffer).setUint32(0,readout.id,true);
      const detail=this.call(3,0n,selector,DIAGNOSTIC_CAPACITY);
      if (detail.status !== 0) return {...result,diagnostic:diagnosticUnavailable(result.status,op,'readout_rejected')};
      return {...result,diagnostic:decodeDiagnostic(detail.output)};
    } catch (_) {
      return {...result,diagnostic:diagnosticUnavailable(result.status,op,this.context?'invalid_payload':'instance_failed')};
    }
  }

  close() {
    if (!this.context) return;
    this.e.ergodis_destroy(this.context);
    for (const [pointer, length] of this.buffers) this.e.ergodis_free(pointer, length);
    this.context = 0; this.buffers = []; this.e = null;
  }
}

export function validReadout(status, written, capacity) {
  return Number.isInteger(status) && status >= 0 && status <= 5 &&
    Number.isInteger(written) && written >= 0 && written <= capacity &&
    (status === 0 || written === 0);
}
