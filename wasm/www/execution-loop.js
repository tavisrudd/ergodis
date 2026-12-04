// Worker-owned execution controller. A task boundary between advances admits
// queued control messages; presentation throttling never delays terminal status.
export function executionLoop({step, schedule, publish, now = () => performance.now(), hz = 12, adapt = () => {}, startImmediately = false, checkpointVersion = 1}) {
  if (![1, 2].includes(checkpointVersion)) throw Error('Invalid checkpoint version');
  if (!Number.isFinite(hz) || hz <= 0 || hz > 12) throw Error('Invalid checkpoint rate');
  let stopped = false, last = now();
  const started = last, earlyTimes = new Float64Array(512), earlyBytes = new Uint8Array(512 * 64);
  let earlyCount = 0, earlyDropped = 0, earlyWrite = 0;
  const takeHistory = () => {
    if (!earlyCount) return undefined;
    const history = {times: new Float64Array(earlyCount), bytes: new Uint8Array(earlyCount * 64), dropped: earlyDropped};
    for (let i = 0; i < earlyCount; i++) {
      const index = (earlyWrite - earlyCount + i + 512) % 512;
      history.times[i] = earlyTimes[index];
      history.bytes.set(earlyBytes.subarray(index * 64, index * 64 + 64), i * 64);
    }
    earlyCount = 0; earlyDropped = 0; return history;
  };
  const tick = () => {
    if (stopped) return;
    try {
      const start = now(), result = step();
      if (result.status !== 0) {
        const error=Error(`Checkpoint provider status ${result.status}`);
        error.failure=result;
        throw error;
      }
      const bytes = result.output;
      if (!(bytes instanceof Uint8Array) || bytes.byteLength !== 64) throw Error('Invalid checkpoint size');
      const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
      if (view.getUint32(0, true) !== checkpointVersion || view.getUint32(4, true) > 3) throw Error('Invalid checkpoint header');
      const terminal = view.getUint32(4, true) !== 0, end = now();
      if (end - started <= 20) {
        earlyTimes[earlyWrite] = end; earlyBytes.set(bytes, earlyWrite * 64);
        earlyWrite = (earlyWrite + 1) % 512;
        if (earlyCount < 512) earlyCount++; else earlyDropped++;
      }
      adapt(Math.max(0.1, end - start));
      if (terminal || end - last >= 1000 / hz) {
        last = end;
        if (terminal) stopped = true;
        publish({result, terminal, history: takeHistory()});
      }
      if (!stopped) schedule(tick);
    } catch (error) { stopped = true; publish({error, terminal: true}); }
  };
  if (startImmediately) tick(); else schedule(tick);
  return () => { stopped = true; };
}
