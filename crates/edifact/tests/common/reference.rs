//! A reference decoder for the ISO 9735-1 core syntax, written from the
//! standard and the crate's documented parse contracts. It shares no code with
//! the tokenizer: its only job is to disagree when the tokenizer splits or
//! unescapes wrongly.
//!
//! Plain and slow on purpose: whole input in memory, no limits, no spans, no
//! error codes — accept with values, or reject.
//!
//! The standard (ISO 9735-1:2002):
//! - §5: service characters; a leading `UNA` sets them, otherwise `:` `+` `.`
//!   `?` `'` and, for syntax version 4, the repetition separator `*`.
//! - §7: a segment is a tag and data elements, ended by the terminator.
//! - §8: data elements split into repetitions (§8.7) and components.
//! - §9: the release character makes the next character data.
//!
//! The crate's documented contracts (`lib.rs` "Parse and text contracts", the
//! parsing and core-concepts guides):
//! - a byte order mark and ASCII whitespace before the first segment, and
//!   ASCII whitespace between segments, are skipped;
//! - a tag is exactly three ASCII uppercase letters;
//! - a malformed `UNA` (an alphanumeric or a repeated active character) is
//!   refused, never replaced by defaults; a `UNA` after the first segment
//!   is refused;
//! - an empty segment, an unterminated segment, a dangling release character
//!   and a value that is not UTF-8 are refused. A value borrows its wire
//!   text, so the bytes as sent must be UTF-8, before any release character
//!   is removed: `\xC3?\xA9` is refused although its unescaped bytes are `é`.

/// One segment: tag, then per element its repetitions, per repetition its
/// components.
pub type RefSegment = (String, Vec<Vec<Vec<String>>>);

struct Chars {
    component: u8,
    element: u8,
    release: u8,
    repetition: Option<u8>,
    terminator: u8,
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
}

/// Decode `input`, or `None` when the core syntax refuses it.
pub fn decode(input: &[u8]) -> Option<Vec<RefSegment>> {
    let mut rest = input.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(input);
    while rest.first().copied().is_some_and(is_space) {
        rest = &rest[1..];
    }
    let chars = if let Some(una) = rest.strip_prefix(b"UNA") {
        let advice = una.get(..6)?;
        rest = &una[6..];
        let [component, element, decimal, release, repetition, terminator] = advice else {
            return None;
        };
        // UNA positions are `an1`: graphic characters. A space is allowed only
        // as the decimal mark and as "repetition separator not used" (JWG1
        // UNA: no space in positions 010, 020, 040, 050 or 060).
        let graphic = |b: u8| (0x21..=0x7E).contains(&b);
        if !(0x20..=0x7E).contains(decimal)
            || ![*component, *element, *release, *terminator]
                .into_iter()
                .all(graphic)
            || !(*repetition == b' ' || graphic(*repetition))
        {
            return None;
        }
        let repetition = (*repetition != b' ').then_some(*repetition);
        let mut active = vec![*component, *element, *release, *terminator];
        active.extend(repetition);
        let mut seen = active.clone();
        seen.sort_unstable();
        seen.dedup();
        if seen.len() != active.len() || active.iter().any(u8::is_ascii_alphanumeric) {
            return None;
        }
        Chars {
            component: *component,
            element: *element,
            release: *release,
            repetition,
            terminator: *terminator,
        }
    } else {
        Chars {
            component: b':',
            element: b'+',
            release: b'?',
            repetition: (syntax_version(rest) == Some(b"4".as_slice())).then_some(b'*'),
            terminator: b'\'',
        }
    };

    let mut segments = Vec::new();
    loop {
        while rest.first().copied().is_some_and(is_space) {
            rest = &rest[1..];
        }
        if rest.is_empty() {
            return Some(segments);
        }
        let (raw, after) = cut_segment(rest, &chars)?;
        rest = after;
        segments.push(segment(raw, &chars)?);
    }
}

