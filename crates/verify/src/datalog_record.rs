//! Verification records for the Datalog certificates: what a checker issues
//! after it has accepted a certificate, and how a stored record is confirmed.
//!
//! A certificate is a producer's claim. Its header binds it to a source — the
//! certificate schema, the source identity and, for a derivation certificate,
//! the declared fact count — and the checker verifies every header field; it
//! names no contract and no checker, because a field the producer writes
//! proves nothing about what checked it. Provenance is issued here instead,
//! by the checker and only after a successful check: a [`VerificationRecord`]
//! naming the door the source was re-admitted through, the identity that
//! re-admission computed, the certificate encoding by schema and digest, and
//! the identities of the contract and checker packages of the build that checked.
//!
//! Only the re-admitting entries issue a record (`derivation::check_recorded`
//! and the three ranked `check_*_recorded` entries): the source reaches them
//! as a wire program or as a prepared encoding and is admitted by the checker
//! itself. The in-process doors that take a caller's `Admitted` issue none,
//! since a record from them would attest a re-admission that did not happen.
//!
//! A record is evidence and never a capability. [`Verified`], which carries
//! the record together with the relations the check established, has no public
//! constructor and cannot be deserialized; a stored `VerificationRecord` is
//! plain data, and the replay entries confirm one by checking again and
//! comparing field for field. A record issued by another build names other
//! contract or checker identities and does not replay; it is checked again,
//! which issues a record of this build.
//!
//! Where records are kept is the caller's decision: beside an encoded source
//! and its certificates, in a tool's output, or in an evidence bundle. Nothing
//! here writes one anywhere.

use crate::derivation::{self, Relations};
use crate::{implementation_identity, ranked, ContentId};
use ergodis_contract::datalog::{
    self, AdmissionRefusal, Admitted, DATALOG_SCHEMA, PREPARED_SCHEMA,
};
use ergodis_contract::derivation::{DerivationCertificate, DERIVATION_SCHEMA};
use ergodis_contract::ranked::{
    RankedCertificate, RankedRunsCertificate, RANKED_ROUND_BLOCKS_SCHEMA, RANKED_RUNS_SCHEMA,
    RANKED_SCHEMA,
};
use ergodis_contract::rule_contract::{Error, Program, MAX_BYTES};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The schema of a [`VerificationRecord`].
pub const RECORD_SCHEMA: &str = "finite-boolean-datalog-verification.v1";

/// A Datalog source in a form a checker re-admits for itself.
#[derive(Clone, Copy, Debug)]
pub enum Source<'a> {
    /// A wire program, admitted by `datalog::admit`; its schema must be
    /// `DATALOG_SCHEMA`.
    Wire(&'a Program),
    /// A prepared source's canonical encoding, admitted by
    /// `datalog::decode_prepared`.
    Prepared(&'a [u8]),
}

impl Source<'_> {
    /// The schema that tags the identity this form's admission computes, and
    /// the value of a record's `source_schema`.
    pub const fn schema(&self) -> &'static str {
        match self {
            Self::Wire(_) => DATALOG_SCHEMA,
            Self::Prepared(_) => PREPARED_SCHEMA,
        }
    }

    /// Admit the source through its own door; a refusal keeps its structured
    /// reason for the checker's rejection.
    pub(crate) fn admit(&self) -> Result<Admitted, AdmissionRefusal> {
        match self {
            Self::Wire(program) => datalog::admit(program),
            Self::Prepared(encoding) => datalog::decode_prepared(encoding),
        }
        .map_err(AdmissionRefusal::from)
    }
}

/// What a checker attests after accepting a Datalog certificate. Portable
/// evidence, never a capability: holding one proves nothing until
/// [`replay_derivation`] or [`replay_ranked`] reproduces it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationRecord {
    /// [`RECORD_SCHEMA`].
    pub schema: String,
    /// The schema of the door the source was re-admitted through,
    /// `DATALOG_SCHEMA` for a wire program or `PREPARED_SCHEMA` for a
    /// prepared encoding.
    pub source_schema: String,
    /// The source identity the checker's own admission computed, which the
    /// certificate's `source_id` equals.
    pub source_id: ContentId,
    /// The schema of the certificate encoding.
    pub certificate_schema: String,
    /// The schema-tagged digest from [`derivation_digest`], [`ranked_digest`],
    /// [`ranked_runs_digest`] or [`round_blocks_digest`].
    pub certificate: ContentId,
    /// `ergodis_contract::implementation_identity()` of the checking build:
    /// the formats and the admission code the checker ran.
    pub contract: ContentId,
    /// `ergodis_verify::implementation_identity()` of the checking build.
    pub checker: ContentId,
}

