use super::*;
use crate::{
    DecodeLimits, DecoderRegistration, DenseReader, JsonWriter, PayloadReader, PayloadWriter,
    Registry,
};
use std::{cell::RefCell, io};

struct Payload;
impl DensePayload for Payload {
    fn format_id(&self) -> &str {
        "completion-test.le.v1"
    }
    fn source_identity(&self) -> [u8; 32] {
        [0; 32]
    }
    fn encoded_len(&self) -> Result<u64> {
        Ok(4)
    }
    fn encode_body<W: Write + ?Sized>(&self, w: &mut PayloadWriter<'_, W>) -> Result<()> {
        w.u32(7)
    }
}
struct Sink {
    events: Rc<RefCell<Vec<&'static str>>>,
    fail: u8,
}
impl Write for Sink {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.events.borrow_mut().push("write");
        if self.fail == 1 {
            return Ok(0);
        }
        Ok(b.len().min(2))
    }
    fn flush(&mut self) -> io::Result<()> {
        self.events.borrow_mut().push("flush");
        if self.fail == 2 {
            return Err(io::Error::other("flush refused"));
        }
        Ok(())
    }
}
fn decode(
    _: &crate::Header,
    _: DecodeLimits,
    r: &mut PayloadReader<'_>,
    j: &mut JsonWriter<'_>,
) -> Result<()> {
    j.u32(r.u32()?)
}
const DECODERS: [DecoderRegistration<'static>; 1] = [DecoderRegistration {
    format_id: "completion-test.le.v1",
    decode,
    source_decoder: None,
}];

#[test]
fn completion_requires_flush_and_keeps_conversion_after_the_stop_marker() {
    for fail in 0..=2 {
        let events = Rc::new(RefCell::new(vec!["prepare", "start"]));
        let mut window = OutputWindow::new(Sink {
            events: events.clone(),
            fail,
        })
        .unwrap();
        events.borrow_mut().push("solve");
        assert!(require_text_outside_window().is_err());
        let written = window.publish(&Payload);
        if fail != 0 {
            assert!(written.is_err());
            window.sink_mut().fail = 0;
            assert!(matches!(window.publish(&Payload), Err(Error::FailedWrite)));
            assert!(window.finish(|| events.borrow_mut().push("stop")).is_err());
            assert!(!events.borrow().contains(&"stop"));
        } else {
            written.unwrap();
            let closed = window.finish(|| events.borrow_mut().push("stop")).unwrap();
            closed
                .present(|| events.borrow_mut().push("convert"))
                .unwrap();
            let events = events.borrow();
            assert_eq!(&events[events.len() - 3..], &["flush", "stop", "convert"]);
            assert_eq!(closed.publication.payload_bytes, 4);
            drop(events);
            let other = OutputWindow::new(Vec::new()).unwrap();
            let mut converted = false;
            assert!(closed.present(|| converted = true).is_err());
            assert!(!converted);
            drop(other);
            closed.present(|| converted = true).unwrap();
            assert!(converted);
        }
        require_text_outside_window().unwrap();
    }
    let window = OutputWindow::new(Vec::new()).unwrap();
    assert!(window.finish(|| panic!("no stop before output")).is_err());
    require_text_outside_window().unwrap();
    let mut window = OutputWindow::new(Vec::new()).unwrap();
    window.publish(&Payload).unwrap();
    window.sink_mut().clear();
    assert!(window
        .finish(|| panic!("no stop after output mutation"))
        .is_err());
    require_text_outside_window().unwrap();
}

#[test]
fn standard_reader_refuses_json_during_output_and_abandonment_releases_the_guard() {
    let mut bytes = Vec::new();
    crate::write_dense(&mut bytes, &Payload).unwrap();
    let limits = DecodeLimits {
        input_bytes: 1024,
        records: 16,
        nesting: 8,
        json_bytes: 1024,
    };
    let registry = Registry::new(&DECODERS).unwrap();
    let mut output = Vec::new();
    let window = OutputWindow::new(Vec::new()).unwrap();
    assert!(OutputWindow::new(Vec::new()).is_err());
    assert!(matches!(
        DenseReader::new(bytes.as_slice()).decode_json(&registry, limits, None, &mut output),
        Err(Error::Refused(
            "text conversion inside a dense output window"
        ))
    ));
    assert!(output.is_empty());
    drop(window);
    DenseReader::new(bytes.as_slice())
        .decode_json(&registry, limits, None, &mut output)
        .unwrap();
    assert!(!output.is_empty());
}

#[test]
fn publish_into_reuses_a_presized_buffer_and_stops_after_the_flush() {
    let bytes = crate::artifact_bytes(&Payload).unwrap();
    let mut buffer = Vec::with_capacity(bytes as usize);
    buffer.extend_from_slice(b"stale");
    for _ in 0..2 {
        let done = publish_into(&mut buffer, &Payload, || "stopped").unwrap();
        assert_eq!(done.stopped, "stopped");
        assert_eq!(done.publication.total_bytes, bytes);
        assert_eq!(done.publication.format_id, "completion-test.le.v1");
        assert_eq!(done.sink.len() as u64, bytes);
    }
    assert_eq!(buffer.capacity() as u64, bytes);
}
