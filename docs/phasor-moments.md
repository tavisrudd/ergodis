# Exact phasor moments

`ergodis::phasor_moments` computes the exact moments of a planar walk with
uniform random phases, the value and gradient of a signed loss on those
moments, and the inverse map from the moments to the polynomial whose roots
are the squared step lengths. Every answer is an exact integer or rational
number.

## The model

Take nonnegative integer step lengths `b_1, ..., b_n` with positive total `B`
and independent uniform phases `t_i`. The moments of the squared length,

```text
A_j = E |b_1 e^(i t_1) + ... + b_n e^(i t_n)|^(2j),
```

are integers between `0` and `B^(2j)`. Dividing by `B^(2j)` gives the moments
`m_j` of the walk with normalized weights `w_i = b_i / B`.

| Entry point                 | Input                                   | Output                                               |
|-----------------------------|-----------------------------------------|------------------------------------------------------|
| `PhasorWalk::new`           | steps `b_i`, order `M`                  | a workspace holding the per-prime forward results    |
| `PhasorWalk::moments`       |                                         | `A_0..A_M`, and `m_j` in lowest terms                |
| `PhasorWalk::loss_gradient` | integer `loss_0..loss_M`, scale `E > 0` | the value and gradient of `L = sum_j loss_j m_j / E` |
| `phasor_inverse`            | total `B`, step count `n`, `A_0..A_n`   | `prod_i (t - b_i^2)` with multiplicities             |

`phasor_prefix` and `phasor_loss_gradient` are one-call forms of the first
three. A walk serves any number of losses: each gradient reuses the forward
results and adds only its own per-prime pass.

The loss value is returned as the numerator `sum_j loss_j B^(2(M-j)) A_j` over
`E B^(2M)`. The gradient comes in two forms, both in the input order of the
steps. `fixed_total` holds the derivatives of that numerator in each `b_i`
with `B` held fixed; over `E B^(2M-1)` they are the derivatives in the weights
`w_i`. `projected` holds the derivatives through the normalization
`w = b / B`, over `E B^(2M+1)`. Rescaling every step leaves the loss
unchanged, so `sum_i b_i projected_i` is zero. At `M = 0` the moments are just
`A_0 = 1`, the fixed-total numerators are zero, and their denominator is `E`.
A zero-length step has a zero fixed-total derivative and a defined projected
derivative, which an optimizer at the boundary of the simplex needs.

`examples/phasor_moments.rs` runs all three on a small walk:

```text
cargo run --release --example phasor_moments
```

## How it works

The exponential generating series of the moments factors over the steps:

```text
sum_j A_j z^j / (j!)^2 = prod_i U(b_i^2 z),   U(z) = sum_j z^j / (j!)^2.
```

This is the generating-series form of the classical moment formula for
uniform random walks with unequal steps; see Borwein, Straub, Wan and
Zudilin, *Densities of short uniform random walks*, Canad. J. Math. 64
(2012). Its logarithm is `sum_k c_k s_k z^k`, where `c_k = [z^k] log U` and
`s_k = sum_i b_i^(2k)` are power sums. The moments through `A_M` therefore
need the power sums, the coefficients `c_k` and one series exponential. Moving
between a polynomial and the power sums of its roots through series
logarithms and exponentials is the method of Bostan, Flajolet, Salvy and
Schost, *Fast computation of special resultants*, J. Symbolic Comput. 41
(2006); the inverse below runs it in the other direction. Adding
one step at a time instead costs about `n M^2` big-integer operations.

All arithmetic runs modulo word-size primes `p = c 2^k + 1` and is recovered
by the Chinese remainder theorem (CRT). The primes are chosen so their product
exceeds the largest possible answer. For the moments that is `B^(2M)`, about
`2 M log2 B` bits, and each `A_j` is recovered from only the primes that cover
`B^(2j)`. For the gradient it is twice the larger of
`2 B^(2M-1) sum_j j |loss_j|` and `B^(2M) sum_j |loss_j|`, so large loss
coefficients add primes. The gradient's primes continue the same sequence as
the moments' primes, so forward results already computed are reused. Repeated
step lengths are grouped before any arithmetic.

| Stage, per prime        | Method                                                                |
|-------------------------|-----------------------------------------------------------------------|
| Power sums `s_1..s_M`   | subproduct tree of `prod (1 - b_i^2 z)` in blocks of about `M` points |
| `A_0..A_M`              | `log U` by the route its length selects, one Newton exponential       |
| Loss value and gradient | one middle product, then evaluation at the distinct `b_i^2`           |
| Inverse, first pass     | `log U` by the same route, and the logarithm `log F` of the moments   |
| Inverse, second pass    | one exponential of the power sums                                     |

