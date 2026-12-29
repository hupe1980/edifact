//! The parser agrees with a reference decoder written from ISO 9735-1.
//!
//! Both accept with equal values (tag, and per element its repetitions and
//! components, unescaped) or both refuse. Error codes and offsets are the
//! parser's own contract, pinned elsewhere; this file catches a wrong split or
//! a wrong unescape. The random counterpart is `fuzz_reference` in
//! `bolero_harness.rs`.

#[path = "common/reference.rs"]
mod reference;

use reference::assert_agree;

/// Every string of length `0..=max_len` over `alphabet`, after each prefix.
fn sweep(prefixes: &[&[u8]], alphabet: &[u8], max_len: usize) {
    let mut word = Vec::with_capacity(max_len);
    fn go(word: &mut Vec<u8>, prefixes: &[&[u8]], alphabet: &[u8], left: usize) {
        for prefix in prefixes {
            assert_agree(&[prefix, word.as_slice()].concat());
        }
        if left == 0 {
            return;
        }
        for &b in alphabet {
            word.push(b);
            go(word, prefixes, alphabet, left - 1);
            word.pop();
        }
    }
    go(&mut word, prefixes, alphabet, max_len);
}

#[test]
fn exhaustive_after_a_tag() {
    // Separators, release, repetition, terminator, data, whitespace and a
    // non-UTF-8 byte, after each way of setting the service characters.
    sweep(
        &[
            b"BGM",
            b"UNA:+.? 'BGM",
            b"UNA:+.?*'BGM",
            b"UNA;|,!^~BGM",
            b"UNA:+.  'BGM",
            b"UNA\x1F\x1D.  \x1CBGM",
            b"UNB+UNOC:4+S+R+20260101:0900+1'BGM",
            b"UNB+UNOC:3+S+R+260101:0900+1'BGM",
        ],
        b"+:?'*A \n\xC3",
        5,
    );
}

#[test]
fn exhaustive_heads() {
    // Prologue, UNA and tag forms.
    sweep(&[b"", b"\xEF\xBB\xBF", b"UN"], b"UNA:+?' \nB", 5);
}

#[test]
fn every_fixture_and_fault_case() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for sub in ["tests/fixtures", "faults"] {
        for entry in std::fs::read_dir(dir.join(sub)).expect("dir") {
            let path = entry.expect("entry").path();
            if path.extension().is_some_and(|e| e == "edi") {
                assert_agree(&std::fs::read(&path).expect("file"));
            }
        }
    }
}

#[test]
fn release_and_repetition_edges() {
    for input in [
        &b"BGM+A?'B'"[..],
        b"BGM+A??'",
        b"BGM+A?+B:C?:D'",
        b"UNB+UNOC:4+S+R+20260101:0900+1'BGM+A*B?*C'",
        b"UNB+UNOC:3+S+R+260101:0900+1'BGM+A*B'",
        b"UNA:+.? 'BGM+A*B'",
        b"UNA:+.?*'BGM+A*B:C'",
        b"BGM+220'\r\nNAD+BY'",
        b"\xEF\xBB\xBF  BGM+1'",
        b"BGM+1'UNA:+.? 'BGM+2'",
        // A space or a control character as an active service character.
        b"\nUNA? :\n\r+",
        b"UNA:+. *'BGM+1'",
        b"UNA:+.?*\nBGM+1\n",
        b"UNA:+ ? 'BGM+1,5'",
        b"BGM+\xC3?\xA9'",
        b"BGM+?\xC3\xA9'",
    ] {
        assert_agree(input);
    }
}
