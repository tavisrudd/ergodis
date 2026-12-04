//! Native transcript for replay through the actual WASM bindings.
#[path = "../tests/lineage_fixture/mod.rs"]
mod lineage_fixture;

use ergodis_runtime::lineage::LineageReadout;
use ergodis_runtime::recursive::{FactReplacement, RecursiveQuery};
use lineage_fixture::{records, run_id};
use serde_json::{json, Value};

fn main() {
    let source: Value =
        serde_json::from_slice(include_bytes!("../../rules/tests/distance.json")).unwrap();
    let mut query = RecursiveQuery::from_json(&serde_json::to_vec(&source).unwrap(), 20).unwrap();
    let initial = query.snapshot();
    let mut steps = Vec::new();
    for (value, stale) in [
        (1, false),
        (1, true),
        (7, false),
        (7, false),
        (u32::MAX, false),
        (7, false),
    ] {
        let request = FactReplacement {
            schema: 1,
            expected_sequence: if stale { 0 } else { query.sequence() },
            expected_source: query.source_id(),
            relation: "edge".into(),
            tuple: vec![0, 1],
            expected_old: query.input("edge", &[0, 1]).unwrap(),
            value,
        };
        let error = query.replace(&request).err().map(|error| error.to_string());
        steps.push(json!({"request":request,"error":error,"snapshot":query.snapshot()}));
    }
    let records = records(15);
    let input = json!({"schema":1,"records":records.iter().map(|r|r.encode()).collect::<Vec<_>>(),"origin":run_id(0).to_string(),"max_updates":20});
    let mut lineage = LineageReadout::from_json(&serde_json::to_vec(&input).unwrap()).unwrap();
    let lineage_initial = lineage.readout();
    let mut lineage_steps = Vec::new();
    for (run, enabled, stale) in [
        (3, true, false),
        (0, false, false),
        (3, false, false),
        (0, true, true),
        (0, true, false),
    ] {
        let request = json!({"schema":1,"expected_sequence":if stale {"0".into()} else {lineage.sequence().to_string()},"expected_catalogue":lineage.catalogue_id(),"run":run_id(run).to_string(),"enabled":enabled});
        let error = lineage
            .set_origin_json(&serde_json::to_vec(&request).unwrap())
            .err()
            .map(|error| error.to_string());
        lineage_steps.push(json!({"request":request,"error":error,"snapshot":lineage.readout()}));
    }
    println!(
        "{}",
        json!({"schema":1,"recursive":{"source":source,"max_updates":20,"initial":initial,"steps":steps},"lineage":{"input":input,"initial":lineage_initial,"steps":lineage_steps}})
    );
}
