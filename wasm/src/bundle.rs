use ergodis_runtime::bundle_workflow;
use ergodis_runtime::run_bundle::{Bundle, BundleEntry, BundleLimits};
use ergodis_runtime::run_record::{ContentId, ContentRef, RecordPayload};
use serde_json::json;

const MAX_CONTENT_IDS: usize = 32;
const MAX_CONTENT_IDS_JSON_BYTES: usize = 4_096;
const MAX_CONTENT_MANY_BYTES: usize = 16 << 20;

fn hex(id: &ContentId) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for byte in id.as_bytes() {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    out
}

pub(crate) fn inspect(input: &[u8]) -> Result<String, String> {
    let bundle = Bundle::parse(input, BundleLimits::default()).map_err(|e| e.to_string())?;
    let manifest = bundle.manifest();
    let missing = bundle.missing_dependencies();
    let records: Vec<_> = bundle.records().map(|(id, record)| {
        let (kind, fork, source_state) = match record.payload() {
            RecordPayload::Start { source_state, .. } => ("Start", None, source_state),
            RecordPayload::Update { source_state, .. } => ("Update", None, source_state),
            RecordPayload::Fork { parent_run, parent_boundary, parent_sequence, source_state, .. } =>
                ("Fork", Some(json!({"run_id": parent_run.to_string(),
                    "record_id": hex(parent_boundary), "sequence": parent_sequence.to_string()})),
                    source_state),
        };
        json!({"record_id": hex(id), "run_id": record.run_id().to_string(),
            "sequence": record.sequence().to_string(), "spec_id": hex(&record.spec()),
            "declared_mode": bundle.spec(record.spec()).map(|s| format!("{:?}", s.mode())),
            "source_state": {"id": hex(&source_state.id()), "format": source_state.format(),
                "included": bundle.content(source_state).is_some()},
            "evidence": bundle_workflow::evidence_refs(record).map(|r| json!({
                "id": hex(&r.id()), "format": r.format(), "included": bundle.content(r).is_some(),
                "supported": r.format() == bundle_workflow::SNAPSHOT_FORMAT
            })).collect::<Vec<_>>(),
            "kind": kind, "predecessor": record.predecessor().as_ref().map(hex), "fork_parent": fork})
    }).collect();
    let reference = |r: &ContentRef| json!({"id": hex(&r.id()), "format": r.format(), "included": bundle.content(r).is_some()});
    serde_json::to_string(&json!({
        "manifest": {"specs": manifest.specs, "records": manifest.records, "blobs": manifest.blobs},
        "records": records,
        "specifications": bundle.entries().filter_map(|entry| match entry {
            BundleEntry::Spec(spec) => Some(json!({"id": hex(&spec.id()), "mode": format!("{:?}", spec.mode()),
                "model": reference(spec.model()), "query": reference(spec.query()),
                "representation": reference(spec.representation()), "semantics": reference(spec.semantics()),
                "packages": spec.packages().iter().map(&reference).collect::<Vec<_>>()
            })),
            _ => None,
        }).collect::<Vec<_>>(),
        "missing": {
            "specs": missing.specs.iter().map(hex).collect::<Vec<_>>(),
            "parents": missing.parents.iter().map(hex).collect::<Vec<_>>(),
            "content": missing.content.iter().map(|r| json!({"id": hex(&r.id()),
                "kind": format!("{:?}", r.kind()), "format": r.format()})).collect::<Vec<_>>()
        },
        "mathematics": "Not checked", "publisher": "Not authenticated"
    }))
    .map_err(|e| e.to_string())
}

fn content_id(value: &str) -> Result<ContentId, String> {
    if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Expected a 64-digit content identity".into());
    }
    let mut bytes = [0; 32];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte =
            u8::from_str_radix(&value[index * 2..index * 2 + 2], 16).map_err(|e| e.to_string())?;
    }
    Ok(ContentId::from_bytes(bytes))
}

pub(crate) fn verify(input: &[u8], record: &str, evidence: &str) -> Result<String, String> {
    let report = bundle_workflow::verify(input, content_id(record)?, content_id(evidence)?)?;
    serde_json::to_string(&report).map_err(|e| e.to_string())
}

