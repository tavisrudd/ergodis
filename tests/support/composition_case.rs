pub fn rectangular() -> serde_json::Value {
    serde_json::json!({"prime": 3,
        "inner": {"rows":1,"cols":2,"entries":[
            {"label":{"rows":1,"cols":2,"data":[1,2]},"cost":4}]},
        "outer_blocks":[{"rows":2,"cols":1,"data":[1,2]}],
        "target":{"rows":2,"cols":2,"data":[1,2,2,1]}})
}

pub fn rectangular_target() -> serde_json::Value {
    let mut input = rectangular();
    input["target_inner"] = input["inner"].clone();
    input["target_inner"]["entries"][0]["cost"] = serde_json::json!(7);
    input["target_block"] = serde_json::json!(0);
    input
}
