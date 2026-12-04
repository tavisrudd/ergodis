// Warm immutable HTTP cache only: no solver execution or WASM instantiation.
const configuration = document.getElementById('ergodis-preload-assets');
const assets = configuration ? JSON.parse(configuration.textContent) : [];
window.ergodisAssetWarmup = new Promise(resolve => {
  requestAnimationFrame(() => setTimeout(async () => {
    let next = 0;
    const results = [];
    async function warm() {
      while (next < assets.length) {
        const url = assets[next++];
        try {
          const response = await fetch(url, {priority: 'low'});
          if (!response.ok) throw Error(`HTTP ${response.status}`);
          // Drain without retaining a second copy of the complete WASM payload.
          const reader = response.body?.getReader();
          if (reader) while (!(await reader.read()).done) { /* cache fill */ }
          results.push({url, ok: true});
        } catch (error) {
          // A failed speculative request never prevents an explicit later load.
          results.push({url, ok: false, error: String(error)});
        }
      }
    }
    await Promise.all(Array.from({length: 3}, warm));
    resolve(results);
  }, 0));
});
