use super::*;
use ergodis_sat::cnf::Cnf;
#[test]
fn raw_renaming_preserves_widths_tautologies_and_empty_clauses() {
    let source = b"p cnf 3 3\n1 1 2 0\n3 -3 0\n0\n";
    let presentation = Presentation::new(3, 3, 0, || 0);
    assert_eq!(
        (
            presentation.literal(1),
            presentation.literal(2),
            presentation.literal(3)
        ),
        (3, -2, 1)
    );
    let renamed = presentation.encode_source(source).unwrap();
    let mut raw_widths = Vec::new();
    let cnf = Cnf::parse_with(&renamed, ergodis_sat::cnf::SOURCE_CAP, |width, _| {
        raw_widths.push(width);
        Ok::<_, ergodis_sat::outcome::ParseError>(())
    })
    .unwrap();
    let ordinals = [0, 1, 2].map(|i| presentation.ordinal(i) as usize);
    assert_eq!(ordinals.map(|i| raw_widths[i]), [3, 2, 0]);
    let clauses: Vec<_> = cnf.view().clauses().collect();
    assert_eq!(
        ordinals.map(|i| clauses[i]),
        [Some(&[-2, 3][..]), None, Some(&[])]
    );
    assert_eq!(cnf.stats().shortened, 1);
}
