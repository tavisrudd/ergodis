import { appendFileSync } from 'node:fs';

// Optional test diagnostics; no production fetch policy or retry is changed.
export async function observeBrowserNetwork(port, destination) {
  if (!destination) return { close() {} };
  const version = await (await fetch(`http://127.0.0.1:${port}/json/version`)).json();
  const socket = new WebSocket(version.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => { socket.addEventListener('open', resolve, { once: true }); socket.addEventListener('error', reject, { once: true }); });
  let next = 0, closed = false;
  const pending = new Map(), urls = new Map(), targets = new Map();
  const log = value => appendFileSync(destination, JSON.stringify({ at: Date.now(), ...value }) + '\n');
  function send(method, params = {}, sessionId) {
    if (closed) return Promise.reject(Error('diagnostics closed'));
    const id = ++next;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => { pending.delete(id); reject(Error('diagnostic command timed out')); }, 5000);
      pending.set(id, { resolve, reject, timer });
      socket.send(JSON.stringify({ id, method, params, sessionId }));
    });
  }
  socket.addEventListener('message', async ({ data }) => {
    if (closed) return;
    const message = JSON.parse(data), { method, params, sessionId } = message;
    const entry = pending.get(message.id);
    if (entry) { clearTimeout(entry.timer); pending.delete(message.id); message.error ? entry.reject(Error(message.error.message)) : entry.resolve(message.result); return; }
    if (method === 'Target.attachedToTarget') {
      const child = params.sessionId;
      targets.set(child, params.targetInfo);
      log({ event: 'target-attached', session: child, type: params.targetInfo.type, url: params.targetInfo.url });
      try {
        await send('Network.enable', {}, child);
        await send('Runtime.enable', {}, child);
        await send('Target.setAutoAttach', { autoAttach: true, waitForDebuggerOnStart: false, flatten: true }, child);
      } catch (error) { if (!closed) log({ event: 'attach-error', type: params.targetInfo.type, error: String(error) }); }
      finally { await send('Runtime.runIfWaitingForDebugger', {}, child).catch(() => {}); }
    } else if (method === 'Network.requestWillBeSent') {
      urls.set(sessionId + ':' + params.requestId, params.request.url);
    } else if (method === 'Network.loadingFailed') {
      log({ event: 'loading-failed', session: sessionId, target: targets.get(sessionId)?.url, url: urls.get(sessionId + ':' + params.requestId), error: params.errorText, canceled: params.canceled, blocked: params.blockedReason });
      urls.delete(sessionId + ':' + params.requestId);
    } else if (method === 'Network.loadingFinished') {
      urls.delete(sessionId + ':' + params.requestId);
    } else if (method === 'Runtime.exceptionThrown') {
      log({ event: 'runtime-exception', session: sessionId, target: targets.get(sessionId)?.url,
        description: params.exceptionDetails.exception?.description ?? params.exceptionDetails.text });
    } else if (method === 'Target.detachedFromTarget') {
      log({ event: 'target-detached', session: params.sessionId, target: targets.get(params.sessionId)?.url });
      targets.delete(params.sessionId);
      for (const key of urls.keys()) if (key.startsWith(params.sessionId + ':')) urls.delete(key);
    } else if (method === 'Inspector.detached' || method === 'Inspector.targetCrashed') {
      log({ event: method, session: sessionId, reason: params?.reason });
    }
  });
  await send('Target.setAutoAttach', { autoAttach: true, waitForDebuggerOnStart: false, flatten: true });
  return { close() { closed = true; for (const entry of pending.values()) { clearTimeout(entry.timer); entry.reject(Error('diagnostics closed')); } pending.clear(); urls.clear(); targets.clear(); socket.close(); } };
}
