/*
 * FLINT control for exact phasor moments.
 *
 * For distinct positive integer steps b_1..b_n with total B and an order M,
 * compute the integers A_j = (j!)^2 [z^j] prod_i U(b_i^2 z), j <= M, where
 * U(z) = sum_j z^j / (j!)^2, and optionally the reduced fractions
 * A_j / B^(2j). The steps are the same lengths as the Ergodis timing
 * harness `examples/phasor_timing.rs` generates, and the digests use its
 * byte encoding, so the two programs' outputs can be compared directly.
 *
 * Usage: phasor_moments_flint <arm> <stop> <steps> <order> <bits> <rounds>
 *                             [prime_bits [ladder_ratio]]
 *
 *   arm   nmod-tree    per prime: product_roots, power_sums, log_series,
 *                      exp_series; fmpz_comb CRT
 *         nmod-direct  as nmod-tree, but power sums by direct powers
 *         fmpq         whole-integer: fmpz_poly product and power sums,
 *                      fmpq_poly log_series and exp_series
 *   stop  setup | forward | lift | reduce  (cumulative, as in the Ergodis
 *         harness, so per-stage instructions come from two-run differences)
 *   prime_bits  the per-prime arms use the largest primes below
 *         2^prime_bits, descending, until their product exceeds B^(2M).
 *         The default, 59, gave the fewest instructions at n = 64,
 *         M = 1024 of the sizes tried from 50 to 64 bits (63 and 64 bits
 *         cost about 20 per cent more there); at n = 64, M = 128 the sizes
 *         from 56 to 64 bits are within about six per cent, 60 bits being
 *         half a per cent below 59. The
 *         sweep is recorded with the evidence for this control.
 *   ladder_ratio  the lift rebuilds each A_j from only the shortest prefix
 *         of the primes whose product exceeds B^(2j), as Ergodis does.
 *         FLINT's CRT tree (fmpz_comb) serves one fixed prime set, so setup
 *         builds combs for a ladder of nested prefixes growing by this ratio
 *         (default 1.25), and A_j uses the shortest comb that covers it.
 *
 * The clock starts after library initialisation and input generation and
 * stops when the stage's results are in memory. The program prints the
 * prime count, modulus bits, the median wall time per stage and per
 * sub-phase, FNV-1a digests of A_0..A_M and of the reduced fractions, and
 * the peak resident set.
 */
#define _POSIX_C_SOURCE 199309L
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include <gmp.h>
#include <flint/flint.h>
#include <flint/fmpz.h>
#include <flint/fmpq.h>
#include <flint/fmpq_vec.h>
#include <flint/fmpz_vec.h>
#include <flint/fmpz_poly.h>
#include <flint/fmpq_poly.h>
#include <flint/nmod.h>
#include <flint/nmod_poly.h>
#include <flint/ulong_extras.h>

enum { STAGE_SETUP, STAGE_FORWARD, STAGE_LIFT, STAGE_REDUCE, STAGES };
static const char *stage_names[STAGES] = {"setup", "forward", "lift", "reduce"};
enum { SUB_CK, SUB_POWER, SUB_EXP, SUBS };
static const char *sub_names[SUBS] = {"log_u", "power_sums", "exp_scale"};

static double now(void)
{
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (double) t.tv_sec + 1e-9 * (double) t.tv_nsec;
}

static int compare_double(const void *a, const void *b)
{
    double x = *(const double *) a, y = *(const double *) b;
    return (x > y) - (x < y);
}

/* The same lengths as the Ergodis harness: `count` distinct values of
   exactly `bits` bits, spread by an odd stride. */
static void distinct_steps(ulong *steps, slong count, int bits)
{
    uint64_t half = UINT64_C(1) << (bits - 1);
    uint64_t stride = (UINT64_C(0x9e3779b97f4a7c15) & (half - 1)) | 1;
    for (slong i = 0; i < count; i++)
        steps[i] = half + (((uint64_t) i * stride) & (half - 1));
}

static uint64_t fnv_bytes(uint64_t h, const unsigned char *p, size_t len)
{
    for (size_t i = 0; i < len; i++)
    {
        h ^= p[i];
        h *= UINT64_C(0x100000001b3);
    }
    return h;
}

/* Hash a nonnegative integer as its little-endian byte length (eight bytes)
   followed by its little-endian magnitude, zero as one zero byte. */
