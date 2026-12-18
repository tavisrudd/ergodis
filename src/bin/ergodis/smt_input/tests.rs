use super::*;

/// An arrival with `queued` parts read ahead, and its sending side.
fn queued(queued: usize) -> (Arrival, mpsc::SyncSender<std::io::Result<Vec<u8>>>) {
    let (sender, parts) = mpsc::sync_channel(PARTS_AHEAD);
    for _ in 0..queued {
        sender.try_send(Ok(b"(check-sat)".to_vec())).unwrap();
    }
    (Arrival::Parts { parts, late: 0 }, sender)
}

/// The parts of text `arrival` still gives once the time has ended, and
/// whether it ended because the text did. `more` runs after each.
fn after_the_deadline(arrival: &mut Arrival, mut more: impl FnMut()) -> (usize, bool) {
    let past = Some(Instant::now());
    for taken in 0.. {
        match arrival.next(past).unwrap() {
            Part::Text(_) | Part::Last(_) => more(),
            Part::End => return (taken, true),
            Part::Late => return (taken, false),
        }
    }
    unreachable!("the parts end")
}

#[test]
fn text_read_before_the_deadline_is_given_whole() {
    for parts in [0, 1, PARTS_AHEAD] {
        let (mut arrival, sender) = queued(parts);
        drop(sender);
        assert_eq!(after_the_deadline(&mut arrival, || ()), (parts, true));
        // The same parts, while the writer keeps its pipe open.
        let (mut arrival, _sender) = queued(parts);
        assert_eq!(after_the_deadline(&mut arrival, || ()), (parts, false));
    }
}

#[test]
fn a_writer_that_never_stops_is_cut_off() {
    let (mut arrival, sender) = queued(PARTS_AHEAD);
    let refill = || sender.try_send(Ok(b"(check-sat)".to_vec())).unwrap();
    assert_eq!(
        after_the_deadline(&mut arrival, refill),
        (PARTS_AHEAD, false)
    );
}
