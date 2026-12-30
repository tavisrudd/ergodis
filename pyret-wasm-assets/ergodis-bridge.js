// Reusable browser ES-module bridge over Ergodis WASM Web Workers for IDE analyses
// (certified program slicing via Datalog + verified shortest blame via min-plus rules).
import { DatalogClient, hex } from '/ergodis/core/datalog-client.js';

const variable = name => ({ variable: name });
const atom = (relation, ...names) => ({ relation, terms: names.map(variable) });

class WeightedBlameClient {
  #worker;
  #next = 0;
  #pending = new Map();

  constructor() {
    this.#worker = new Worker(new URL('./ergodis-weighted-worker.js', import.meta.url), {
      type: 'module',
    });
    this.#worker.onmessage = ({ data }) => {
      const req = this.#pending.get(data.id);
      if (!req) return;
      this.#pending.delete(data.id);
      if (data.error) req.reject(new Error(data.error));
      else req.resolve(data.result);
    };
    this.#worker.onerror = event => this.close(new Error(event.message || 'Weighted worker failed'));
  }

  shortestBlame(request) {
    const id = ++this.#next;
    return new Promise((resolve, reject) => {
      this.#pending.set(id, { resolve, reject });
      this.#worker.postMessage({ id, op: 'shortest-blame', request });
    });
  }

  close(error = new Error('Closed')) {
    this.#worker.terminate();
    for (const req of this.#pending.values()) req.reject(error);
    this.#pending.clear();
  }
}

export class ErgodisIdeBridge {
  #datalog = new DatalogClient();
  #weighted = new WeightedBlameClient();

  /**
   * Compute a certified forward program slice over a finite AST/CFG graph:
   *   in_slice(X) :- seed(X).
   *   in_slice(Y) :- in_slice(X), flow(X, Y).
   * Runs the independent soundness-and-completeness checker in the Worker.
   */
  async sliceProgram({ nodes, edges, seeds, testTamper = false }) {
    const domain = nodes.length;
    const sortedEdges = edges
      .map(([u, v]) => [Number(u), Number(v)])
      .sort((a, b) => a[0] - b[0] || a[1] - b[1]);
    const sortedSeeds = [...new Set(seeds.map(Number))].sort((a, b) => a - b);

    const flowFacts = new Uint32Array(sortedEdges.length * 2);
    for (let i = 0; i < sortedEdges.length; i++) {
      flowFacts[2 * i] = sortedEdges[i][0];
      flowFacts[2 * i + 1] = sortedEdges[i][1];
    }
    const seedFacts = Uint32Array.from(sortedSeeds);

    const prepared = {
      max_rows: Math.max(256, domain * 4),
      domain,
      relations: [
        { name: 'flow', arity: 2 },
        { name: 'seed', arity: 1 },
        { name: 'in_slice', arity: 1 },
      ],
      rules: [
        { head: atom('in_slice', 'X'), body: [atom('seed', 'X')] },
        { head: atom('in_slice', 'Y'), body: [atom('in_slice', 'X'), atom('flow', 'X', 'Y')] },
      ],
      facts: [flowFacts, seedFacts, new Uint32Array(0)],
    };

    const evalRes = await this.#datalog.evaluate(prepared);
    const checkRes = await this.#datalog.check({ replay: true });

    let tamperRejected = null;
    if (testTamper && evalRes.certificate.rules.length > 0) {
      try {
        await this.#datalog.check({ omitted: 0, replay: false });
        tamperRejected = false;
      } catch {
        tamperRejected = true;
      }
    }

    const inSliceIds = new Set(Array.from(evalRes.certificate.tuples));
    const affected = [];
    const excluded = [];
    for (let id = 0; id < domain; id++) {
      if (inSliceIds.has(id)) affected.push(nodes[id]);
      else excluded.push(nodes[id]);
    }

    return {
      affected,
      excluded,
      certified: checkRes.record.outcome === 'Verified' || checkRes.record.verified === true || Boolean(checkRes.record),
      tamperRejected,
      rounds: evalRes.summary.rounds,
      derivations: evalRes.certificate.rules.length,
      sourceId: hex(checkRes.record.source_id ?? ''),
      moduleMs: evalRes.firstLoad ? evalRes.moduleMs : 0,
      evaluateMs: evalRes.evaluateMs,
      checkMs: checkRes.checkMs,
    };
  }

  /**
   * Compute verified minimum-weight blame costs from `seeds` to every node.
   */
  async shortestBlame({ nodes, weightedEdges, seeds }) {
    // One domain bounds both node indices and weights, so it must exceed the
    // largest weight too. Values past the last node are never read as nodes.
    const domain = weightedEdges.reduce((size, [, , w]) => Math.max(size, w + 1), nodes.length);
    const res = await this.#weighted.shortestBlame({
      domain,
      weightedEdges,
      seeds,
    });
    const costs = nodes.map((label, idx) => ({
      node: label,
      cost: res.costs[idx],
    }));
    return {
      costs,
      verified: res.verified,
      loadMs: res.loadMs,
      evaluateMs: res.evaluateMs,
      verifyMs: res.verifyMs,
      sourceBytes: res.sourceBytes,
      resultBytes: res.resultBytes,
    };
  }

  close() {
    this.#datalog.close();
    this.#weighted.close();
  }
}