static uint64_t fnv_fmpz(uint64_t h, const fmpz_t x, mpz_t scratch, unsigned char *buffer)
{
    size_t count = 0;
    fmpz_get_mpz(scratch, x);
    mpz_export(buffer, &count, -1, 1, -1, 0, scratch);
    if (count == 0)
        buffer[count++] = 0;
    unsigned char length[8];
    for (int i = 0; i < 8; i++)
        length[i] = (unsigned char) ((uint64_t) count >> (8 * i));
    h = fnv_bytes(h, length, 8);
    return fnv_bytes(h, buffer, count);
}

typedef struct
{
    slong n, order, primes;
    const ulong *steps;
    ulong total;
    ulong *prime;          /* primes */
    ulong *residue;        /* residue[j * primes + k] = A_j mod prime[k] */
    slong combs;           /* combs on nested prefixes of the primes */
    fmpz_comb_struct *comb;
    fmpz_comb_temp_struct *comb_temp;
    slong *comb_of;        /* comb_of[j] = the comb that recovers A_j */
    fmpz *moments;         /* A_0..A_M */
    fmpq *reduced;         /* A_j / B^(2j) in lowest terms */
    flint_bitcnt_t modulus_bits;
    double sub[SUBS];
} problem_t;

/* Odd primes below 2^prime_bits, descending, whose product exceeds B^(2M). */
static void choose_primes(problem_t *P, int prime_bits)
{
    fmpz_t bound, product;
    fmpz_init(bound);
    fmpz_init(product);
    fmpz_set_ui(bound, P->total);
    fmpz_pow_ui(bound, bound, 2 * (ulong) P->order);
    fmpz_one(product);
    slong capacity = 16, count = 0;
    P->prime = flint_malloc(capacity * sizeof(ulong));
    /* An odd start, so that stepping down by two visits every odd value. */
    ulong p = prime_bits == 64 ? UWORD_MAX : (UWORD(1) << prime_bits) - 1;
    p += 2;
    while (fmpz_cmp(product, bound) <= 0)
    {
        do
            p -= 2;
        while (!n_is_prime(p));
        if (p <= (ulong) P->order)
        {
            fprintf(stderr, "not enough primes above the order\n");
            exit(2);
        }
        if (count == capacity)
        {
            capacity *= 2;
            P->prime = flint_realloc(P->prime, capacity * sizeof(ulong));
        }
        P->prime[count++] = p;
        fmpz_mul_ui(product, product, p);
    }
    P->primes = count;
    P->modulus_bits = fmpz_bits(product);
    fmpz_clear(bound);
    fmpz_clear(product);
}

static void setup_nmod(problem_t *P, int prime_bits, double ladder_ratio)
{
    slong len = P->order + 1;
    choose_primes(P, prime_bits);
    P->residue = flint_malloc(len * P->primes * sizeof(ulong));

    /* need[j]: the fewest leading primes whose product exceeds B^(2j). */
    slong *need = flint_malloc(len * sizeof(slong));
    fmpz_t power, square, product;
    fmpz_init(power);
    fmpz_init(square);
    fmpz_init(product);
    fmpz_set_ui(square, P->total);
    fmpz_mul(square, square, square);
    fmpz_one(power);
    fmpz_set_ui(product, P->prime[0]);
    slong count = 1;
    for (slong j = 0; j < len; j++)
    {
        while (fmpz_cmp(product, power) <= 0)
            fmpz_mul_ui(product, product, P->prime[count++]);
        need[j] = count;
        fmpz_mul(power, power, square);
    }
    fmpz_clear(power);
    fmpz_clear(square);
    fmpz_clear(product);

    /* Ladder of prefix lengths, the last one all primes. */
    slong *ladder = flint_malloc((P->primes + 1) * sizeof(slong));
    slong rungs = 0, size = need[0];
    while (size < P->primes)
    {
        ladder[rungs++] = size;
        slong next = (slong) (size * ladder_ratio + 0.999999);
        size = FLINT_MAX(size + 1, next);
    }
    ladder[rungs++] = P->primes;
    P->combs = rungs;
    P->comb = flint_malloc(rungs * sizeof(fmpz_comb_struct));
    P->comb_temp = flint_malloc(rungs * sizeof(fmpz_comb_temp_struct));
    for (slong t = 0; t < rungs; t++)
    {
        fmpz_comb_init(P->comb + t, P->prime, ladder[t]);
        fmpz_comb_temp_init(P->comb_temp + t, P->comb + t);
    }
    P->comb_of = flint_malloc(len * sizeof(slong));
    for (slong j = 0, t = 0; j < len; j++)
    {
        while (ladder[t] < need[j])
            t++;
        P->comb_of[j] = t;
    }
    flint_free(ladder);
    flint_free(need);
}

