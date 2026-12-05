use super::*;

#[test]
fn dropping_a_deep_formula_does_not_recurse() {
    let f = std::thread::Builder::new()
        .stack_size(64 * 1024)
        .spawn(|| {
            let mut f = Formula::True;
            for k in 0..1_000_000 {
                f = if k % 3 == 0 {
                    Formula::Not { inner: Box::new(f) }
                } else if k % 3 == 1 {
                    Formula::And {
                        items: vec![f, Formula::False],
                    }
                } else {
                    Formula::Implies {
                        lhs: Box::new(Formula::False),
                        rhs: Box::new(f),
                    }
                };
            }
            drop(f);
        })
        .expect("thread");
    f.join().expect("no stack overflow");
}