/// A certificate the checker accepted: the relations it establishes and the
/// record the checker issued for it.
///
/// ```compile_fail
/// let _ = ergodis_verify::datalog_record::Verified { relations: todo!(), record: todo!() };
/// ```
/// ```compile_fail
/// let _: ergodis_verify::datalog_record::Verified = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Clone, Debug)]
pub struct Verified {
    relations: Relations,
    record: VerificationRecord,
}

impl Verified {
    /// The final relations, as the entry's unrecorded counterpart returns them.
    pub fn relations(&self) -> &Relations {
        &self.relations
    }
    /// The record the checker issued.
    pub fn record(&self) -> &VerificationRecord {
        &self.record
    }
    /// The relations and the record, taken apart.
    pub fn into_parts(self) -> (Relations, VerificationRecord) {
        (self.relations, self.record)
    }

    /// Issue the record of a check that succeeded. Callers are the recording
    /// entries only, after the check has returned its relations.
    pub(crate) fn issue(
        source: &Source<'_>,
        source_id: ContentId,
        certificate_schema: &str,
        certificate: ContentId,
        relations: Relations,
    ) -> Self {
        Self {
            relations,
            record: VerificationRecord {
                schema: RECORD_SCHEMA.to_owned(),
                source_schema: source.schema().to_owned(),
                source_id,
                certificate_schema: certificate_schema.to_owned(),
                certificate,
                contract: ergodis_contract::implementation_identity(),
                checker: implementation_identity(),
            },
        }
    }
}

/// `SHA-256(schema ‖ 0x00 ‖ bytes)` over a certificate's canonical JSON, the
/// compact serialization of its decoded form, so two spellings of one
/// certificate have one digest.
fn digest<T: Serialize>(schema: &str, certificate: &T) -> ContentId {
    let mut hash = Sha256::new();
    hash.update(schema.as_bytes());
    hash.update([0u8]);
    // Every field is a string, an integer or a list of them, so the
    // serializer has nothing it can refuse.
    serde_json::to_writer(&mut hash, certificate).expect("a certificate serializes");
    hash.finalize().into()
}

/// The digest a record names a derivation certificate by:
/// `SHA-256(DERIVATION_SCHEMA ‖ 0x00 ‖ canonical JSON)`.
pub fn derivation_digest(certificate: &DerivationCertificate) -> ContentId {
    digest(DERIVATION_SCHEMA, certificate)
}

/// The digest a record names a ranked certificate by:
/// `SHA-256(RANKED_SCHEMA ‖ 0x00 ‖ canonical JSON)`.
pub fn ranked_digest(certificate: &RankedCertificate) -> ContentId {
    digest(RANKED_SCHEMA, certificate)
}

/// The digest a record names a ranked-runs certificate by:
/// `SHA-256(RANKED_RUNS_SCHEMA ‖ 0x00 ‖ canonical JSON)`.
pub fn ranked_runs_digest(certificate: &RankedRunsCertificate) -> ContentId {
    digest(RANKED_RUNS_SCHEMA, certificate)
}

/// The digest a record names canonical ranked round-block bytes by:
/// `SHA-256(RANKED_ROUND_BLOCKS_SCHEMA ‖ 0x00 ‖ bytes)`.
///
/// Callers issue records only after the contract codec has validated the bytes.
pub fn round_blocks_digest(bytes: &[u8]) -> ContentId {
    let mut hash = Sha256::new();
    hash.update(RANKED_ROUND_BLOCKS_SCHEMA.as_bytes());
    hash.update([0u8]);
    hash.update(bytes);
    hash.finalize().into()
}

/// Decode a stored record. Input above `rule_contract::MAX_BYTES` is
/// `Error::Budget`; bytes that are not a record, including a record with a
/// field this schema does not define, are `Error::Source`. A record whose
/// `schema` names another version decodes and is refused by replay.
pub fn decode_verification_record(bytes: &[u8]) -> Result<VerificationRecord, Error> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::Budget);
    }
    serde_json::from_slice(bytes).map_err(|_| Error::Source)
}

