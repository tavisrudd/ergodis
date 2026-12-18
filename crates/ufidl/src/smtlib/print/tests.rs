use super::super::SmtSession;
use super::Symbol;

#[test]
fn only_names_that_need_quotes_get_them() {
    for bare in [
        "x",
        "x1",
        "a.b",
        "@k",
        "-5",
        "<=x",
        "~!@$%^&*_-+=<>.?/",
        "model",
        "Let",
        "asserted",
    ] {
        assert_eq!(Symbol(bare).to_string(), bare);
    }
    for quoted in [
        "",
        "a b",
        "1x",
        "7",
        "a:b",
        ":k",
        "a#",
        "(",
        "\"",
        ";c",
        "é",
        "a\nb",
        "let",
        "as",
        "_",
        "!",
        "par",
        "STRING",
        "assert",
        "push",
        "get-model",
    ] {
        assert_eq!(Symbol(quoted).to_string(), format!("|{quoted}|"));
    }
}

#[test]
fn a_printed_model_reads_back_with_the_same_names() {
    let names = [
        "a b",
        "1x",
        "",
        "forall",
        "a:b",
        "é",
        "plain",
        "x\nunsat\ny",
    ];
    let mut script = String::new();
    for (i, name) in names.iter().enumerate() {
        script += &format!("(declare-const |{name}| Int) (assert (= |{name}| {i}))");
    }
    let out = SmtSession::default()
        .run_script(&format!("{script} (check-sat) (get-model)"))
        .expect("solves");
    let model = &out[1];
    assert!(model.contains("(define-fun plain () Int 6)"), "{model}");
    let definitions = model
        .strip_prefix("(model")
        .and_then(|m| m.strip_suffix(')'))
        .expect("a model");
    let mut check = definitions.to_string();
    for (i, name) in names.iter().enumerate() {
        check += &format!("(assert (= |{name}| {i}))");
    }
    let out = SmtSession::default()
        .run_script(&format!("{check} (check-sat)"))
        .expect("the model reads back");
    assert_eq!(out, ["sat"]);
}