/* One prime of the per-prime pipeline. */
static void forward_prime(problem_t *P, slong k, int direct, nmod_poly_t q,
                          nmod_poly_t s, nmod_poly_t u, nmod_poly_t c,
                          nmod_poly_t h, nmod_poly_t f, ulong *xs,
                          ulong *factorial, ulong *inverse_factorial)
{
    ulong p = P->prime[k];
    slong n = P->n, len = P->order + 1;
    nmod_t mod;
    nmod_init(&mod, p);
    double t0 = now();

    /* c_k = [z^k] log U, with U_j = 1 / (j!)^2 mod p. */
    factorial[0] = 1;
    for (slong j = 1; j < len; j++)
        factorial[j] = nmod_mul(factorial[j - 1], j, mod);
    inverse_factorial[len - 1] = nmod_inv(factorial[len - 1], mod);
    for (slong j = len - 1; j > 0; j--)
        inverse_factorial[j - 1] = nmod_mul(inverse_factorial[j], j, mod);
    nmod_poly_set_mod(u, mod);
    nmod_poly_set_mod(c, mod);
    nmod_poly_fit_length(u, len);
    for (slong j = 0; j < len; j++)
        u->coeffs[j] = nmod_mul(inverse_factorial[j], inverse_factorial[j], mod);
    _nmod_poly_set_length(u, len);
    _nmod_poly_normalise(u);
    nmod_poly_log_series(c, u, len);
    double t1 = now();

    /* Power sums s_1..s_M of x_i = b_i^2. */
    for (slong i = 0; i < n; i++)
        xs[i] = nmod_mul(P->steps[i] % p, P->steps[i] % p, mod);
    nmod_poly_set_mod(s, mod);
    if (direct)
    {
        nmod_poly_fit_length(s, len);
        ulong *sum = s->coeffs;
        for (slong j = 0; j < len; j++)
            sum[j] = 0;
        for (slong i = 0; i < n; i++)
        {
            ulong x = xs[i], power = x;
            for (slong j = 1; j < len; j++)
            {
                sum[j] = nmod_add(sum[j], power, mod);
                power = nmod_mul(power, x, mod);
            }
        }
        _nmod_poly_set_length(s, len);
        _nmod_poly_normalise(s);
    }
    else
    {
        nmod_poly_set_mod(q, mod);
        nmod_poly_product_roots_nmod_vec(q, xs, n);
        nmod_poly_power_sums(s, q, len);
    }
    double t2 = now();

    /* h_k = c_k s_k, F = exp(h), A_j = (j!)^2 f_j. */
    nmod_poly_set_mod(h, mod);
    nmod_poly_set_mod(f, mod);
    nmod_poly_fit_length(h, len);
    h->coeffs[0] = 0;
    for (slong j = 1; j < len; j++)
        h->coeffs[j] = nmod_mul(nmod_poly_get_coeff_ui(c, j), nmod_poly_get_coeff_ui(s, j), mod);
    _nmod_poly_set_length(h, len);
    _nmod_poly_normalise(h);
    nmod_poly_exp_series(f, h, len);
    for (slong j = 0; j < len; j++)
    {
        ulong a = nmod_poly_get_coeff_ui(f, j);
        P->residue[j * P->primes + k] = nmod_mul(nmod_mul(a, factorial[j], mod), factorial[j], mod);
    }
    double t3 = now();
    P->sub[SUB_CK] += t1 - t0;
    P->sub[SUB_POWER] += t2 - t1;
    P->sub[SUB_EXP] += t3 - t2;
}

