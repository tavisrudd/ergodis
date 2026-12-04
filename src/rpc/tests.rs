use std::io::Cursor;

use super::*;

#[test]
fn bounded_reader_drains_an_oversized_frame_and_recovers() {
    let mut input = Cursor::new(b"short\n123456\nnext\n");
    let mut line = Vec::new();
    assert_eq!(
        read_bounded_line(&mut input, &mut line, 6).unwrap(),
        Frame::Line
    );
    assert_eq!(&line, b"short\n");
    assert_eq!(
        read_bounded_line(&mut input, &mut line, 6).unwrap(),
        Frame::TooLarge
    );
    assert_eq!(
        read_bounded_line(&mut input, &mut line, 6).unwrap(),
        Frame::Line
    );
    assert_eq!(&line, b"next\n");
    assert_eq!(
        read_bounded_line(&mut input, &mut line, 6).unwrap(),
        Frame::Eof
    );
}
