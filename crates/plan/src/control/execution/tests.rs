use super::*;

#[test]
fn owner_acknowledges_pending_commands_and_keeps_status_across_refusals() {
    let (sender, receiver) = mpsc::sync_channel(1);
    let control = ExecutionControl {
        sender,
        status: Arc::new(Mutex::new(Status {
            value: json!({"epoch":0,"state":"idle"}),
            pending: false,
        })),
    };
    let commands = ExecutionCommands {
        receiver,
        control: control.clone(),
    };
    assert!(control.submit(json!({"expect_epoch":1})).is_err());
    assert_eq!(
        control
            .submit(json!({"expect_epoch":0,"action":"attach"}))
            .unwrap()["state"],
        "pending"
    );
    assert!(control.submit(json!({"expect_epoch":0})).is_err());
    assert_eq!(
        commands.recv(Some(Duration::from_millis(1))).unwrap()["action"],
        "attach"
    );
    commands
        .publish(json!({"epoch":1,"state":"armed"}), true)
        .unwrap();
    assert_eq!(control.status().unwrap()["owner"]["state"], "armed");
    assert!(commands.try_recv().is_none());
    commands
        .publish(json!({"epoch":1,"state":"terminal"}), false)
        .unwrap();
    assert!(control.submit(json!({"expect_epoch":1})).is_err());
}
