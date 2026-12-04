/*
 * Hand-written graph searches for the scaling queries: a reference lower
 * bound for a program that knows the query in advance, not a Datalog engine.
 * Same fact files and same output relation as the engines; no rules, no
 * general join planning, no certificate.
 *
 *   lower_bound blast  FACT_DIR OUT_DIR   breadth-first search over reversed
 *                                         depends edges from each vulnerable
 *                                         package; writes affected.csv
 *   lower_bound access FACT_DIR OUT_DIR   per user, a depth-first walk up the
 *                                         subgroup edges from its groups, then
 *                                         the resources of every role held;
 *                                         writes can_access.csv
 */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    uint32_t *v; /* flat tuples */
    size_t n;    /* tuples */
} rel;

static void die(const char *what) {
    fprintf(stderr, "lower_bound: %s\n", what);
    exit(1);
}

static void *xmalloc(size_t bytes) {
    void *p = malloc(bytes ? bytes : 1);
    if (!p) die("out of memory");
    return p;
}

static rel read_rel(const char *dir, const char *name, int arity) {
    char path[4096];
    snprintf(path, sizeof path, "%s/%s.facts", dir, name);
    FILE *f = fopen(path, "rb");
    if (!f) die(path);
    fseek(f, 0, SEEK_END);
    long size = ftell(f);
    fseek(f, 0, SEEK_SET);
    char *buf = xmalloc((size_t)size + 1);
    if (fread(buf, 1, (size_t)size, f) != (size_t)size) die("short read");
    fclose(f);
    buf[size] = 0;
    size_t lines = 0;
    for (long i = 0; i < size; i++) lines += buf[i] == '\n';
    rel r = {xmalloc((lines + 1) * (size_t)arity * 4), 0};
    size_t k = 0;
    uint64_t value = 0;
    int digits = 0;
    for (long i = 0; i <= size; i++) {
        char c = buf[i];
        if (c >= '0' && c <= '9') {
            value = value * 10 + (uint64_t)(c - '0');
            digits++;
        } else if (digits) {
            r.v[k++] = (uint32_t)value;
            value = 0;
            digits = 0;
        }
    }
    if (k % (size_t)arity) die("ragged fact file");
    r.n = k / (size_t)arity;
    free(buf);
    return r;
}

/* Compressed rows of `from -> to` over `nodes` keys. */
typedef struct {
    uint32_t *off, *list;
} csr;

static csr build(const rel *r, int from, int to, uint32_t nodes) {
    csr g = {xmalloc(((size_t)nodes + 1) * 4), xmalloc(r->n * 4 + 4)};
    memset(g.off, 0, ((size_t)nodes + 1) * 4);
    for (size_t i = 0; i < r->n; i++) g.off[r->v[2 * i + from] + 1]++;
    for (uint32_t p = 0; p < nodes; p++) g.off[p + 1] += g.off[p];
    uint32_t *fill = xmalloc((size_t)nodes * 4);
    memcpy(fill, g.off, (size_t)nodes * 4);
    for (size_t i = 0; i < r->n; i++) g.list[fill[r->v[2 * i + from]]++] = r->v[2 * i + to];
    free(fill);
    return g;
}

static uint32_t max_value(const rel *r, int arity) {
    uint32_t m = 0;
    for (size_t i = 0; i < r->n * (size_t)arity; i++)
        if (r->v[i] > m) m = r->v[i];
    return m;
}

typedef struct {
    FILE *f;
    char buf[1 << 16];
    size_t at;
} out;

static void put_u32(out *o, uint32_t value, char end) {
    char digits[11];
    int n = 0;
    do {
        digits[n++] = (char)('0' + value % 10);
        value /= 10;
    } while (value);
    if (o->at + 12 > sizeof o->buf) {
        fwrite(o->buf, 1, o->at, o->f);
        o->at = 0;
    }
    while (n) o->buf[o->at++] = digits[--n];
    o->buf[o->at++] = end;
}

static void open_out(out *o, const char *dir, const char *name) {
    char path[4096];
    snprintf(path, sizeof path, "%s/%s", dir, name);
    o->f = fopen(path, "wb");
    if (!o->f) die(path);
    o->at = 0;
}

static void close_out(out *o) {
    fwrite(o->buf, 1, o->at, o->f);
    fclose(o->f);
}