The coefficients of `log U` come from one of two routes, chosen once from the
series length before any prime is processed. Short series use the recurrence
`k w_k = -sum_(i<k) w_i w_(k-i)` for `w = z (log U)'`, which follows from
`theta^2 U = z U` with `theta = z d/dz` and costs about `M^2 / 4` products
per prime. Longer series use a series logarithm by Newton iteration. The
other ring operations per prime are quasi-linear in `n + M`, using
number-theoretic transforms. Reconstruction uses Garner's algorithm, whose
cost per value is quadratic in the number of primes. Each prime's results sit
in their own contiguous column, so the primes are independent units of work.

The arithmetic lives in the `ergodis-modular` crate. Its `PrimeContext` owns
one prime's transform tables and scratch, computes products, series inverses,
logarithms and exponentials, weighted power sums and multipoint evaluation
without allocating, and rebinds to the next prime in place. `CrtBasis` chooses
the primes and reconstructs the integers.

## The inverse and its limits

The caller supplies the step count `n` and the moments `A_0..A_n`; later
moments are not read. The first pass recovers
`H_j = (j!)^2 [z^j] log F = C_j s_j` and the integers `C_j = (j!)^2 c_j`, which
are nonzero. A prime can divide some `C_j` (for example 11 divides
`C_4 = -33`, and 97 divides `C_13`), so the inverse reconstructs `H_j` and
`C_j` as signed integers and divides them over the integers, never modulo a
prime. The second pass takes `exp(-sum_j s_j z^j / j) = prod_i (1 - b_i^2 z)`,
and reversing its coefficients gives `prod_i (t - b_i^2)`.

The input is refused unless `A_0 = 1`, `A_1 <= B^2 <= n A_1`,
`A_j <= B^(2j)`, each `s_j` is an integer between `0` and `B^(2j)`, and each
coefficient of `prod_i (1 - b_i^2 z)` has the alternating sign and magnitude at
most `B^(2k)` of a product of nonnegative squares summing to at most `B^2`. A
refusal is certain.

The two passes use primes covering signed values of magnitude
`(n!)^2 2^n B^(2n)` and `n B^(2n)`. The first covers every `H_j` of an input
that passes the moment checks, valid or not, because `|H_j|` is then at most
`(j!)^2 B^(2j)` times `[w^j] -log(2 - U(w))`, which is at most `2^j`. The
second makes Newton's identities between the accepted power sums and
coefficients hold over the integers, not only modulo the primes. An accepted
answer is therefore the unique monic polynomial of degree `n` whose roots
`x_i` satisfy `A_j = (j!)^2 [z^j] prod_i U(x_i z)` for every `j <= n`, and it
is exact whenever the moments come from a walk with this total and step count.
Acceptance does not prove that the roots are squares of nonnegative integers
summing to `B`: with `B = 2` and two steps, the moments `(1, 3, 9)` are
accepted as `t^2 - 3t`. Finding the roots, recovering steps from noisy moments
and the conditioning of that problem are outside this module.

## Checks

`python/phasor_moments_oracle.py` is an independent standard-library oracle.
It computes the moments by the one-step recurrence and by direct expansion over
compositions, the gradient by exact dual numbers through the recurrence, and
the polynomial by direct expansion. It writes
`tests/fixtures/phasor_moment_cases.json`, which
`tests/phasor_moments_python_parity.rs` replays:

```text
python3 -I python/phasor_moments_oracle.py --check
cargo test --test codes phasor_moments
```

The fixture covers equal steps, almost equal steps, additive collisions such
as `(1, 2, 3, 5)`, repeated lengths, zero steps, a prime total whose
denominators `B^(2j)` stay in lowest terms, steps above `2^40`, losses near
`10^12`, a single step whose gradient exceeds every moment, order zero, and
every two-step walk with steps below 4 through order 4. Unit tests compare
larger random walks with the recurrence, check every polynomial root, check
permutation and rescaling invariance, compare the multipliers `C_j` with the
oracle, divide exactly through a basis containing 97, which divides `C_13`,
refuse corrupted prefixes, and require the per-prime passes not to allocate.

## Reference

The derivation of the transforms and of the bounds above is the subject of an
accompanying paper, which this page will cite.
