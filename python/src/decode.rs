//! Decoding: the bytes of any repertoire the `UNB` declares, as UTF-8.
//!
//! One incremental [`Decoder`] serves `parse`, the streams and `FeedParser`,
//! so they decode alike whatever the split. It settles the encoding as soon as
//! `UNB` S001 is complete: a live source is never held back.

use std::borrow::Cow;
use std::io::Read;

use edifact::{Charset, EdifactError, Encoding};

const BOM: &[u8] = b"\xEF\xBB\xBF";
/// The prologue the crate's sniff window allows before the `UNB`.
const MAX_PROLOGUE: usize = 4096;
/// The whole sniff window: prologue and syntax identifier.
const WINDOW: usize = 2 * MAX_PROLOGUE;

fn is_blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}

/// Whether the bytes are left as they are: the UTF-8 forms, and the ASCII
/// repertoires, which map no byte above `0x7F`.
fn is_verbatim(encoding: Encoding) -> bool {
    encoding.is_utf8() || matches!(encoding.charset(), Charset::UnoA | Charset::UnoB)
}

/// Length of the byte order mark and whitespace at the start of `head`.
fn prologue(head: &[u8]) -> usize {
    let mark = if head.starts_with(BOM) { BOM.len() } else { 0 };
    let blank = head.iter().skip(mark).take_while(|&&b| is_blank(b)).count();
    mark + blank
}

/// What a head too short to tell the encoding waits for, so that one arriving
/// in small pieces is scanned once and not from its start for each piece.
#[derive(Clone, Copy)]
enum Wait {
    /// Any byte may decide.
    Any,
    /// Only prologue so far: a byte that is not whitespace.
    NonBlank,
    /// Inside S001: one of the two bytes that end it.
    Either(u8, u8),
}

impl Wait {
    /// Whether `new` bytes, which make the head `len` bytes long, decide nothing.
    fn continues(self, new: &[u8], len: usize) -> bool {
        len < WINDOW
            && match self {
                Wait::Any => false,
                Wait::NonBlank => new.iter().all(|&b| is_blank(b)),
                Wait::Either(x, y) => !new.iter().any(|&b| b == x || b == y),
            }
    }
}

/// `None` when `head` holds enough to tell the encoding: a complete `UNB` S001,
/// or a start that is no `UNB`.
fn undecided(head: &[u8]) -> Option<Wait> {
    if head.len() >= WINDOW {
        return None;
    }
    if head.len() < BOM.len() && BOM.starts_with(head) {
        return Some(Wait::Any);
    }
    let mut rest = head.get(prologue(head)..).unwrap_or_default();
    let (mut element, mut terminator) = (b'+', b'\'');
    if rest.is_empty() {
        return Some(Wait::NonBlank);
    }
    if rest.len() < 3 && b"UNA".starts_with(rest) {
        return Some(Wait::Any);
    }
    if rest.starts_with(b"UNA") {
        let (Some(&e), Some(&t)) = (rest.get(4), rest.get(8)) else {
            return Some(Wait::Any);
        };
        (element, terminator) = (e, t);
        rest = rest.get(9..).unwrap_or_default();
        rest = rest
            .get(rest.iter().take_while(|&&b| is_blank(b)).count()..)
            .unwrap_or_default();
        if rest.is_empty() {
            return Some(Wait::NonBlank);
        }
    }
    let unb = [b'U', b'N', b'B', element];
    match rest.strip_prefix(&unb) {
        Some(s001) => {
            let ended = s001.iter().any(|&b| b == element || b == terminator);
            (!ended).then_some(Wait::Either(element, terminator))
        }
        None => unb.starts_with(rest).then_some(Wait::Any),
    }
}

enum State {
    /// The encoding is not known yet; the bytes so far.
    Head(Vec<u8>, Wait),
    /// Whitespace past the sniff window: only more of it may follow.
    Blank,
    Verbatim,
    Mapped(Encoding),
}

/// Bytes in, UTF-8 out, in any split.
pub(crate) struct Decoder {
    state: State,
    /// Raw bytes taken so far.
    taken: usize,
}

/// What a push gave: the text it completed and the error that ended it.
pub(crate) type Decoded<'a> = (Cow<'a, [u8]>, Option<EdifactError>);

impl Decoder {
    /// A decoder of what the `UNB` declares, or one that changes nothing.
    pub(crate) fn new(decode: bool) -> Self {
        let state = if decode {
            State::Head(Vec::new(), Wait::Any)
        } else {
            State::Verbatim
        };
        Self { state, taken: 0 }
    }

    /// Bytes held until the encoding is known.
    pub(crate) fn held(&self) -> usize {
        match &self.state {
            State::Head(head, _) => head.len(),
            _ => 0,
        }
    }

