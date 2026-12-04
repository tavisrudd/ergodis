#!/usr/bin/env python3
"""Check the portable workflow dependency direction in the default graph."""

import json
from pathlib import Path
import subprocess


def main() -> None:
    root = Path(__file__).resolve().parents[1]
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--locked"], cwd=root
    ))
    packages = {p["id"]: p for p in metadata["packages"]}
    nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}

    def package_id(name: str) -> str:
        matches = [key for key, p in packages.items() if p["name"] == name]
        if len(matches) != 1:
            raise SystemExit(f"expected one {name} package")
        return matches[0]

    def closure(start: str) -> set[str]:
        seen, pending = set(), [start]
        while pending:
            current = pending.pop()
            if current in seen:
                continue
            seen.add(current)
            pending.extend(
                dep["pkg"] for dep in nodes[current]["deps"]
                if any(k["kind"] in (None, "build") for k in dep["dep_kinds"])
            )
        return seen

    runtime, session, core, verifier, rules, contract = map(
        package_id,
        (
            "ergodis-runtime",
            "ergodis-session",
            "ergodis",
            "ergodis-verify",
            "ergodis-rules",
            "ergodis-contract",
        ),
    )
    if any(workflow in closure(owner) for workflow in (runtime, session) for owner in (core, verifier)):
        raise SystemExit("solver or verifier depends on workflow")
    runtime_reachable = closure(runtime)
    expected = {runtime, verifier, rules, contract}
    if runtime_reachable.intersection(metadata["workspace_members"]) != expected:
        raise SystemExit("runtime workspace dependencies changed")
    session_reachable = closure(session)
    if core not in session_reachable or runtime in session_reachable:
        raise SystemExit("session must depend on core but not runtime")
    forbidden = {"tokio", "wasm-bindgen", "web-sys", "ergodis-private", "ergodis-host-native", "rayon"}
    if forbidden.intersection(packages[p]["name"] for p in runtime_reachable | session_reachable):
        raise SystemExit("workflow acquired a host or parallel dependency")
    core_edges = [d for d in packages[session]["dependencies"] if d["name"] == "ergodis"]
    if len(core_edges) != 1 or core_edges[0]["uses_default_features"] or core_edges[0]["features"]:
        raise SystemExit("session must select core features explicitly")
    core_features = subprocess.check_output(
        ["cargo", "tree", "--locked", "-p", "ergodis-session", "-e", "features", "-i", "ergodis"],
        cwd=root, text=True,
    )
    if 'ergodis feature "control-plane"' in core_features:
        raise SystemExit("default session enabled native control")
    print("runtime and session dependency boundaries passed")


if __name__ == "__main__":
    main()
