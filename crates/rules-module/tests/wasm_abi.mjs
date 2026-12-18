import assert from 'node:assert/strict';
import fs from 'node:fs';
import {createHash, webcrypto} from 'node:crypto';
import {ModuleProvider} from '../../../wasm/www/module-host.js';

globalThis.crypto ??= webcrypto;
const bytes = fs.readFileSync(process.argv[2]);
const native = JSON.parse(fs.readFileSync(process.argv[3], 'utf8'));
const program = JSON.parse(fs.readFileSync(new URL('../../rules/tests/distance.json', import.meta.url), 'utf8'));
const manifest = {abi:1, capability:'finite-rules', schema:program.schema,
  target:'wasm32-unknown-unknown', artifact:'ergodis_rules_module.wasm',
  sha256:createHash('sha256').update(bytes).digest('hex'), imports:[]};
const encode = value => new TextEncoder().encode(JSON.stringify(value));
const decode = bytes => JSON.parse(new TextDecoder().decode(bytes));
const selector = (n, payload=new Uint8Array()) => {
  const out = new Uint8Array(4+payload.length);
  new DataView(out.buffer).setUint32(0,n,true); out.set(payload,4); return out;
};
const LIMIT = 2**32-1;
let provider = await ModuleProvider.load(manifest, bytes);
const call = (op, handle=0n, input=new Uint8Array(), capacity=65536, status=0) => {
  const result=provider.call(op,handle,input,capacity);
  assert.equal(result.status,status); if(status) assert.equal(result.output.length,0);
  return result.output;
};
const handle = bytes => new DataView(bytes.buffer,bytes.byteOffset,8).getBigUint64(0,true);
try {
  for (const [index, test] of [null,...native.cases].entries()) {
    // Provider instances have a bounded lifetime allocation count; destruction
    // and fresh loading exercise source/nonce isolation without slot reuse.
    if (index) { provider.close(); provider = await ModuleProvider.load(manifest,bytes); }
    const source=structuredClone(program);
    if(test) {source.domain=test.n; source.facts=test.facts;}
    call(1,0n,encode(source),7,3);
    const plan=handle(call(1,0n,encode(source),8));
    const workspace=handle(call(2,plan,new Uint8Array(),8));
    const exact=test?.distances ?? [0,3,2,6];
    if(exact.some(d=>d!==null&&d>=LIMIT)) {
      // A path costs more than a certificate can say.
      call(3,workspace,selector(1),65536,1);
      continue;
    }
    call(3,workspace,selector(1),1,3);
    const encoded=call(3,workspace,selector(1));
    const cert=decode(encoded);
    assert.deepEqual(decode(call(3,workspace,selector(2,encoded))),{verified:true});
    const start=source.domain**2;
    assert.deepEqual(cert.values.slice(start,start+source.domain),exact.map(d=>d??LIMIT));
    if(!test) {
      assert.deepEqual(cert,native.certificate);
      assert.equal(new TextDecoder().decode(encoded),native.certificate_json);
    }
    const forged=structuredClone(cert);forged.values[start]^=1;
    call(3,workspace,selector(2,encode(forged)),65536,1);
    const wrongSource=structuredClone(cert);wrongSource.source_id[0]^=1;
    call(3,workspace,selector(2,encode(wrongSource)),65536,1);
    call(3,workspace^(1n<<32n),selector(1),65536,2);
    call(4,plan,new Uint8Array(),0,5);
    call(4,workspace,new Uint8Array(),0);
    call(3,workspace,selector(1),65536,2);
    call(4,plan,new Uint8Array(),0);
  }
} finally { provider.close(); }
console.log('WASM existing module host: 129 programs, native certificate and Python oracle parity, lifecycle gates passed');
