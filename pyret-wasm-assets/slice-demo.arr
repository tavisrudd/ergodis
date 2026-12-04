# Example Pyret program calling Ergodis WASM via the browser JS FFI bridge.
# Demonstrates certified forward program slicing (Datalog completeness) and
# verified shortest weighted blame paths (min-plus rules) over a toy AST graph.

import js-file("ergodis-pyret-ffi.arr.js") as E

# Toy AST nodes for a student function with a soft-typing error at node 4:
#   0: input-x (unannotated parameter)
#   1: helper-f (coerces or passes x)
#   2: branch-a (direct use, weight 1)
#   3: branch-b (indirect wrapper chain, weight 5)
#   4: type-sink (expects Number, receives String)
#   5: dead-helper (unreachable from input-x; provably excluded from slice)
nodes = [list:
  "input-x",
  "helper-f",
  "branch-a",
  "branch-b",
  "type-sink",
  "dead-helper"
]

edges = [list:
  [list: 0, 1],
  [list: 1, 2],
  [list: 1, 3],
  [list: 2, 4],
  [list: 3, 4]
]

# Weighted blame edges (smaller weight = shorter / more direct blame explanation)
weighted-edges = [list:
  [list: 0, 1, 1],
  [list: 1, 2, 1],
  [list: 1, 3, 5],
  [list: 2, 4, 1],
  [list: 3, 4, 2]
]

seeds = [list: 0]

slice = E.slice-program(nodes, edges, seeds)
blame = E.shortest-blame(nodes, weighted-edges, seeds)

check:
  slice.certified is true
  slice.tamper-rejected is true
  slice.excluded is [list: "dead-helper"]
  blame.verified is true
end