/// `UNB` S001 DE 0002 of the first segment, read with the default separators.
fn syntax_version(input: &[u8]) -> Option<&[u8]> {
    let unb = input.strip_prefix(b"UNB+")?;
    let s001 = unb.split(|&b| b == b'+' || b == b'\'').next()?;
    let mut components = s001.split(|&b| b == b':');
    components.next()?;
    components.next()
}

/// The raw bytes of the next segment (terminator excluded) and what follows.
fn cut_segment<'a>(input: &'a [u8], chars: &Chars) -> Option<(&'a [u8], &'a [u8])> {
    let mut i = 0;
    while i < input.len() {
        let b = input[i];
        if b == chars.release {
            if i + 1 >= input.len() {
                return None; // a release with nothing to release
            }
            i += 2;
            continue;
        }
        if b == chars.terminator {
            return Some((&input[..i], &input[i + 1..]));
        }
        i += 1;
    }
    None // unterminated
}

fn segment(raw: &[u8], chars: &Chars) -> Option<RefSegment> {
    let elements = split(raw, chars.element, chars.release);
    let (tag, data) = elements.split_first()?;
    if tag.len() != 3 || !tag.iter().all(u8::is_ascii_uppercase) || tag.as_slice() == b"UNA" {
        return None;
    }
    let mut out = Vec::with_capacity(data.len());
    for element in data {
        let repetitions = match chars.repetition {
            Some(sep) => split(element, sep, chars.release),
            None => vec![element.clone()],
        };
        let mut reps = Vec::with_capacity(repetitions.len());
        for repetition in repetitions {
            let mut components = Vec::new();
            for component in split(&repetition, chars.component, chars.release) {
                std::str::from_utf8(&component).ok()?;
                components.push(String::from_utf8(unescape(&component, chars.release)).ok()?);
            }
            reps.push(components);
        }
        out.push(reps);
    }
    Some((String::from_utf8(tag.clone()).ok()?, out))
}

/// Split at unreleased `sep`, keeping release sequences intact.
fn split(raw: &[u8], sep: u8, release: u8) -> Vec<Vec<u8>> {
    let mut parts = vec![Vec::new()];
    let mut i = 0;
    while i < raw.len() {
        let b = raw[i];
        if b == release && i + 1 < raw.len() {
            parts.last_mut().unwrap().extend_from_slice(&raw[i..i + 2]);
            i += 2;
        } else if b == sep {
            parts.push(Vec::new());
            i += 1;
        } else {
            parts.last_mut().unwrap().push(b);
            i += 1;
        }
    }
    parts
}

fn unescape(raw: &[u8], release: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == release && i + 1 < raw.len() {
            out.push(raw[i + 1]);
            i += 2;
        } else {
            out.push(raw[i]);
            i += 1;
        }
    }
    out
}

// ── the comparison ──────────────────────────────────────────────────────────

/// The parser's answer in the reference decoder's shape; limits off.
pub fn parsed(input: &[u8]) -> Option<Vec<RefSegment>> {
    let segments: Vec<_> =
        edifact::from_bytes_with_config(input, edifact::ReaderConfig::unbounded())
            .collect::<Result<_, _>>()
            .ok()?;
    Some(
        segments
            .iter()
            .map(|segment| {
                let elements = segment
                    .elements
                    .iter()
                    .map(|element| {
                        element
                            .repetitions()
                            .map(|components| {
                                components.iter().map(|(v, _)| v.to_string()).collect()
                            })
                            .collect()
                    })
                    .collect();
                (segment.tag().to_owned(), elements)
            })
            .collect(),
    )
}

#[track_caller]
pub fn assert_agree(input: &[u8]) {
    let ours = parsed(input);
    let theirs = decode(input);
    assert_eq!(
        ours,
        theirs,
        "parser (left) and reference (right) disagree on {:?}",
        String::from_utf8_lossy(input)
    );
}
