// Explicit private runtimes; this does not relax the public provider import policy.
const runtimes = Object.freeze({
 scheduling:Object.freeze({schema:'scheduling.v1',runtime:'scheduling-rayon.v1',base:'/ergodis/scheduling-thread-runtime/',manifest:'/ergodis/scheduling-thread-runtime/manifest.json',wasm:'/ergodis/scheduling-thread-runtime/pkg/ergodis_scheduling_provider_bg.wasm',entry:'/ergodis/scheduling-thread-runtime/pkg/ergodis_scheduling_provider.js'}),
 css:Object.freeze({schema:'css-distance.v1',runtime:'css-rayon.v1',base:'/ergodis/css-thread-runtime/',manifest:'/ergodis/css-thread-runtime/manifest.json',wasm:'/ergodis/css-thread-runtime/pkg/ergodis_css_provider_bg.wasm',entry:'/ergodis/css-thread-runtime/pkg/ergodis_css_provider.js'}),
 hadamard:Object.freeze({schema:'hadamard-williamson.v1',runtime:'hadamard-rayon.v1',base:'/ergodis/hadamard-thread-runtime/',manifest:'/ergodis/hadamard-thread-runtime/manifest.json',wasm:'/ergodis/hadamard-thread-runtime/pkg/ergodis_hadamard_provider_bg.wasm',entry:'/ergodis/hadamard-thread-runtime/pkg/ergodis_hadamard_provider.js'}),
});
export function threadRuntime(family) {
 if(!Object.hasOwn(runtimes,family))throw Error('Unsupported threaded provider');
 return runtimes[family];
}
export function threadRuntimeForSchema(schema) {
 const config=Object.values(runtimes).find(r=>r.schema===schema);
 if(!config)throw Error('Unsupported threaded schema');
 return config;
}
export function inspectThreadManifest(m) {
 const config=Object.values(runtimes).find(r=>r.schema===m?.schema&&r.runtime===m?.runtime);
 if(!config||!Array.isArray(m.assets)||m.assets.length>16||!m.assets.length)throw Error('Thread runtime manifest rejected');
 const seen=new Set();
 for(const a of m.assets){
  if(!/^pkg\/[A-Za-z0-9_./-]+$/.test(a.path)||a.path.includes('..')||!/^[a-f0-9]{64}$/.test(a.sha256)||seen.has(a.path))throw Error('Runtime asset rejected');
  seen.add(a.path);
 }
 const entry=config.entry.slice(config.base.length),wasm=config.wasm.slice(config.base.length);
 if(!seen.has(entry)||!seen.has(wasm)||m.sha256!==m.assets.find(a=>a.path===wasm)?.sha256||m.artifact!==wasm.slice(4)||!m.assets.some(a=>/^pkg\/snippets\/wasm-bindgen-rayon-[a-f0-9]+\/src\/workerHelpers.no-bundler.js$/.test(a.path)))throw Error('Incomplete threaded runtime');
 return m;
}