/// A field of a [`VerificationRecord`], in declaration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordField {
    Schema,
    SourceSchema,
    SourceId,
    CertificateSchema,
    Certificate,
    Contract,
    Checker,
}

/// Why a stored record did not replay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplayError {
    /// The check itself refused the source or the certificate.
    Rejected(Error),
    /// The check succeeded and the record it issued differs from the stored
    /// one in this field, the first in declaration order. `Contract` or
    /// `Checker` means the stored record was issued by another build.
    Record(RecordField),
}

/// The first field in which `stored` differs from `fresh`.
fn compare(stored: &VerificationRecord, fresh: &VerificationRecord) -> Result<(), RecordField> {
    let fields = [
        (stored.schema == fresh.schema, RecordField::Schema),
        (
            stored.source_schema == fresh.source_schema,
            RecordField::SourceSchema,
        ),
        (stored.source_id == fresh.source_id, RecordField::SourceId),
        (
            stored.certificate_schema == fresh.certificate_schema,
            RecordField::CertificateSchema,
        ),
        (
            stored.certificate == fresh.certificate,
            RecordField::Certificate,
        ),
        (stored.contract == fresh.contract, RecordField::Contract),
        (stored.checker == fresh.checker, RecordField::Checker),
    ];
    match fields.iter().find(|(equal, _)| !equal) {
        Some(&(_, field)) => Err(field),
        None => Ok(()),
    }
}

/// Confirm a stored record of a derivation certificate: check the certificate
/// against the source again and require the record this build issues to be
/// the stored one. A record of another schema is refused before any checking.
pub fn replay_derivation(
    source: Source<'_>,
    certificate: &DerivationCertificate,
    stored: &VerificationRecord,
    direct_limit: u64,
) -> Result<Verified, ReplayError> {
    if stored.schema != RECORD_SCHEMA {
        return Err(ReplayError::Record(RecordField::Schema));
    }
    let fresh = derivation::check_recorded(source, certificate, direct_limit)
        .map_err(|rejection| ReplayError::Rejected(rejection.into()))?;
    compare(stored, &fresh.record).map_err(ReplayError::Record)?;
    Ok(fresh)
}

/// Confirm a stored record of a ranked certificate, as [`replay_derivation`]
/// does for a derivation certificate.
pub fn replay_ranked(
    source: Source<'_>,
    certificate: &RankedCertificate,
    stored: &VerificationRecord,
    direct_limit: u64,
) -> Result<Verified, ReplayError> {
    if stored.schema != RECORD_SCHEMA {
        return Err(ReplayError::Record(RecordField::Schema));
    }
    let fresh = ranked::check_recorded(source, certificate, direct_limit)
        .map_err(|rejection| ReplayError::Rejected(rejection.into()))?;
    compare(stored, &fresh.record).map_err(ReplayError::Record)?;
    Ok(fresh)
}

/// Confirm a stored record of a ranked-runs certificate, checking it again
/// through the source form named by the caller.
pub fn replay_ranked_runs(
    source: Source<'_>,
    certificate: &RankedRunsCertificate,
    stored: &VerificationRecord,
    direct_limit: u64,
) -> Result<Verified, ReplayError> {
    if stored.schema != RECORD_SCHEMA {
        return Err(ReplayError::Record(RecordField::Schema));
    }
    let fresh = ranked::check_runs_recorded(source, certificate, direct_limit)
        .map_err(|rejection| ReplayError::Rejected(rejection.into()))?;
    compare(stored, &fresh.record).map_err(ReplayError::Record)?;
    Ok(fresh)
}

/// Confirm a stored record of canonical ranked round-block bytes, checking
/// them again through the source form named by the caller.
pub fn replay_round_blocks(
    source: Source<'_>,
    bytes: &[u8],
    stored: &VerificationRecord,
    direct_limit: u64,
) -> Result<Verified, ReplayError> {
    if stored.schema != RECORD_SCHEMA {
        return Err(ReplayError::Record(RecordField::Schema));
    }
    let fresh = ranked::check_round_blocks_recorded(source, bytes, direct_limit)
        .map_err(|rejection| ReplayError::Rejected(rejection.into()))?;
    compare(stored, &fresh.record).map_err(ReplayError::Record)?;
    Ok(fresh)
}
