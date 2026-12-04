const example = {
  field_order: 2,
  rows: 1,
  cols: 1,
  inner: [
    { label: [0], cost: 0 },
    { label: [1], cost: 1 },
  ],
  outer_blocks: [[1], [1]],
  query: [1],
};

const input = document.querySelector("#input");
const result = document.querySelector("#result");
const status = document.querySelector("#status");
const solve = document.querySelector("#solve");
input.value = JSON.stringify(example, null, 2);
solve.disabled = true;

const worker = new Worker("worker.js", { type: "module" });
let nextId = 1;
const pending = new Map();

function runReduction(document, timeoutMs) {
  return new Promise((resolve, reject) => {
    const id = nextId++;
    const timeout = timeoutMs === undefined ? undefined : setTimeout(() => {
      pending.delete(id);
      reject(new Error("reduction Worker request timed out"));
    }, timeoutMs);
    pending.set(id, {
      resolve: (result) => {
        if (timeout !== undefined) clearTimeout(timeout);
        resolve(result);
      },
      reject: (error) => {
        if (timeout !== undefined) clearTimeout(timeout);
        reject(error);
      },
    });
    worker.postMessage({ id, operation: "reduction", input: JSON.stringify(document) });
  });
}

if (new URLSearchParams(location.search).has("smoke")) {
  window.ergodisRunReduction = (document) => runReduction(document, 2000);
}

worker.addEventListener("message", ({ data }) => {
  if (data.type === "ready") {
    solve.disabled = false;
    status.textContent = "Ready";
    document.documentElement.dataset.worker = "ready";
    return;
  }
  const request = pending.get(data.id);
  if (request) {
    pending.delete(data.id);
    if (data.type === "result") request.resolve(JSON.parse(data.result));
    else request.reject(new Error(data.error));
    return;
  }
  solve.disabled = false;
  if (data.type === "result") {
    const parsed = JSON.parse(data.result);
    result.textContent = JSON.stringify(parsed, null, 2);
    status.textContent = `Solved request ${data.id}`;
    document.documentElement.dataset.smoke = parsed.cost === 1 ? "passed" : "failed";
  } else {
    result.textContent = data.error;
    status.textContent = `Request ${data.id} failed`;
    document.documentElement.dataset.smoke = "failed";
  }
});

worker.addEventListener("error", ({ message }) => {
  solve.disabled = false;
  status.textContent = "Worker failed";
  result.textContent = message;
  document.documentElement.dataset.smoke = "failed";
});

solve.addEventListener("click", () => {
  solve.disabled = true;
  status.textContent = "Solving in WebAssembly…";
  result.textContent = "Working…";
  worker.postMessage({ id: nextId++, input: input.value });
});

if (new URLSearchParams(location.search).has("smoke")) {
  const runWhenReady = new MutationObserver(() => {
    if (!solve.disabled) {
      runWhenReady.disconnect();
      solve.click();
    }
  });
  runWhenReady.observe(solve, { attributes: true, attributeFilter: ["disabled"] });
}
