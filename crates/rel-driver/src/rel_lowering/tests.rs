use super::*;

#[test]
fn decode_rejects_unknown_or_misaligned_ids() {
    let mut readout = Readout {
        relations: Vec::new(),
        values: vec![ValueReadout {
            id: 0,
            kind: VALUE_INT,
            text: "42".into(),
        }],
    };
    assert_eq!(readout.decode(&[0]).unwrap(), vec!["42"]);
    assert_eq!(
        readout.decode(&[0, 7]),
        Err(DecodeError {
            column: 1,
            value: 7,
        })
    );
    readout.values[0].id = 9;
    assert_eq!(
        readout.decode(&[0]),
        Err(DecodeError {
            column: 0,
            value: 0,
        })
    );
}