    pub(crate) fn push<'a>(&mut self, bytes: &'a [u8]) -> Decoded<'a> {
        let start = self.taken;
        self.taken += bytes.len();
        match &mut self.state {
            State::Verbatim => (Cow::Borrowed(bytes), None),
            State::Mapped(encoding) => {
                let (text, error) = decode(*encoding, bytes, start);
                (Cow::Owned(text), error)
            }
            State::Blank => match bytes.iter().position(|&b| !is_blank(b)) {
                None => (Cow::Borrowed(bytes), None),
                Some(at) => (
                    Cow::Borrowed(bytes.get(..at).unwrap_or_default()),
                    Some(window_exceeded(start + at)),
                ),
            },
            State::Head(head, _) if head.is_empty() && undecided(bytes).is_none() => {
                self.settle(Cow::Borrowed(bytes))
            }
            State::Head(head, wait) => {
                head.extend_from_slice(bytes);
                if wait.continues(bytes, head.len()) {
                    return (Cow::Borrowed(&[]), None);
                }
                if let Some(next) = undecided(head) {
                    *wait = next;
                    return (Cow::Borrowed(&[]), None);
                }
                let head = std::mem::take(head);
                own(self.settle(Cow::Owned(head)))
            }
        }
    }

    /// End the input: whatever was held back.
    pub(crate) fn finish(&mut self) -> Decoded<'static> {
        match &mut self.state {
            State::Head(head, _) => {
                let head = std::mem::take(head);
                own(self.settle(Cow::Owned(head)))
            }
            _ => (Cow::Borrowed(&[]), None),
        }
    }

    /// Read the encoding from `head`, the input so far, and decode it.
    fn settle<'a>(&mut self, head: Cow<'a, [u8]>) -> Decoded<'a> {
        let before = prologue(&head);
        if before == head.len() && before > MAX_PROLOGUE {
            self.state = State::Blank;
            return (head, None);
        }
        match edifact::sniff_encoding(&head) {
            Err(error) => {
                self.state = State::Verbatim;
                (Cow::Borrowed(&[]), Some(error))
            }
            Ok(Some(encoding)) if !is_verbatim(encoding) => {
                self.state = State::Mapped(encoding);
                let (mark, rest) = head.split_at(before);
                let (text, error) = decode(encoding, rest, before);
                (Cow::Owned([mark, &text].concat()), error)
            }
            Ok(_) => {
                self.state = State::Verbatim;
                (head, None)
            }
        }
    }
}

/// What the crate reports for a header past its sniff window, at `at`.
fn window_exceeded(at: usize) -> EdifactError {
    let mut head = vec![b' '; MAX_PROLOGUE + 1];
    head.push(b'U');
    match edifact::sniff_encoding(&head) {
        Err(mut error) => {
            if let EdifactError::LimitExceeded { offset, .. } = &mut error {
                *offset = at;
            }
            error
        }
        Ok(_) => EdifactError::InvalidText { offset: at },
    }
}

fn own(decoded: Decoded<'_>) -> Decoded<'static> {
    (Cow::Owned(decoded.0.into_owned()), decoded.1)
}

/// `bytes`, found at raw offset `start`, up to the first the repertoire
/// leaves undefined.
fn decode(encoding: Encoding, bytes: &[u8], start: usize) -> (Vec<u8>, Option<EdifactError>) {
    match encoding.decode(bytes) {
        Ok(text) => (text.into_owned().into_bytes(), None),
        Err(EdifactError::InvalidText { offset }) => {
            let valid = bytes.get(..offset).unwrap_or_default();
            let text = encoding.decode(valid).unwrap_or_default();
            let error = EdifactError::InvalidText {
                offset: start + offset,
            };
            (text.into_owned().into_bytes(), Some(error))
        }
        Err(error) => (Vec::new(), Some(error)),
    }
}

/// The whole of `input` decoded, for reading past faults: a byte the
/// repertoire leaves undefined stays as it is, which is a fault of its own
/// segment, and so does an input whose encoding cannot be told.
pub(crate) fn decode_past_faults(input: &[u8]) -> Cow<'_, [u8]> {
    let encoding = match edifact::sniff_encoding(input) {
        Ok(Some(encoding)) if !is_verbatim(encoding) => encoding,
        _ => return Cow::Borrowed(input),
    };
    if input.is_ascii() {
        return Cow::Borrowed(input);
    }
    let (mark, mut rest) = input.split_at(prologue(input));
    let mut out = mark.to_vec();
    loop {
        let (text, error) = decode(encoding, rest, 0);
        out.extend_from_slice(&text);
        let Some(at) = error.and_then(|e| e.offset()) else {
            return Cow::Owned(out);
        };
        out.extend(rest.get(at));
        rest = rest.get(at + 1..).unwrap_or_default();
    }
}

/// A reader through a [`Decoder`].
pub(crate) struct DecodingReader<R> {
    inner: R,
    decoder: Decoder,
    buffer: Box<[u8]>,
    text: Vec<u8>,
    at: usize,
    error: Option<EdifactError>,
    ended: bool,
}

impl<R: Read> DecodingReader<R> {
    pub(crate) fn new(inner: R) -> Self {
        Self {
            inner,
            decoder: Decoder::new(true),
            buffer: vec![0; 1 << 16].into_boxed_slice(),
            text: Vec::new(),
            at: 0,
            error: None,
            ended: false,
        }
    }
}

impl<R: Read> Read for DecodingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let ready = self.text.get(self.at..).unwrap_or_default();
            if !ready.is_empty() || buf.is_empty() {
                let n = ready.len().min(buf.len());
                if let (Some(into), Some(from)) = (buf.get_mut(..n), ready.get(..n)) {
                    into.copy_from_slice(from);
                }
                self.at += n;
                return Ok(n);
            }
            if let Some(error) = self.error.take() {
                self.ended = true;
                return Err(std::io::Error::other(error));
            }
            if self.ended {
                return Ok(0);
            }
            let read = self.inner.read(&mut self.buffer)?;
            let (text, error) = if read == 0 {
                self.ended = true;
                self.decoder.finish()
            } else {
                self.decoder
                    .push(self.buffer.get(..read).unwrap_or_default())
            };
            self.text.clear();
            self.text.extend_from_slice(&text);
            self.at = 0;
            self.error = error;
        }
    }
}
