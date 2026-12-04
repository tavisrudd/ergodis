// Pyret browser JS FFI module (`import js-file("ergodis-pyret-ffi.arr.js") as E`).
// Bridges Pyret's synchronous stack-based evaluation to Ergodis WASM Web Workers
// using `runtime.pauseStack(restarter => ...)`.
({
  requires: [],
  nativeRequires: [],
  provides: {
    values: {
      'slice-program': 'tany',
      'shortest-blame': 'tany',
    },
    aliases: {},
    datatypes: {},
  },
  theModule: function (runtime, _namespace, _uri) {
    function getBridge() {
      const bridge = globalThis.__ergodisIdeBridge;
      if (!bridge) {
        throw new Error(
          'Ergodis IDE bridge not initialized. Mount ErgodisIdeBridge on globalThis.__ergodisIdeBridge before running Pyret.',
        );
      }
      return bridge;
    }

    function toJsStringArray(pyretList) {
      return runtime.ffi.toArray(pyretList).map(v => runtime.unwrap(v));
    }

    function toJsNumberArray(pyretList) {
      return runtime.ffi.toArray(pyretList).map(v => Number(runtime.unwrap(v)));
    }

    function toJsEdgeArray(pyretList) {
      return runtime.ffi.toArray(pyretList).map(edge =>
        runtime.ffi.toArray(edge).map(v => Number(runtime.unwrap(v))),
      );
    }

    // slice-program(nodes :: List<String>, edges :: List<List<Number>>, seeds :: List<Number>)
    function sliceProgram(nodesP, edgesP, seedsP) {
      runtime.checkArity(3, arguments, 'slice-program', false);
      const nodes = toJsStringArray(nodesP);
      const edges = toJsEdgeArray(edgesP);
      const seeds = toJsNumberArray(seedsP);

      return runtime.pauseStack(function (restarter) {
        getBridge()
          .sliceProgram({ nodes, edges, seeds, testTamper: true })
          .then(res => {
            const pyretObj = runtime.makeObject({
              affected: runtime.ffi.makeList(res.affected.map(s => runtime.makeString(s))),
              excluded: runtime.ffi.makeList(res.excluded.map(s => runtime.makeString(s))),
              certified: runtime.makeBoolean(res.certified),
              'tamper-rejected': runtime.makeBoolean(Boolean(res.tamperRejected)),
              rounds: runtime.makeNumber(res.rounds),
              derivations: runtime.makeNumber(res.derivations),
              'evaluate-ms': runtime.makeNumber(res.evaluateMs),
              'check-ms': runtime.makeNumber(res.checkMs),
            });
            restarter.resume(pyretObj);
          })
          .catch(err => {
            restarter.error(runtime.ffi.makeMessageException(String(err)));
          });
      });
    }

    // shortest-blame(nodes :: List<String>, weighted-edges :: List<List<Number>>, seeds :: List<Number>)
    function shortestBlame(nodesP, edgesP, seedsP) {
      runtime.checkArity(3, arguments, 'shortest-blame', false);
      const nodes = toJsStringArray(nodesP);
      const weightedEdges = toJsEdgeArray(edgesP);
      const seeds = toJsNumberArray(seedsP);

      return runtime.pauseStack(function (restarter) {
        getBridge()
          .shortestBlame({ nodes, weightedEdges, seeds })
          .then(res => {
            const entries = res.costs.map(({ node, cost }) =>
              runtime.makeObject({
                node: runtime.makeString(node),
                reachable: runtime.makeBoolean(cost !== null),
                cost: runtime.makeNumber(cost === null ? -1 : cost),
              }),
            );
            const pyretObj = runtime.makeObject({
              costs: runtime.ffi.makeList(entries),
              verified: runtime.makeBoolean(res.verified),
              'evaluate-ms': runtime.makeNumber(res.evaluateMs),
              'verify-ms': runtime.makeNumber(res.verifyMs),
            });
            restarter.resume(pyretObj);
          })
          .catch(err => {
            restarter.error(runtime.ffi.makeMessageException(String(err)));
          });
      });
    }

    return runtime.makeObject({
      'provide-plus-types': runtime.makeObject({
        values: runtime.makeObject({
          'slice-program': runtime.makeFunction(sliceProgram, 'slice-program'),
          'shortest-blame': runtime.makeFunction(shortestBlame, 'shortest-blame'),
        }),
      }),
    });
  },
})
