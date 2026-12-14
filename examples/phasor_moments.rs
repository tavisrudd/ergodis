//! Exact moments of a planar walk with uniform phases, one loss gradient and
//! the inverse to the polynomial whose roots are the squared step lengths.
//!
//! Run with `cargo run --release --example phasor_moments`.

use ergodis::phasor_moments::{phasor_inverse, PhasorWalk};
use num_bigint::{BigInt, BigUint};

fn main() {
    let steps = [3u64, 3, 6, 9];
    let order = 6;

    let mut walk = PhasorWalk::new(&steps, order).expect("valid steps");
    let moments = walk.moments();
    println!("steps {steps:?}, total B = {}", moments.total());
    let reduced = moments.reduced();
    for (j, (a, (numerator, denominator))) in moments.moments().iter().zip(&reduced).enumerate() {
        println!("A_{j} = {a}, m_{j} = {numerator}/{denominator}");
    }

    // L = (m_2 - 2 m_1) / 3: a signed loss with integer coefficients.
    let loss: Vec<BigInt> = [0i64, -2, 1, 0, 0, 0, 0].map(BigInt::from).to_vec();
    let gradient = walk
        .loss_gradient(&loss, &BigUint::from(3u32))
        .expect("valid loss");
    println!("L = {} / {}", gradient.loss(), gradient.loss_denominator());
    println!(
        "dL/db through b/B: {} / {}",
        joined(gradient.projected()),
        gradient.projected_denominator()
    );

    let polynomial =
        phasor_inverse(moments.total(), steps.len(), moments.moments()).expect("an exact prefix");
    println!(
        "prod (t - b_i^2), lowest degree first: {}",
        joined(polynomial.coefficients())
    );
}

fn joined(values: &[BigInt]) -> String {
    let parts: Vec<String> = values.iter().map(ToString::to_string).collect();
    format!("[{}]", parts.join(", "))
}
