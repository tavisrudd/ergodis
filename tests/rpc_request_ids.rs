use ergodis::rpc::{serve_jsonl, RpcLimits};
use std::io::Cursor;

#[test]
fn explicit_null_request_id_receives_a_response() {
    let request = b"{\"jsonrpc\":\"2.0\",\"id\":null,\"method\":\"rpc.discover\"}\n";
    let mut output = Vec::new();
    serve_jsonl(Cursor::new(request), &mut output, RpcLimits::default()).unwrap();
    assert!(
        !output.is_empty(),
        "an explicit null ID is a request, not an omitted notification ID"
    );
}

#[test]
fn structured_request_id_is_refused() {
    let request = b"{\"jsonrpc\":\"2.0\",\"id\":[],\"method\":\"rpc.discover\"}\n";
    let mut output = Vec::new();
    serve_jsonl(Cursor::new(request), &mut output, RpcLimits::default()).unwrap();
    let response: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(
        response["error"]["code"], -32600,
        "array IDs are not valid JSON-RPC request IDs"
    );
}

fn exchange(request: serde_json::Value) -> serde_json::Value {
    let mut source = serde_json::to_vec(&request).unwrap();
    source.push(b'\n');
    let mut output = Vec::new();
    serve_jsonl(Cursor::new(source), &mut output, RpcLimits::default()).unwrap();
    serde_json::from_slice(&output).unwrap()
}

#[test]
fn valid_id_values_are_echoed_on_success_and_error() {
    for id in [
        serde_json::Value::Null,
        serde_json::json!("client"),
        serde_json::json!(0),
        serde_json::json!(-3),
        serde_json::json!(1.5),
    ] {
        let response =
            exchange(serde_json::json!({"jsonrpc":"2.0", "id":id, "method":"rpc.discover"}));
        assert_eq!(response["jsonrpc"], "2.0");
        assert_eq!(response["id"], id);
        assert!(response.get("result").is_some());
        assert!(response.get("error").is_none());
        let response =
            exchange(serde_json::json!({"jsonrpc":"2.0", "id":id, "method":"unknown.method"}));
        assert_eq!(response["id"], id);
        assert_eq!(response["error"]["code"], -32601);
    }
}

#[test]
fn invalid_id_types_refuse_before_method_dispatch() {
    for id in [
        serde_json::json!([]),
        serde_json::json!({}),
        serde_json::json!(true),
        serde_json::json!(false),
    ] {
        let response =
            exchange(serde_json::json!({"jsonrpc":"2.0", "id":id, "method":"unknown.method"}));
        assert_eq!(response["error"]["code"], -32600);
        assert_eq!(response["id"], serde_json::Value::Null);
        assert!(response.get("result").is_none());
    }
}

#[test]
fn omitted_id_stays_a_notification_and_the_stream_continues() {
    let request = b"{\"jsonrpc\":\"2.0\",\"method\":\"rpc.discover\"}\n{\"jsonrpc\":\"2.0\",\"id\":null,\"method\":\"rpc.discover\"}\n";
    let mut output = Vec::new();
    serve_jsonl(Cursor::new(request), &mut output, RpcLimits::default()).unwrap();
    let responses = std::str::from_utf8(&output)
        .unwrap()
        .lines()
        .collect::<Vec<_>>();
    assert_eq!(responses.len(), 1);
    let response: serde_json::Value = serde_json::from_str(responses[0]).unwrap();
    assert_eq!(response["id"], serde_json::Value::Null);
    assert!(response.get("result").is_some());
}
