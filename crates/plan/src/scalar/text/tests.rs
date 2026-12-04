use super::*;

#[test]
fn left_associative_expression_obeys_the_depth_bound() {
    let text = std::iter::repeat_n("1", 40).collect::<Vec<_>>().join(" + ");
    assert!(matches!(
        parse_plan_expression(&text),
        Err(ScalarError::Invalid(_))
    ));
}

#[test]
fn unparenthesised_left_associative_chain_has_exact_depth_boundary() {
    let accepted = std::iter::repeat_n("1", 32).collect::<Vec<_>>().join(" + ");
    let expression = parse_plan_expression(&accepted).unwrap();
    validate_expression_depth(&expression, 1).unwrap();
    assert!(validate_expression_depth(&expression, 2).is_err());
    let refused = format!("{accepted} + 1");
    assert!(matches!(
        parse_plan_expression(&refused),
        Err(ScalarError::Invalid(_))
    ));
}

#[test]
fn formatted_nested_calls_can_be_parsed() {
    let mut expression = PlanExpr::Const { value: 1 };
    for _ in 0..20 {
        expression = PlanExpr::Abs {
            arg: Box::new(expression),
        };
    }
    let text = format_plan_expression(&expression).unwrap();
    let reparsed = parse_plan_expression(&text).expect("formatter output must round trip");
    assert_eq!(
        serde_json::to_value(expression).unwrap(),
        serde_json::to_value(reparsed).unwrap()
    );
}

#[test]
fn canonical_expression_depth_boundary_round_trips() {
    let parents: [fn(PlanExpr) -> PlanExpr; 6] = [
        |arg| PlanExpr::Abs { arg: Box::new(arg) },
        |arg| PlanExpr::Not { arg: Box::new(arg) },
        |left| PlanExpr::Add {
            left: Box::new(left),
            right: Box::new(PlanExpr::Const { value: 1 }),
        },
        |right| PlanExpr::Add {
            left: Box::new(PlanExpr::Const { value: 1 }),
            right: Box::new(right),
        },
        |left| PlanExpr::Min {
            left: Box::new(left),
            right: Box::new(PlanExpr::Const { value: 1 }),
        },
        |condition| PlanExpr::Select {
            condition: Box::new(condition),
            then_value: Box::new(PlanExpr::Const { value: 1 }),
            else_value: Box::new(PlanExpr::Const { value: 0 }),
        },
    ];
    for parent in parents {
        let mut expression = PlanExpr::Const { value: 1 };
        for _ in 1..MAX_PLAN_TEXT_DEPTH {
            expression = parent(expression);
        }
        let canonical = format_plan_expression(&expression).unwrap();
        let reparsed = parse_plan_expression(&canonical).unwrap();
        assert_eq!(
            serde_json::to_value(&expression).unwrap(),
            serde_json::to_value(&reparsed).unwrap()
        );
        assert_eq!(format_plan_expression(&reparsed).unwrap(), canonical);
        assert!(matches!(
            format_plan_expression(&parent(expression)),
            Err(ScalarError::Invalid(_))
        ));
    }
    let too_deep = format!(
        "{}1{}",
        "abs(".repeat(MAX_PLAN_TEXT_DEPTH),
        ")".repeat(MAX_PLAN_TEXT_DEPTH)
    );
    assert!(matches!(
        parse_plan_expression(&too_deep),
        Err(ScalarError::Invalid(_))
    ));
}

#[test]
fn grouping_parentheses_do_not_add_expression_depth() {
    let pairs = (MAX_PLAN_TEXT_TOKENS - 1) / 2;
    let source = format!("{}1{}", "(".repeat(pairs), ")".repeat(pairs));
    let expr = parse_plan_expression(&source).unwrap();
    assert_eq!(format_plan_expression(&expr).unwrap(), "1");
}

const TEXT: &str = r#"
plan "rigid-order" {
  role ordering;
  output score;
  scope root.kind 0x0000000000000005;
  expr select((rigid == 1) && !(debt > 3), max(score * 4, abs(slack)), -7);
}
"#;

