// Lost-block repair over GF(2): every surviving disk holds two fragments, each
// an 8-bit parity pattern. A plan reads some fragments; it repairs the block
// when the XOR of the read fragments equals the lost block. Reading costs one
// per fragment. The page shows the search space; WASM finds the optimum.
export const BITS = 8;
export const LOST_BLOCK = [1, 1, 1, 1, 1, 1, 1, 1];
export const DISK_COUNTS = [8, 16, 32, 64, 96, 128, 192, 256];

// Deterministic fragments, so a larger stripe extends a smaller one.
export function stripe(disks) {
  let seed = 0x2545f491;
  const next = () => { seed ^= seed << 13; seed ^= seed >>> 17; seed ^= seed << 5; return seed >>> 0; };
  const fragment = () => {
    const bits = Array(BITS).fill(0);
    const weight = 2 + (next() % 2);
    while (bits.reduce((a, b) => a + b, 0) < weight) bits[next() % BITS] = 1;
    return bits;
  };
  return Array.from({ length: disks }, () => [fragment(), fragment()]);
}

export function compositionRequest(fragments) {
  const inner = [[0, 0, 0], [1, 0, 1], [0, 1, 1], [1, 1, 2]].map(([a, b, cost]) => ({ label: { rows: 2, cols: 1, data: [a, b] }, cost }));
  return {
    prime: 2,
    inner: { rows: 2, cols: 1, entries: inner },
    // Column j of a disk's block is its fragment j; data is row-major.
    outer_blocks: fragments.map(([a, b]) => ({ rows: BITS, cols: 2, data: a.flatMap((bit, r) => [bit, b[r]]) })),
    target: { rows: BITS, cols: 1, data: LOST_BLOCK },
  };
}

// Independent replay of a returned plan: recompute its XOR and its cost.
export function replay(fragments, labels) {
  const xor = Array(BITS).fill(0);
  const reads = [];
  labels.forEach((label, disk) => label.data.forEach((read, j) => {
    if (!read) return;
    reads.push({ disk, fragment: j, bits: fragments[disk][j] });
    fragments[disk][j].forEach((bit, r) => { xor[r] ^= bit; });
  }));
  return { reads, xor, repairs: xor.every((bit, r) => bit === LOST_BLOCK[r]) };
}

// Plans are 4^disks; returned as a power of ten for display.
export const planExponent = disks => disks * Math.log10(4);

export function formatPower(exponent) {
  if (exponent < 9) return Math.round(10 ** exponent).toLocaleString('en-US');
  const whole = Math.floor(exponent);
  return `${(10 ** (exponent - whole)).toFixed(1)} × 10<sup>${whole}</sup>`;
}

/** Composition solves in a disposable module Worker, one per call. */
export class RepairClient {
  #worker; #next = 0; #pending = new Map();
  constructor() {
    this.#worker = new Worker(new URL('./repair-worker.js', import.meta.url), { type: 'module' });
    this.#worker.onmessage = ({ data }) => {
      const request = this.#pending.get(data.id);
      if (!request) return;
      this.#pending.delete(data.id);
      if (data.error) request.reject(Error(data.error)); else request.resolve(data);
    };
    this.#worker.onerror = event => this.close(Error(event.message || 'Repair worker failed'));
  }
  solve(fragments) { return this.compose(compositionRequest(fragments)); }
  compose(request) {
    const id = ++this.#next;
    return new Promise((resolve, reject) => {
      this.#pending.set(id, { resolve, reject });
      this.#worker.postMessage({ id, input: JSON.stringify(request) });
    });
  }
  close(error = Error('Closed')) {
    this.#worker.terminate();
    for (const request of this.#pending.values()) request.reject(error);
    this.#pending.clear();
  }
}
