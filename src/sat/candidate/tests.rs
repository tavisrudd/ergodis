use super::*;

#[test]
fn transport_never_claims_a_checked_answer() {
    for (candidate, expected) in [
        (Candidate::Miss, "comparison unchecked-candidate MISS 7\n"),
        (
            Candidate::Unsat,
            "comparison unchecked-candidate UNSAT-UNCERTIFIED 7\n",
        ),
        (
            Candidate::Sat(vec![0, 1].into()),
            "comparison unchecked-candidate SAT 7\n01\n",
        ),
    ] {
        let mut output = Vec::new();
        candidate.write(&mut output, 7).unwrap();
        assert_eq!(output, expected.as_bytes());
    }
}

#[test]
fn only_recognition_refusals_become_misses() {
    use crate::sat::StructuredSatError;
    use ergodis_sat::outcome::{Refusal, Resource};
    for error in [
        Refusal::capacity(Resource::WorkspaceBytes, 1).into(),
        Refusal::capacity(Resource::ClauseWidth, 1024).into(),
        StructuredSatError::Encoding,
    ] {
        assert_eq!(Candidate::from_refusal(error).unwrap(), Candidate::Miss);
    }
    assert!(Candidate::from_refusal(StructuredSatError::Format).is_err());
    assert!(Candidate::from_refusal(StructuredSatError::Certificate).is_err());
}
