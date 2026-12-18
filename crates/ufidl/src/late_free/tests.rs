use super::*;
use std::sync::mpsc;
use std::thread::ThreadId;
use std::time::Duration;

/// Reports the thread that drops it.
struct Reporter(mpsc::Sender<ThreadId>);

impl Drop for Reporter {
    fn drop(&mut self) {
        let _ = self.0.send(std::thread::current().id());
    }
}

fn dropping_thread(deadline: Option<Instant>) -> ThreadId {
    let (sender, receiver) = mpsc::channel();
    drop(LateFree::new(Reporter(sender), deadline));
    receiver.recv_timeout(Duration::from_secs(10)).unwrap()
}

#[test]
fn a_value_dropped_before_its_deadline_or_without_one_is_freed_in_place() {
    let here = std::thread::current().id();
    assert_eq!(dropping_thread(None), here);
    let later = Instant::now() + Duration::from_secs(3600);
    assert_eq!(dropping_thread(Some(later)), here);
}

#[test]
fn a_value_dropped_after_its_deadline_is_freed_on_another_thread() {
    let here = std::thread::current().id();
    assert_ne!(dropping_thread(Some(Instant::now())), here);
}

#[test]
fn every_value_dropped_late_is_freed() {
    let (sender, receiver) = mpsc::channel();
    for _ in 0..256 {
        drop(LateFree::new(
            Reporter(sender.clone()),
            Some(Instant::now()),
        ));
    }
    drop(sender);
    let freed = receiver.iter().take(256).count();
    assert_eq!(freed, 256);
}

#[test]
fn the_value_is_reachable_until_drop() {
    let mut owned = LateFree::new(vec![1, 2], None);
    owned.push(3);
    assert_eq!(*owned, [1, 2, 3]);
}
