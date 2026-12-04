"""Independent fork-depth oracle: decode record headers, then ordinary BFS."""
import collections
import json
import sys
import uuid


def depths(records, origins):
    graph = {}
    for raw in records:
        data = bytes(raw)
        assert data[:8] == b"ERGRUN01"
        assert int.from_bytes(data[8:12], "little") == 1
        run = str(uuid.UUID(bytes=data[12:28]))
        graph.setdefault(run, set())
        offset = 69 + (32 if data[68] else 0)
        tag = data[offset]
        if tag == 3:
            parent = str(uuid.UUID(bytes=data[offset + 1:offset + 17]))
            graph.setdefault(parent, set()).add(run)
        else:
            assert tag in (1, 2)
    distance = {origin: 0 for origin in origins}
    queue = collections.deque(origins)
    while queue:
        parent = queue.popleft()
        for child in graph[parent]:
            if child not in distance:
                distance[child] = distance[parent] + 1
                queue.append(child)
    return [{"run": run, "forks": distance.get(run)} for run in sorted(graph)]


if __name__ == "__main__":
    request = json.load(sys.stdin)
    json.dump([depths(request["records"], origins) for origins in request["origins"]], sys.stdout)