pub(crate) fn fork(
    input: &[u8],
    parent: &str,
    run_id: &str,
    spec: &str,
    mode: &str,
) -> Result<Vec<u8>, String> {
    let mode = match mode {
        "ProofGenerating" => ergodis::admission::SearchMode::ProofGenerating,
        "Heuristic" => ergodis::admission::SearchMode::Heuristic,
        _ => return Err("Unsupported search mode".into()),
    };
    bundle_workflow::fork(
        input,
        content_id(parent)?,
        run_id
            .parse()
            .map_err(|e: ergodis_runtime::run_record::Error| e.to_string())?,
        content_id(spec)?,
        mode,
    )
}

pub(crate) fn content(input: &[u8], id: &str) -> Result<Vec<u8>, String> {
    let id = content_id(id)?;
    let bundle = Bundle::parse(input, BundleLimits::default()).map_err(|e| e.to_string())?;
    for entry in bundle.entries() {
        if let BundleEntry::Blob(reference, bytes) = entry {
            if reference.id() == id {
                return Ok(bytes.to_vec());
            }
        }
    }
    Err("Selected content is not included".into())
}

pub(crate) fn contents(input: &[u8], ids_json: &str) -> Result<Vec<u8>, String> {
    if ids_json.len() > MAX_CONTENT_IDS_JSON_BYTES {
        return Err("Content identity list exceeds 4096 bytes".into());
    }
    let ids: Vec<String> = serde_json::from_str(ids_json).map_err(|e| e.to_string())?;
    if ids.is_empty() || ids.len() > MAX_CONTENT_IDS {
        return Err("Content identity count must be between 1 and 32".into());
    }
    let ids = ids
        .iter()
        .map(|id| content_id(id))
        .collect::<Result<Vec<_>, _>>()?;

    // Resolve and size every item before allocating or copying the response.
    let bundle = Bundle::parse(input, BundleLimits::default()).map_err(|e| e.to_string())?;
    let mut payloads = Vec::with_capacity(ids.len());
    let mut total = 4usize;
    for id in &ids {
        let bytes = bundle
            .entries()
            .find_map(|entry| match entry {
                BundleEntry::Blob(reference, bytes) if reference.id() == *id => Some(bytes),
                _ => None,
            })
            .ok_or_else(|| "Selected content is not included".to_owned())?;
        total = total
            .checked_add(4)
            .and_then(|total| total.checked_add(bytes.len()))
            .filter(|&total| total <= MAX_CONTENT_MANY_BYTES)
            .ok_or_else(|| "Combined content exceeds the 16 MiB response limit".to_owned())?;
        payloads.push(bytes);
    }

    let mut output = Vec::with_capacity(total);
    output.extend_from_slice(&(payloads.len() as u32).to_le_bytes());
    for bytes in payloads {
        output.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        output.extend_from_slice(bytes);
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ergodis::admission::SearchMode;
    use ergodis_runtime::run_record::{ReferenceKind, RunId, RunRecord, RunSpec};

    fn reference(kind: ReferenceKind, format: &str, bytes: &[u8]) -> ContentRef {
        ContentRef::new(kind, format, bytes).unwrap()
    }

    fn run_id(seed: u8) -> RunId {
        format!("00000000-0000-7{seed:03x}-8{seed:03x}-000000000000")
            .parse()
            .unwrap()
    }

    #[test]
    fn empty_inspection_and_invalid_input() {
        let bytes = Bundle::encode(&[], BundleLimits::default()).unwrap();
        let view: serde_json::Value = serde_json::from_str(&inspect(&bytes).unwrap()).unwrap();
        assert_eq!(view["manifest"]["records"], 0);
        assert_eq!(view["mathematics"], "Not checked");
        assert!(inspect(b"bad").is_err());
        assert!(inspect(&vec![0; (16 << 20) + 1]).is_err());
    }

    #[test]
    fn inspection_exposes_source_state_for_every_record_kind() {
        let model = reference(ReferenceKind::Model, "model.v1", b"model");
        let query = reference(ReferenceKind::Query, "query.v1", b"query");
        let representation = reference(ReferenceKind::Representation, "repr.v1", b"repr");
        let semantics = reference(ReferenceKind::Semantics, "semantics.v1", b"semantics");
        let source_start = reference(ReferenceKind::SourceState, "source.v1", b"start");
        let source_update = reference(ReferenceKind::SourceState, "source.v1", b"update");
        let source_fork = reference(ReferenceKind::SourceState, "source.v1", b"fork");
        let source_missing = reference(ReferenceKind::SourceState, "source.v1", b"missing");
        let event = reference(ReferenceKind::Event, "event.v1", b"event");
        let spec = RunSpec::new(
            SearchMode::Heuristic,
            model.clone(),
            query.clone(),
            representation.clone(),
            semantics.clone(),
            vec![],
        )
        .unwrap();
        let start = RunRecord::start(run_id(1), &spec, source_start.clone(), None, vec![]).unwrap();
        let update =
            RunRecord::update(&start, source_update.clone(), event.clone(), None, vec![]).unwrap();
        let fork =
            RunRecord::fork(run_id(2), &update, &spec, source_fork.clone(), None, vec![]).unwrap();
        let missing =
            RunRecord::start(run_id(3), &spec, source_missing.clone(), None, vec![]).unwrap();
        let sources = [
            (&source_start, b"start".as_slice()),
            (&source_update, b"update".as_slice()),
            (&source_fork, b"fork".as_slice()),
        ];
        let mut entries = vec![
            BundleEntry::Spec(&spec),
            BundleEntry::Record(&start),
            BundleEntry::Record(&update),
            BundleEntry::Record(&fork),
            BundleEntry::Record(&missing),
        ];
        for reference in [&model, &query, &representation, &semantics] {
            let bytes = match reference.kind() {
                ReferenceKind::Model => b"model".as_slice(),
                ReferenceKind::Query => b"query".as_slice(),
                ReferenceKind::Representation => b"repr".as_slice(),
                ReferenceKind::Semantics => b"semantics".as_slice(),
                _ => unreachable!(),
            };
            entries.push(BundleEntry::Blob(reference, bytes));
        }
        for (reference, bytes) in sources {
            entries.push(BundleEntry::Blob(reference, bytes));
        }
        entries.push(BundleEntry::Blob(&event, b"event"));

        let bytes = Bundle::encode(&entries, BundleLimits::default()).unwrap();
        let view: serde_json::Value = serde_json::from_str(&inspect(&bytes).unwrap()).unwrap();
        let records = view["records"].as_array().unwrap();
        assert_eq!(records.len(), 4);
        for (record, expected, value) in [
            (&start, &source_start, "start"),
            (&update, &source_update, "update"),
            (&fork, &source_fork, "fork"),
        ] {
            let row = records
                .iter()
                .find(|row| row["record_id"] == hex(&record.id()))
                .unwrap();
            assert_eq!(row["source_state"]["id"], hex(&expected.id()));
            assert_eq!(row["source_state"]["format"], "source.v1");
            assert_eq!(row["source_state"]["included"], true);
            assert_eq!(bundle_content(&bytes, &expected.id()), value.as_bytes());
        }
        let row = records
            .iter()
            .find(|row| row["record_id"] == hex(&missing.id()))
            .unwrap();
        assert_eq!(row["source_state"]["id"], hex(&source_missing.id()));
        assert_eq!(row["source_state"]["format"], "source.v1");
        assert_eq!(row["source_state"]["included"], false);
    }

    fn bundle_content(bytes: &[u8], id: &ContentId) -> Vec<u8> {
        super::content(bytes, &hex(id)).unwrap()
    }

    #[test]
    fn bundled_content_read_preserves_order_and_charges_duplicates() {
        let first = reference(ReferenceKind::Model, "model.v1", b"first");
        let second = reference(ReferenceKind::Query, "query.v1", b"second");
        let bundle = Bundle::encode(
            &[
                BundleEntry::Blob(&first, b"first"),
                BundleEntry::Blob(&second, b"second"),
            ],
            BundleLimits::default(),
        )
        .unwrap();
        let packed = contents(
            &bundle,
            &format!("[\"{}\",\"{}\"]", hex(&second.id()), hex(&first.id())),
        )
        .unwrap();
        let mut cursor = 0;
        let read_u32 = |bytes: &[u8], cursor: &mut usize| {
            let value = u32::from_le_bytes(bytes[*cursor..*cursor + 4].try_into().unwrap());
            *cursor += 4;
            value as usize
        };
        assert_eq!(read_u32(&packed, &mut cursor), 2);
        for expected in [b"second".as_slice(), b"first".as_slice()] {
            let length = read_u32(&packed, &mut cursor);
            assert_eq!(&packed[cursor..cursor + length], expected);
            cursor += length;
        }
        assert_eq!(cursor, packed.len());

        let duplicate = contents(
            &bundle,
            &format!("[\"{}\",\"{}\"]", hex(&first.id()), hex(&first.id())),
        )
        .unwrap();
        let mut cursor = 0;
        assert_eq!(read_u32(&duplicate, &mut cursor), 2);
        for _ in 0..2 {
            let length = read_u32(&duplicate, &mut cursor);
            assert_eq!(&duplicate[cursor..cursor + length], b"first");
            cursor += length;
        }
        assert_eq!(cursor, duplicate.len());
    }

    #[test]
    fn bundled_content_read_rejects_invalid_or_missing_ids_and_bounds() {
        let first = reference(ReferenceKind::Model, "model.v1", b"first");
        let bundle = Bundle::encode(
            &[BundleEntry::Blob(&first, b"first")],
            BundleLimits::default(),
        )
        .unwrap();
        assert!(contents(&bundle, "[]")
            .unwrap_err()
            .contains("between 1 and 32"));
        assert!(contents(&bundle, &format!("[\"{}\"]", "x".repeat(64))).is_err());
        assert!(contents(&bundle, &format!("[\"{}\"]", "f".repeat(64)))
            .unwrap_err()
            .contains("not included"));
        assert!(contents(
            &bundle,
            &format!("[\"{}\",\"{}\"]", hex(&first.id()), "f".repeat(64))
        )
        .unwrap_err()
        .contains("not included"));
        assert!(contents(
            &bundle,
            &format!(
                "[{}]",
                vec![format!("\"{}\"", hex(&first.id())); 33].join(",")
            )
        )
        .unwrap_err()
        .contains("between 1 and 32"));
        assert!(contents(
            &bundle,
            &format!(" {}", " ".repeat(MAX_CONTENT_IDS_JSON_BYTES))
        )
        .unwrap_err()
        .contains("4096 bytes"));

        let large = vec![7; 4 * 1024 * 1024];
        let large_ref = reference(ReferenceKind::Model, "large.v1", &large);
        let large_bundle = Bundle::encode(
            &[BundleEntry::Blob(&large_ref, &large)],
            BundleLimits::default(),
        )
        .unwrap();
        let repeated = format!(
            "[{}]",
            vec![format!("\"{}\"", hex(&large_ref.id())); 4].join(",")
        );
        assert!(contents(&large_bundle, &repeated)
            .unwrap_err()
            .contains("16 MiB response limit"));

        let boundary_bytes = vec![9; (4 * 1024 * 1024) - 5];
        let boundary_ref = reference(ReferenceKind::Model, "boundary.v1", &boundary_bytes);
        let boundary_bundle = Bundle::encode(
            &[BundleEntry::Blob(&boundary_ref, &boundary_bytes)],
            BundleLimits::default(),
        )
        .unwrap();
        let boundary_ids = format!(
            "[{}]",
            vec![format!("\"{}\"", hex(&boundary_ref.id())); 4].join(",")
        );
        assert_eq!(
            contents(&boundary_bundle, &boundary_ids).unwrap().len(),
            MAX_CONTENT_MANY_BYTES
        );
    }
}