static void forward_nmod(problem_t *P, int direct)
{
    slong len = P->order + 1;
    nmod_poly_t q, s, u, c, h, f;
    ulong p0 = P->prime[0];
    nmod_poly_init2(q, p0, P->n + 1);
    nmod_poly_init2(s, p0, len);
    nmod_poly_init2(u, p0, len);
    nmod_poly_init2(c, p0, len);
    nmod_poly_init2(h, p0, len);
    nmod_poly_init2(f, p0, len);
    ulong *xs = flint_malloc((P->n + 2 * len) * sizeof(ulong));
    ulong *factorial = xs + P->n, *inverse_factorial = factorial + len;
    for (slong k = 0; k < P->primes; k++)
        forward_prime(P, k, direct, q, s, u, c, h, f, xs, factorial, inverse_factorial);
    flint_free(xs);
    nmod_poly_clear(q);
    nmod_poly_clear(s);
    nmod_poly_clear(u);
    nmod_poly_clear(c);
    nmod_poly_clear(h);
    nmod_poly_clear(f);
}

static void lift_nmod(problem_t *P)
{
    P->moments = _fmpz_vec_init(P->order + 1);
    for (slong j = 0; j <= P->order; j++)
    {
        slong t = P->comb_of[j];
        fmpz_multi_CRT_ui(P->moments + j, P->residue + j * P->primes, P->comb + t,
                          P->comb_temp + t, 0);
    }
}

/* Whole-integer arm: the moments come out of fmpq_poly_exp_series. */
static void forward_fmpq(problem_t *P, fmpq_poly_t f)
{
    slong n = P->n, len = P->order + 1;
    double t0 = now();
    fmpq_poly_t u, c, h;
    fmpq_poly_init(u);
    fmpq_poly_init(c);
    fmpq_poly_init(h);
    fmpz_t factorial, square;
    fmpz_init(factorial);
    fmpz_init(square);
    fmpz_one(factorial);
    for (slong j = 0; j < len; j++)
    {
        if (j > 0)
            fmpz_mul_ui(factorial, factorial, j);
        fmpz_mul(square, factorial, factorial);
        fmpq_t t;
        fmpq_init(t);
        fmpz_one(fmpq_numref(t));
        fmpz_set(fmpq_denref(t), square);
        fmpq_poly_set_coeff_fmpq(u, j, t);
        fmpq_clear(t);
    }
    fmpq_poly_log_series(c, u, len);
    double t1 = now();

    fmpz *xs = _fmpz_vec_init(n);
    for (slong i = 0; i < n; i++)
        fmpz_set_ui(xs + i, P->steps[i] * P->steps[i]);
    fmpz_poly_t q, s;
    fmpz_poly_init(q);
    fmpz_poly_init(s);
    fmpz_poly_product_roots_fmpz_vec(q, xs, n);
    fmpz_poly_power_sums(s, q, len);
    double t2 = now();

    fmpq_t ck, term;
    fmpq_init(ck);
    fmpq_init(term);
    for (slong j = 1; j < len; j++)
    {
        fmpq_poly_get_coeff_fmpq(ck, c, j);
        fmpz_poly_get_coeff_fmpz(fmpq_numref(term), s, j);
        fmpz_one(fmpq_denref(term));
        fmpq_mul(term, term, ck);
        fmpq_poly_set_coeff_fmpq(h, j, term);
    }
    fmpq_poly_exp_series(f, h, len);
    double t3 = now();
    P->sub[SUB_CK] += t1 - t0;
    P->sub[SUB_POWER] += t2 - t1;
    P->sub[SUB_EXP] += t3 - t2;
    fmpq_clear(ck);
    fmpq_clear(term);
    fmpz_poly_clear(q);
    fmpz_poly_clear(s);
    _fmpz_vec_clear(xs, n);
    fmpz_clear(factorial);
    fmpz_clear(square);
    fmpq_poly_clear(u);
    fmpq_poly_clear(c);
    fmpq_poly_clear(h);
}

static void lift_fmpq(problem_t *P, const fmpq_poly_t f)
{
    fmpz_t factorial;
    fmpq_t coefficient;
    P->moments = _fmpz_vec_init(P->order + 1);
    fmpz_init(factorial);
    fmpq_init(coefficient);
    fmpz_one(factorial);
    for (slong j = 0; j <= P->order; j++)
    {
        if (j > 0)
            fmpz_mul_ui(factorial, factorial, j);
        fmpq_poly_get_coeff_fmpq(coefficient, f, j);
        fmpq_mul_fmpz(coefficient, coefficient, factorial);
        fmpq_mul_fmpz(coefficient, coefficient, factorial);
        if (!fmpz_is_one(fmpq_denref(coefficient)))
        {
            fprintf(stderr, "A_%ld is not an integer\n", (long) j);
            exit(3);
        }
        fmpz_set(P->moments + j, fmpq_numref(coefficient));
    }
    fmpz_clear(factorial);
    fmpq_clear(coefficient);
}

