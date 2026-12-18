// Set ERGODIS_BROWSER_DRIVER to a module exporting `launchFirefox({ directory })`,
// which resolves to a browser with `navigate(url)`, `evaluate(expression)`,
// `close()` and `problems`, its console errors.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { fileURLToPath } from "node:url";
import test from "node:test";

const driver = process.env.ERGODIS_BROWSER_DRIVER;
const here = fileURLToPath(new URL(".", import.meta.url));
const skip = driver ? false : "ERGODIS_BROWSER_DRIVER is not set";
const esbuild = spawnSync("esbuild", ["--version"]).error ? "esbuild is not installed" : false;
const bundle = (args, input) =>
  execFileSync("esbuild", [...args, "--bundle", "--minify"], { cwd: here, input, maxBuffer: 1 << 26 });

/** Serve `script` in a page, under the policy the README asks for, and run `check`. */
async function inPage(script, check) {
  const server = createServer((request, response) => {
    const page = request.url === "/";
    response.writeHead(200, {
      "content-type": page ? "text/html" : "text/javascript",
      "content-security-policy": "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; " +
        "worker-src blob:; img-src data:",
    });
    response.end(page
      ? "<!doctype html><link rel=icon href=data:,><script type=module src=page.js></script>"
      : script);
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { launchFirefox } = await import(driver);
  const browser = await launchFirefox({ directory: here });
  try {
    await browser.navigate(`http://127.0.0.1:${server.address().port}/`);
    await check(browser);
    assert.deepEqual(browser.problems, []);
  } finally {
    await browser.close();
    server.close();
  }
}

test("a bundle for a browser imports nothing from Node", { skip: esbuild }, () => {
  for (const format of ["iife", "esm"]) {
    const text = bundle(["page.mjs", `--format=${format}`, "--platform=browser"]).toString();
    assert.doesNotMatch(text, /(?:from|import|require)\s*\(?\s*["']node:/);
    assert.match(text, /ErgodisWorker/);
  }
});

for (const format of ["iife", "esm"]) {
  test(`a page bundled as ${format} solves directly and in a Worker`, { skip }, () =>
    inPage(bundle(["page.mjs", `--format=${format}`]), async (browser) => {
      assert.deepEqual(await browser.evaluate("globalThis.results"), {
        direct: [],
        inWorker: [],
        together: [1, 2, 3],
        terminated: {
          solve: "terminated", after: "terminated", responsive: true,
        },
      });
    }));
}

test("the README's Worker example prints the result it shows", { skip }, async () => {
  const readme = readFileSync(new URL("../node_modules/ergodis/README.md", import.meta.url), "utf8");
  const [, example] = readme.match(/```js\n(import [^\n]*"ergodis\/worker";\n.*?)```/s);
  const [, shown] = example.match(/^console\.log\(.*\); \/\/ (.*)$/m);
  const script = `globalThis.printed = new Promise((resolve) => { console.log = resolve; });\n`;
  await inPage(bundle(["--format=esm"], script + example), async (browser) => {
    assert.equal(String(await browser.evaluate("globalThis.printed")), shown);
  });
});
