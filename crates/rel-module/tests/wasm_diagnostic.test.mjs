import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {webcrypto} from 'node:crypto';
import test from 'node:test';

globalThis.crypto ??= webcrypto;
const wasmPath=process.env.ERGODIS_REL_MODULE_WASM;
test('public WASM host retrieves the private Rel diagnostic on the same instance',async t=>{
  assert.ok(wasmPath,'set ERGODIS_REL_MODULE_WASM to the built provider wasm');
  const hostSource=await readFile(new URL('../../../wasm/www/module-host.js',import.meta.url),'utf8');
  const {ModuleProvider}=await import('data:text/javascript;base64,'+Buffer.from(hostSource).toString('base64'));
  const wasm=await readFile(wasmPath);
  const sha256=Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',wasm)),byte=>byte.toString(16).padStart(2,'0')).join('');
  const manifest={abi:1,capability:'private.rel-evaluation',schema:'rel-source.utf8.v1',target:'wasm32-unknown-unknown',artifact:'ergodis_rel_module.wasm',sha256,imports:[]};
  const provider=await ModuleProvider.load(manifest,wasm,1<<20);
  t.after(()=>provider.close());
  const source=new TextEncoder().encode('def words = {"é"}\ndef seed(x) = {1}\ndef output(x, y) = seed(x, y)\n');
  const refused=provider.callWithDiagnostic(1,0n,source,8);
  assert.equal(refused.status,1);
  assert.equal(refused.output.length,0);
  assert.equal(refused.diagnostic.schema,'ergodis-diagnostic.v1');
  assert.equal(refused.diagnostic.code,'REL0402');
  assert.ok(refused.diagnostic.subject.span);
  const selector=new Uint8Array(4);
  new DataView(selector.buffer).setUint32(0,6,true);
  assert.equal(provider.call(3,0n,selector,4096).status,2,'the host consumed the diagnostic');
});
