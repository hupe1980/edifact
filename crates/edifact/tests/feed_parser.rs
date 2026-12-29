//! The feed parser: the slice parser's answer for every split, bounded memory
//! on endless input, nothing after an error.

#[path = "common/parity.rs"]
mod parity;

use edifact::{EdifactError, FeedParser, ReaderConfig};
use parity::{feed_result, slice_result};

fn fixtures() -> Vec<Vec<u8>> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut inputs: Vec<Vec<u8>> = std::fs::read_dir(dir)
        .expect("fixtures")
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            (path.extension()? == "edi").then(|| std::fs::read(path).expect("fixture"))
        })
        .collect();
    #[cfg(feature = "faults")]
    inputs.extend(
        edifact::faults::CASES
            .iter()
            .map(|case| case.bytes.to_vec()),
    );
    inputs
}

#[test]
fn every_input_split_at_every_byte_parses_as_a_whole() {
    let inputs = fixtures();
    assert!(inputs.len() > 10);
    for input in &inputs {
        let whole = slice_result(input, ReaderConfig::default());
        for at in 0..=input.len() {
            let (head, tail) = input.split_at(at);
            assert_eq!(
                feed_result(input, ReaderConfig::default(), [head, tail].into_iter()),
                whole,
                "split at {at} of {:?}",
                String::from_utf8_lossy(input)
            );
        }
        for chunk in [1, 5, 64, 4096] {
            assert_eq!(
                feed_result(input, ReaderConfig::default(), input.chunks(chunk)),
                whole
            );
        }
    }
}

#[test]
fn a_segment_is_handed_out_as_soon_as_its_terminator_arrives() {
    let mut parser = FeedParser::new();
    assert_eq!(
        parser
            .feed(b"UNA:+.? 'UNB+UNOC:3+S+R+260101:0900+IC1")
            .count(),
        0
    );
    let tags: Vec<_> = parser
        .feed(b"'UNH+1+ORDERS:D:96A:UN'BGM+2")
        .map(|s| s.expect("segment").tag)
        .collect();
    assert_eq!(tags, ["UNB", "UNH"]);
    assert_eq!(parser.buffered(), b"BGM+2".len());
    // A release character as the last byte: the terminator after it is data.
    assert_eq!(parser.feed(b"20?").count(), 0);
    assert_eq!(
        parser
            .feed(b"''")
            .map(|s| s.expect("BGM").tag)
            .collect::<Vec<_>>(),
        ["BGM"]
    );
    assert_eq!(parser.finish().count(), 0);
}

#[test]
fn segments_not_taken_stay_queued() {
    let mut parser = FeedParser::new();
    let _queued = parser.feed(b"BGM+1'BGM+2'BGM+3'");
    let values: Vec<_> = parser.finish().map(|s| s.expect("segment").tag).collect();
    assert_eq!(values.len(), 3);
}

#[test]
fn nothing_follows_an_error_whatever_is_fed() {
    let mut parser = FeedParser::new();
    let items: Vec<_> = parser.feed(b"BGM+1'bGM+2'BGM+3'").collect();
    assert!(matches!(
        items.as_slice(),
        [Ok(_), Err(EdifactError::InvalidSegmentTag { .. })]
    ));
    assert!(parser.is_finished());
    assert_eq!(parser.feed(b"BGM+4'").count(), 0);
    assert_eq!(parser.finish().count(), 0);
}

#[test]
fn an_input_that_ends_inside_a_segment_is_e001_at_finish() {
    let mut parser = FeedParser::new();
    assert_eq!(parser.feed(b"BGM+220'DTM+137").count(), 1);
    let items: Vec<_> = parser.finish().collect();
    assert!(
        matches!(
            items.as_slice(),
            [Err(EdifactError::UnexpectedEof { offset: 15 })]
        ),
        "{items:?}"
    );
}

#[test]
fn endless_whitespace_is_not_kept_and_stops_at_the_byte_budget() {
    let max = ReaderConfig::default()
        .max_input_bytes
        .expect("a default byte budget");
    let mut parser = FeedParser::new();
    let chunk = vec![b' '; 64 * 1024];
    let mut error = None;
    for _ in 0..=(max / chunk.len() as u64) {
        if let Some(item) = parser.feed(&chunk).next() {
            error = Some(item.expect_err("whitespace is no segment"));
            break;
        }
        assert_eq!(parser.buffered(), 0);
    }
    let expected = usize::try_from(max).expect("fits");
    assert_eq!(
        error.map(|e| (e.stable_code(), e.offset())),
        Some(("E036", Some(expected)))
    );
}

#[test]
fn endless_whitespace_after_una_is_not_kept() {
    let mut parser = FeedParser::new();
    assert_eq!(parser.feed(b"UNA:+.? '").count(), 0);
    for _ in 0..100 {
        assert_eq!(parser.feed(&[b'\n'; 1024]).count(), 0);
        assert_eq!(parser.buffered(), 0);
    }
}

#[test]
fn an_endless_segment_is_e020_once_the_limit_is_passed() {
    let max = ReaderConfig::default().max_segment_bytes;
    let mut parser = FeedParser::new();
    assert_eq!(parser.feed(b"BGM+").count(), 0);
    let chunk = [b'A'; 1024];
    let mut fed = 4;
    loop {
        let item = parser.feed(&chunk).next();
        fed += chunk.len();
        assert!(parser.buffered() <= max + 1 + chunk.len());
        if let Some(item) = item {
            let error = item.expect_err("no terminator");
            assert_eq!((error.stable_code(), error.offset()), ("E020", Some(0)));
            assert!(fed > max, "reported after {fed} bytes");
            break;
        }
        assert!(fed <= max + 1, "no error after {fed} bytes");
    }
}

#[test]
fn count_limits_apply() {
    let mut parser = FeedParser::with_config(ReaderConfig::default().max_segments(2));
    let items: Vec<_> = parser.feed(b"BGM+1'BGM+2'BGM+3'").collect();
    assert_eq!(items.len(), 3);
    assert_eq!(
        items[2].as_ref().map_err(EdifactError::stable_code).err(),
        Some("E036")
    );
}

#[test]
fn a_segment_fed_byte_by_byte_is_searched_once() {
    // Quadratic work over 60 000 one-byte feeds takes minutes in a debug build.
    let mut input = b"FTX+".to_vec();
    input.resize(60_000, b'A');
    input.extend_from_slice(b"??'BGM+1'");
    let start = std::time::Instant::now();
    let mut parser = edifact::FeedParser::new();
    let mut tags = Vec::new();
    for byte in &input {
        for segment in parser.feed(std::slice::from_ref(byte)) {
            tags.push(segment.expect("valid").tag);
        }
    }
    assert_eq!(tags, ["FTX", "BGM"]);
    assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
}
