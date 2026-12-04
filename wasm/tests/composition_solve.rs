use ergodis::composition_io::compose;
use ergodis_wasm::compose_json;
use std::{env, fs, hint::black_box};

#[test]
fn composition_json_preserves_the_native_result() {
    let document = env::var("ERGODIS_COMPOSITION_INPUT").map_or_else(
        |_| include_str!("../../examples/data/compose.json").to_string(),
        |path| fs::read_to_string(path).unwrap(),
    );
    let iterations = env::var("ERGODIS_COMPOSITION_ITERATIONS")
        .map_or(1, |value| value.parse::<usize>().unwrap());
    assert!(iterations > 0);
    let expected =
        serde_json::to_string(&compose(serde_json::from_str(&document).unwrap(), false).unwrap())
            .unwrap();
    let mut result = String::new();
    for _ in 0..iterations {
        result = compose_json(black_box(&document)).unwrap();
    }
    assert_eq!(result, expected);
    println!("{result}");
}