#[test]
fn text_round_trip_is_canonical_and_lowering_stable() {
    let parsed = parse_expression_plan(TEXT).unwrap();
    let formatted = format_expression_plan(&parsed).unwrap();
    let reparsed = parse_expression_plan(&formatted).unwrap();
    assert_eq!(
        serde_json::to_value(&parsed).unwrap(),
        serde_json::to_value(&reparsed).unwrap()
    );
    assert_eq!(
        serde_json::to_vec(&parsed.clone().lower().unwrap()).unwrap(),
        serde_json::to_vec(&reparsed.lower().unwrap()).unwrap()
    );
    assert_eq!(format_expression_plan(&parsed).unwrap(), formatted);
}

#[test]
fn number_theoretic_functions_round_trip_through_text() {
    let source = r#"
plan arithmetic {
  role diagnostic;
  output predicate;
  expr legendre(mod(eisenstein_norm(x, y), 7), 7) == parity(gcd(x, y));
}
"#;
    let parsed = parse_expression_plan(source).unwrap();
    let formatted = format_expression_plan(&parsed).unwrap();
    let reparsed = parse_expression_plan(&formatted).unwrap();
    assert_eq!(
        serde_json::to_value(parsed).unwrap(),
        serde_json::to_value(reparsed).unwrap()
    );
}

#[test]
fn text_and_json_lower_to_identical_bytecode() {
    let text = parse_expression_plan(TEXT).unwrap();
    let decoded: ExpressionPlanSpec =
        serde_json::from_str(&serde_json::to_string(&text).unwrap()).unwrap();
    assert_eq!(
        serde_json::to_vec(&text.lower().unwrap()).unwrap(),
        serde_json::to_vec(&decoded.lower().unwrap()).unwrap()
    );
}

#[test]
fn malformed_unbounded_and_duplicate_documents_fail_closed() {
    assert!(parse_expression_plan("plan x { role diagnostic; }").is_err());
    assert!(parse_expression_plan(
        "plan x { role diagnostic; role ordering; output predicate; expr a == 1; }"
    )
    .is_err());
    assert!(parse_expression_plan(
        "plan x { role diagnostic; output predicate; expr unknown(a); }"
    )
    .is_err());
    assert!(parse_expression_plan(&"x".repeat(MAX_PLAN_TEXT_BYTES + 1)).is_err());
}

#[test]
fn integer_edges_and_quoted_fields_round_trip() {
    let text = r#"plan edge { role diagnostic; output score; expr min("field-name", -9223372036854775808); }"#;
    let parsed = parse_expression_plan(text).unwrap();
    let formatted = format_expression_plan(&parsed).unwrap();
    assert_eq!(
        serde_json::to_value(parsed).unwrap(),
        serde_json::to_value(parse_expression_plan(&formatted).unwrap()).unwrap()
    );
}

#[test]
fn shared_lexer_and_expression_fragments_preserve_scalar_semantics() {
    let source = r#"select((rigid == 1) && !(debt > 3), "field-name", -7)"#;
    let tokens = lex_plan_text(source).unwrap();
    assert!(tokens
        .iter()
        .any(|token| token.kind == PlanTextTokenKind::And));
    let parsed = parse_plan_expression(source).unwrap();
    let formatted = format_plan_expression(&parsed).unwrap();
    let reparsed = parse_plan_expression(&formatted).unwrap();
    assert_eq!(
        serde_json::to_value(parsed).unwrap(),
        serde_json::to_value(reparsed).unwrap()
    );
    assert_eq!(format_plan_name("field-name").unwrap(), r#""field-name""#);
    assert_eq!(parse_plan_u64_literal("0xffff_0000").unwrap(), 0xffff_0000);
    assert_eq!(parse_plan_i64_literal("-0x8000").unwrap(), -0x8000);
    let arguments = lex_plan_text("affine(rank=2, metric=max_overlap)").unwrap();
    assert_eq!(
        arguments
            .iter()
            .filter(|token| token.kind == PlanTextTokenKind::Assign)
            .count(),
        2
    );
}