static void reduce(problem_t *P)
{
    fmpz_t square, power;
    P->reduced = _fmpq_vec_init(P->order + 1);
    fmpz_init(square);
    fmpz_init(power);
    fmpz_set_ui(square, P->total);
    fmpz_mul(square, square, square);
    fmpz_one(power);
    for (slong j = 0; j <= P->order; j++)
    {
        fmpq_set_fmpz_frac(P->reduced + j, P->moments + j, power);
        fmpz_mul(power, power, square);
    }
    fmpz_clear(square);
    fmpz_clear(power);
}

static void clear_round(problem_t *P)
{
    for (slong t = 0; t < P->combs; t++)
    {
        fmpz_comb_temp_clear(P->comb_temp + t);
        fmpz_comb_clear(P->comb + t);
    }
    flint_free(P->comb);
    flint_free(P->comb_temp);
    flint_free(P->comb_of);
    flint_free(P->prime);
    flint_free(P->residue);
    P->combs = 0;
    P->comb = NULL;
    P->comb_temp = NULL;
    P->comb_of = NULL;
    P->prime = NULL;
    P->residue = NULL;
}

/* The outputs of the previous round, kept so the last round's can be
   hashed; freed before the next round's clock starts. */
static void clear_outputs(problem_t *P)
{
    if (P->moments)
        _fmpz_vec_clear(P->moments, P->order + 1);
    if (P->reduced)
        _fmpq_vec_clear(P->reduced, P->order + 1);
    P->moments = NULL;
    P->reduced = NULL;
}

static long peak_rss_kib(void)
{
    FILE *status = fopen("/proc/self/status", "r");
    char line[256];
    long value = 0;
    if (!status)
        return 0;
    while (fgets(line, sizeof line, status))
        if (strncmp(line, "VmHWM:", 6) == 0)
            value = strtol(line + 6, NULL, 10);
    fclose(status);
    return value;
}

