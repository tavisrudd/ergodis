/* Minimal COOP/COEP Service Worker for static hosts (GitHub Pages) that do not
 * allow custom HTTP response headers, enabling SharedArrayBuffer for
 * multi-threaded WebAssembly runtimes. */
if (typeof window === 'undefined') {
  self.addEventListener('install', () => self.skipWaiting());
  self.addEventListener('activate', event => event.waitUntil(self.clients.claim()));
  self.addEventListener('fetch', event => {
    const {request} = event;
    if (request.cache === 'only-if-cached' && request.mode !== 'same-origin') return;
    if (new URL(request.url).origin !== self.location.origin) return;
    event.respondWith(
      fetch(request).then(response => {
        if (response.status === 0 || response.type === 'opaque') return response;
        const headers = new Headers(response.headers);
        headers.set('Cross-Origin-Embedder-Policy', 'require-corp');
        headers.set('Cross-Origin-Opener-Policy', 'same-origin');
        headers.set('Cross-Origin-Resource-Policy', 'cross-origin');
        const body = (response.status === 204 || response.status === 205 || response.status === 304)
          ? null
          : response.body;
        return new Response(body, {
          status: response.status,
          statusText: response.statusText,
          headers,
        });
      })
    );
  });
} else if (!window.crossOriginIsolated && 'serviceWorker' in navigator) {
  const reloadedKey = 'ergodis.coi.reloaded';
  const scriptSrc = document.currentScript?.src;
  if (scriptSrc && !sessionStorage.getItem(reloadedKey)) {
    navigator.serviceWorker.register(scriptSrc).then(reg => {
      const reloadOnce = () => {
        if (!window.crossOriginIsolated && !sessionStorage.getItem(reloadedKey)) {
          sessionStorage.setItem(reloadedKey, '1');
          window.location.reload();
        }
      };
      if (reg.active && !navigator.serviceWorker.controller) {
        reloadOnce();
      } else if (reg.installing || reg.waiting) {
        const worker = reg.installing || reg.waiting;
        worker.addEventListener('statechange', () => {
          if (worker.state === 'activated') reloadOnce();
        });
      }
      navigator.serviceWorker.addEventListener('controllerchange', reloadOnce, {once: true});
    }).catch(err => {
      console.warn('COOP/COEP service worker registration failed; threaded WASM will use single-threaded fallback:', err);
    });
  }
}
