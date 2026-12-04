#!/usr/bin/env python3
"""The timed TypeDB client for one sample of the Datalog scaling comparison.

It runs against a TypeDB server the harness has already started on an empty
data directory, and does everything a TypeDB user does to answer the query
from the fact files:

1. create the database and define the schema and the recursive functions
   (`benches/datalog-scaling/<stem>.tql`) in one schema transaction;
2. bulk-load the facts with TypeDB's own loader, first one `node` entity per
   id of the instance's domain, then each input relation, each relation
   matching its two nodes by key;
3. run the read query (`<stem>.query.tql`) through the server's HTTP API with
   no answer-count limit; and
4. write the answer rows as tab-separated decimal tuples, one per line, to
   `OUT_DIR/<relation>.csv`, the file every other arm writes.

The loader reads comma-separated files, so the harness converts the
tab-separated fact files and writes the domain's id list once per instance,
outside the timed region. The client prints one JSON line with the time of
each stage. It exits non-zero on any loader rejection or query error.

usage: datalog_typedb_client.py --loader BIN --address HOST:PORT --http URL
         --schema TQL --query TQL --csv-dir DIR --relations NAME:ARITY,...
         --out FILE [--batch-rows N] [--parallel-batches N]
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

USERNAME, PASSWORD = "admin", "password"
DATABASE = "scaling"
NODE_TEMPLATE = "given $i: integer;\ninsert $n isa node, has nid == $i;\n"
TEMPLATES = {
    1: "given $p: integer;\nmatch $x isa node, has nid == $p;\ninsert {r}(a: $x);\n",
    2: ("given $p: integer, $q: integer;\n"
        "match $x isa node, has nid == $p; $y isa node, has nid == $q;\n"
        "insert {r}(a: $x, b: $y);\n"),
}


ROW = re.compile(rb'\{"a":(\d+)(?:,"b":(\d+))?\}')


def post(url: str, body: dict, token: str | None = None, raw: bool = False):
    headers = {"Content-Type": "application/json"}
    if token:
        headers["Authorization"] = f"Bearer {token}"
    request = urllib.request.Request(url, data=json.dumps(body).encode(),
                                     headers=headers, method="POST")
    try:
        with urllib.request.urlopen(request) as response:
            text = response.read()
            if response.status != 200:
                raise SystemExit(f"{url}: HTTP {response.status}: {text[:400]!r}")
    except urllib.error.HTTPError as error:
        raise SystemExit(f"{url}: HTTP {error.code}: {error.read()[:600]!r}") from None
    if raw:
        return text
    return json.loads(text) if text else {}


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--loader", required=True)
    parser.add_argument("--address", required=True)
    parser.add_argument("--http", required=True)
    parser.add_argument("--schema", required=True, type=Path)
    parser.add_argument("--query", required=True, type=Path)
    parser.add_argument("--csv-dir", required=True, type=Path)
    parser.add_argument("--relations", required=True)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--work", required=True, type=Path)
    parser.add_argument("--batch-rows", type=int, default=250)
    parser.add_argument("--parallel-batches", type=int, default=4)
    args = parser.parse_args()
    args.work.mkdir(parents=True, exist_ok=True)

    started = time.perf_counter_ns()
    token = post(f"{args.http}/v1/signin", {"username": USERNAME, "password": PASSWORD})["token"]
    post(f"{args.http}/v1/databases/{DATABASE}", {}, token)
    post(f"{args.http}/v1/query", {"databaseName": DATABASE, "transactionType": "schema",
                                   "query": args.schema.read_text(), "commit": True}, token)
    schema_done = time.perf_counter_ns()

    relations = [(name, int(arity)) for name, arity in
                 (item.split(":") for item in args.relations.split(","))]
    loads = [("node", NODE_TEMPLATE, args.csv_dir / "nodes.csv")] + [
        (name, TEMPLATES[arity].replace("{r}", name), args.csv_dir / f"{name}.csv")
        for name, arity in relations]
    loaded = {}
    for name, template, data in loads:
        query = args.work / f"load-{name}.tql"
        query.write_text(template)
        result = subprocess.run(
            [args.loader, "--address", args.address, "--username", USERNAME,
             "--password", PASSWORD, "--tls-disabled", "--database", DATABASE,
             "--no-checkpoint", "--stop-on-error", "--max-rejects", "0",
             "--output-dir", str(args.work / f"loader-{name}"),
             "--query", str(query), "--data", str(data),
             "--batch-rows", str(args.batch_rows),
             "--parallel-batches", str(args.parallel_batches)],
            capture_output=True, text=True)
        committed = [line for line in result.stdout.splitlines() if "Rows committed" in line]
        rejected = [line for line in result.stdout.splitlines() if "Rows rejected" in line]
        if result.returncode != 0 or not rejected or rejected[-1].split()[-1] != "0":
            raise SystemExit(f"loader {name} failed ({result.returncode}): "
                             f"{(result.stdout + result.stderr)[-800:]}")
        loaded[name] = int(committed[-1].split()[-1]) if committed else None
    load_done = time.perf_counter_ns()

    body = post(f"{args.http}/v1/query", {
        "databaseName": DATABASE, "transactionType": "read",
        "query": args.query.read_text(),
        "queryOptions": {"answerCountLimit": 1 << 62, "includeInstanceTypes": False},
    }, token, raw=True)
    query_done = time.perf_counter_ns()

    # The answers are flat documents `{"a":1,"b":2}`; they are copied to the
    # output without building one Python object per row, which at millions
    # of rows would cost more memory than the server.
    head = body[:200]
    if not head.startswith(b'{"queryType":"read","answerType":"conceptDocuments","answers":['):
        raise SystemExit(f"unexpected response: {head!r}")
    if not body.rstrip().endswith(b'"warning":null}'):
        raise SystemExit(f"query warning: {body[-400:]!r}")
    rows = 0
    with open(args.out, "wb") as out:
        for match in ROW.finditer(body):
            a, b = match.group(1), match.group(2)
            out.write(a + b"\t" + b + b"\n" if b is not None else a + b"\n")
            rows += 1
    if rows != body.count(b'{"a":'):
        raise SystemExit("answer rows did not all parse")
    written = time.perf_counter_ns()
    print(json.dumps({
        "schema_ns": schema_done - started,
        "load_ns": load_done - schema_done,
        "query_ns": query_done - load_done,
        "write_ns": written - query_done,
        "total_ns": written - started,
        "loaded_rows": loaded,
        "answers": rows,
        "response_bytes": len(body),
    }))
    return 0


if __name__ == "__main__":
    sys.exit(main())