int main(int argc, char **argv)
{
    const char *usage = "usage: phasor_moments_flint <nmod-tree|nmod-direct|fmpq> "
                        "<setup|forward|lift|reduce> <steps> <order> <bits> <rounds> "
                        "[prime_bits [ladder_ratio]]\n";
    if (argc < 7 || argc > 9)
    {
        fputs(usage, stderr);
        return 2;
    }
    const char *arm = argv[1];
    int fmpq_arm = strcmp(arm, "fmpq") == 0;
    int direct = strcmp(arm, "nmod-direct") == 0;
    if (!fmpq_arm && !direct && strcmp(arm, "nmod-tree") != 0)
    {
        fputs(usage, stderr);
        return 2;
    }
    int stop = -1;
    for (int s = 0; s < STAGES; s++)
        if (strcmp(argv[2], stage_names[s]) == 0)
            stop = s;
    slong n = atol(argv[3]), order = atol(argv[4]);
    int bits = atoi(argv[5]);
    long rounds = atol(argv[6]);
    int prime_bits = argc >= 8 ? atoi(argv[7]) : 59;
    double ladder_ratio = argc >= 9 ? atof(argv[8]) : 1.25;
    if (stop < 0 || n < 1 || order < 1 || bits < 2 || bits > 31 || rounds < 1
        || prime_bits < 20 || prime_bits > 64 || !(ladder_ratio > 1.0) || (uint64_t) n > (UINT64_C(1) << (bits - 1)))
    {
        fputs(usage, stderr);
        return 2;
    }
    flint_set_num_threads(1);

    ulong *steps = flint_malloc(n * sizeof(ulong));
    distinct_steps(steps, n, bits);
    ulong total = 0;
    for (slong i = 0; i < n; i++)
        total += steps[i];

    double *times = flint_calloc(STAGES * rounds, sizeof(double));
    double *subs = flint_calloc(SUBS * rounds, sizeof(double));
    uint64_t moment_digest = 0, reduced_digest = 0;
    slong primes = 0, combs = 0;
    flint_bitcnt_t modulus_bits = 0;
    problem_t P;
    memset(&P, 0, sizeof P);
    P.n = n;
    P.order = order;
    P.steps = steps;
    P.total = total;
    /* The whole-integer arm's series, created inside each round's forward
       stage and freed after the round, like the other outputs. */
    fmpq_poly_t series;

    for (long r = 0; r < rounds; r++)
    {
        memset(P.sub, 0, sizeof P.sub);
        clear_outputs(&P);
        double clock = now(), t;
        if (!fmpq_arm)
            setup_nmod(&P, prime_bits, ladder_ratio);
        t = now();
        times[STAGE_SETUP * rounds + r] = t - clock;
        clock = t;
        primes = P.primes;
        combs = P.combs;
        modulus_bits = P.modulus_bits;
        if (stop >= STAGE_FORWARD)
        {
            if (fmpq_arm)
            {
                fmpq_poly_init(series);
                forward_fmpq(&P, series);
            }
            else
                forward_nmod(&P, direct);
            t = now();
            times[STAGE_FORWARD * rounds + r] = t - clock;
            clock = t;
        }
        if (stop >= STAGE_LIFT)
        {
            if (fmpq_arm)
                lift_fmpq(&P, series);
            else
                lift_nmod(&P);
            t = now();
            times[STAGE_LIFT * rounds + r] = t - clock;
            clock = t;
        }
        if (stop >= STAGE_REDUCE)
        {
            reduce(&P);
            t = now();
            times[STAGE_REDUCE * rounds + r] = t - clock;
        }
        for (int s = 0; s < SUBS; s++)
            subs[s * rounds + r] = P.sub[s];
        clear_round(&P);
        if (fmpq_arm && stop >= STAGE_FORWARD)
            fmpq_poly_clear(series);
    }

    if (stop >= STAGE_LIFT)
    {
        mpz_t scratch;
        mpz_init(scratch);
        flint_bitcnt_t widest = 8;
        for (slong j = 0; j <= order; j++)
        {
            widest = FLINT_MAX(widest, fmpz_bits(P.moments + j));
            if (stop >= STAGE_REDUCE)
                widest = FLINT_MAX(widest, fmpz_bits(fmpq_denref(P.reduced + j)));
        }
        unsigned char *buffer = flint_malloc(widest / 8 + 16);
        moment_digest = UINT64_C(0xcbf29ce484222325);
        reduced_digest = UINT64_C(0xcbf29ce484222325);
        for (slong j = 0; j <= order; j++)
        {
            moment_digest = fnv_fmpz(moment_digest, P.moments + j, scratch, buffer);
            if (stop >= STAGE_REDUCE)
            {
                reduced_digest = fnv_fmpz(reduced_digest, fmpq_numref(P.reduced + j), scratch, buffer);
                reduced_digest = fnv_fmpz(reduced_digest, fmpq_denref(P.reduced + j), scratch, buffer);
            }
        }
        flint_free(buffer);
        mpz_clear(scratch);
    }

    printf("arm %s prime_bits %d ladder_ratio %.3f combs %ld\n", arm, prime_bits, ladder_ratio,
           (long) combs);
    printf("primes %ld modulus_bits %lu\n", (long) primes, (unsigned long) modulus_bits);
    for (int s = 0; s <= stop; s++)
    {
        qsort(times + s * rounds, rounds, sizeof(double), compare_double);
        printf("%s %.6f s\n", stage_names[s], times[s * rounds + rounds / 2]);
    }
    if (stop >= STAGE_FORWARD)
        for (int s = 0; s < SUBS; s++)
        {
            qsort(subs + s * rounds, rounds, sizeof(double), compare_double);
            printf("forward.%s %.6f s\n", sub_names[s], subs[s * rounds + rounds / 2]);
        }
    if (stop >= STAGE_LIFT)
        printf("moments_digest %016llx\n", (unsigned long long) moment_digest);
    if (stop >= STAGE_REDUCE)
        printf("reduced_digest %016llx\n", (unsigned long long) reduced_digest);
    printf("peak_rss_kib %ld\n", peak_rss_kib());

    clear_outputs(&P);
    flint_free(times);
    flint_free(subs);
    flint_free(steps);
    flint_cleanup_master();
    return 0;
}