static int blast(const char *facts, const char *dir) {
    rel dep = read_rel(facts, "depends", 2);
    rel vul = read_rel(facts, "vulnerable", 1);
    uint32_t nodes = 1 + (max_value(&dep, 2) > max_value(&vul, 1) ? max_value(&dep, 2) : max_value(&vul, 1));
    csr up = build(&dep, 1, 0, nodes); /* dependency -> dependents */
    uint8_t *seen = xmalloc(nodes);
    memset(seen, 0, nodes);
    uint32_t *queue = xmalloc((size_t)nodes * 4);
    size_t head = 0, tail = 0;
    for (size_t i = 0; i < vul.n; i++)
        if (!seen[vul.v[i]]) seen[vul.v[i]] = 1, queue[tail++] = vul.v[i];
    while (head < tail) {
        uint32_t p = queue[head++];
        for (uint32_t k = up.off[p]; k < up.off[p + 1]; k++) {
            uint32_t q = up.list[k];
            if (!seen[q]) seen[q] = 1, queue[tail++] = q;
        }
    }
    out o;
    open_out(&o, dir, "affected.csv");
    for (size_t i = 0; i < tail; i++) put_u32(&o, queue[i], '\n');
    close_out(&o);
    return 0;
}

static int access(const char *facts, const char *dir) {
    rel in_group = read_rel(facts, "in_group", 2), subgroup = read_rel(facts, "subgroup", 2);
    rel role_of = read_rel(facts, "role_of", 2), user_role = read_rel(facts, "user_role", 2);
    rel grants = read_rel(facts, "grants", 2);
    uint32_t nodes = 0;
    const rel *all[] = {&in_group, &subgroup, &role_of, &user_role, &grants};
    for (int i = 0; i < 5; i++) {
        uint32_t m = max_value(all[i], 2) + 1;
        if (m > nodes) nodes = m;
    }
    csr groups = build(&in_group, 0, 1, nodes), parents = build(&subgroup, 0, 1, nodes);
    csr roles = build(&role_of, 0, 1, nodes), direct = build(&user_role, 0, 1, nodes);
    csr grant = build(&grants, 0, 1, nodes);
    /* Visit stamps, so nothing is cleared between users. */
    uint32_t *group_mark = xmalloc((size_t)nodes * 4), *resource_mark = xmalloc((size_t)nodes * 4);
    memset(group_mark, 0, (size_t)nodes * 4);
    memset(resource_mark, 0, (size_t)nodes * 4);
    uint32_t *stack = xmalloc((size_t)nodes * 4);
    out o;
    open_out(&o, dir, "can_access.csv");
    uint32_t stamp = 0;
    for (uint32_t u = 0; u < nodes; u++) {
        if (groups.off[u] == groups.off[u + 1] && direct.off[u] == direct.off[u + 1]) continue;
        stamp++;
        size_t top = 0;
        for (uint32_t k = groups.off[u]; k < groups.off[u + 1]; k++) {
            uint32_t g = groups.list[k];
            if (group_mark[g] != stamp) group_mark[g] = stamp, stack[top++] = g;
        }
#define GRANT_ROLE(r)                                                              \
    for (uint32_t j = grant.off[r]; j < grant.off[(r) + 1]; j++) {                 \
        uint32_t x = grant.list[j];                                                \
        if (resource_mark[x] != stamp) {                                           \
            resource_mark[x] = stamp;                                              \
            put_u32(&o, u, '\t');                                                  \
            put_u32(&o, x, '\n');                                                  \
        }                                                                          \
    }
        while (top) {
            uint32_t g = stack[--top];
            for (uint32_t k = roles.off[g]; k < roles.off[g + 1]; k++) GRANT_ROLE(roles.list[k]);
            for (uint32_t k = parents.off[g]; k < parents.off[g + 1]; k++) {
                uint32_t h = parents.list[k];
                if (group_mark[h] != stamp) group_mark[h] = stamp, stack[top++] = h;
            }
        }
        for (uint32_t k = direct.off[u]; k < direct.off[u + 1]; k++) GRANT_ROLE(direct.list[k]);
    }
    close_out(&o);
    return 0;
}

int main(int argc, char **argv) {
    if (argc != 4) die("usage: lower_bound blast|access FACT_DIR OUT_DIR");
    if (!strcmp(argv[1], "blast")) return blast(argv[2], argv[3]);
    if (!strcmp(argv[1], "access")) return access(argv[2], argv[3]);
    die("unknown query");
    return 1;
}
