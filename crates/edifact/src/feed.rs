//! Parsing bytes as they arrive: the sans-I/O [`FeedParser`].

use std::io::{BufRead, Read};

use crate::parser::{
    OwnedSegmentStream, ReaderConfig, SlowCursor, StreamState, is_inter_segment_ws,
    resume_unescaped_term,
};
use crate::tokenizer::UTF8_BOM;
use crate::{EdifactError, OwnedSegment};

/// A parser that is given bytes as they arrive and hands out each segment as
/// soon as they complete it. It does no I/O, so it works with any source:
/// a blocking reader, an async socket, a chunked HTTP body, a message queue.
///
/// [`feed`](Self::feed) and [`finish`](Self::finish) return the segments that
/// are ready; segments not taken stay queued for the next call. For every
/// input and every split of it, the items are exactly those
/// [`from_bytes_with_config`](crate::from_bytes_with_config) yields for the
/// whole input with the same configuration — equal segments with equal spans,
/// or the same error with the same offset — and nothing follows an error.
///
/// ```
/// use edifact::FeedParser;
///
/// let mut parser = FeedParser::new();
/// let mut tags = Vec::new();
/// for chunk in [&b"UNB+UNOC:3+S+R+260101:0900+IC1'UNH+1+ORD"[..], b"ERS:D:96A:UN'BGM+220'"] {
///     for segment in parser.feed(chunk) {
///         tags.push(segment?.tag);
///     }
/// }
/// for segment in parser.finish() {
///     tags.push(segment?.tag);
/// }
/// assert_eq!(tags, ["UNB", "UNH", "BGM"]);
/// # Ok::<(), edifact::EdifactError>(())
/// ```
///
/// With an async source the loop is the same; the parser never waits. Here
/// `next_chunk` is any async read, such as Tokio's `AsyncReadExt::read` into
/// a buffer or the next frame of an HTTP body:
///
/// ```
/// async fn tags(
///     mut next_chunk: impl AsyncFnMut() -> std::io::Result<Option<Vec<u8>>>,
/// ) -> Result<Vec<String>, Box<dyn std::error::Error>> {
///     let mut parser = edifact::FeedParser::new();
///     let mut tags = Vec::new();
///     while let Some(chunk) = next_chunk().await? {
///         for segment in parser.feed(&chunk) {
///             tags.push(segment?.tag.into_owned());
///         }
///     }
///     for segment in parser.finish() {
///         tags.push(segment?.tag.into_owned());
///     }
///     Ok(tags)
/// }
/// ```
///
/// # Resource bounds
///
/// Every [`ReaderConfig`] limit applies, with the defaults of
/// [`from_bytes`](crate::from_bytes). Whitespace between segments is consumed
/// as it arrives; the parser holds at most one incomplete segment
/// (`max_segment_bytes + 1` bytes) besides bytes fed and not yet taken.
pub struct FeedParser {
    stream: OwnedSegmentStream<Buffer>,
    max_segment_bytes: usize,
    finished: bool,
    /// An error found while settling the head or dropping whitespace.
    pending: Option<EdifactError>,
    /// Absolute offset up to which the buffer is known to hold whole segments.
    decided_until: u64,
    /// Absolute offset up to which the buffer was searched for a terminator.
    scanned_until: u64,
}

impl Default for FeedParser {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for FeedParser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FeedParser")
            .field("offset", &self.stream.stream_offset)
            .field("buffered", &self.buffered())
            .field("finished", &self.is_finished())
            .finish_non_exhaustive()
    }
}

impl FeedParser {
    /// A parser with [`ReaderConfig::default()`] limits.
    #[must_use]
    pub fn new() -> Self {
        Self::with_config(ReaderConfig::default())
    }

    /// A parser with the limits and delimiters of `config`.
    #[must_use]
    pub fn with_config(config: ReaderConfig) -> Self {
        Self {
            stream: OwnedSegmentStream::with_config(Buffer::default(), config),
            max_segment_bytes: config.max_segment_bytes,
            finished: false,
            pending: None,
            decided_until: 0,
            scanned_until: 0,
        }
    }

    /// Add `bytes` and return the segments that are now complete.
    ///
    /// Ignored once the input is finished or an error was handed out.
    pub fn feed(&mut self, bytes: &[u8]) -> Segments<'_> {
        if !self.is_finished() {
            self.stream.reader.push(bytes);
        }
        Segments { parser: self }
    }

    /// End the input and return the remaining segments, or the error of an
    /// input that ends inside a segment.
    pub fn finish(&mut self) -> Segments<'_> {
        self.finished = true;
        Segments { parser: self }
    }

    /// Whether the parser hands out nothing more from later input: the input
    /// was finished or an error ended it.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.finished || self.stream.state == StreamState::Done
    }

    /// Bytes held that are not yet part of a segment handed out.
    #[must_use]
    pub fn buffered(&self) -> usize {
        self.stream.reader.remaining().len()
    }

    /// The next item, or `None` when the bytes so far decide nothing more.
    fn next_item(&mut self) -> Option<Result<OwnedSegment, EdifactError>> {
        if let Some(error) = self.pending.take() {
            return Some(Err(error));
        }
        match self.ready() {
            Ok(true) => self.stream.next(),
            Ok(false) => None,
            Err(error) => {
                self.stream.state = StreamState::Done;
                Some(Err(error))
            }
        }
    }

    /// Whether the reader stream can produce its next item from the buffer
    /// without reaching its end: the reader reads an empty buffer as the end
    /// of the input.
    fn ready(&mut self) -> Result<bool, EdifactError> {
        if self.stream.state == StreamState::Done || self.finished {
            return Ok(true);
        }
        if self.stream.state == StreamState::Init {
            return self.ready_head();
        }
        self.drop_whitespace()?;
        Ok(self.decided())
    }

    /// The head: a byte order mark and whitespace are consumed here, and a
    /// `UNA` through the reader's own `read_una`; the first segment is left to
    /// the reader's head step, which settles the repetition separator.
    fn ready_head(&mut self) -> Result<bool, EdifactError> {
        self.stream.check_override()?;
        if self.stream.stream_offset == 0 {
            let rest = self.stream.reader.remaining();
            if rest.len() < UTF8_BOM.len() && UTF8_BOM.starts_with(rest) {
                return Ok(false);
            }
            if rest.starts_with(&UTF8_BOM) {
                self.stream.budget.admit_bytes(UTF8_BOM.len() as u64)?;
                self.consume(UTF8_BOM.len());
            }
        }
        self.drop_whitespace()?;
        let rest = self.stream.reader.remaining();
        if rest.len() < 3 && b"UNA".starts_with(rest) {
            return Ok(false);
        }
        if !rest.starts_with(b"UNA") {
            return Ok(self.decided());
        }
        if rest.len() < 9 {
            return Ok(false);
        }
        let start = self.offset();
        self.stream.reader.consume(3);
        let mut cursor = SlowCursor {
            offset: start + 3,
            max_input_bytes: self.stream.budget.max_input_bytes(),
        };
        self.stream.read_una(&mut cursor, start)?;
        self.stream.stream_offset = cursor.offset as u64;
        self.stream.state = StreamState::Running;
        self.drop_whitespace()?;
        Ok(self.decided())
    }

    /// Consume whitespace at the front of the buffer, counted against the byte
    /// budget exactly as the reader counts it.
    fn drop_whitespace(&mut self) -> Result<(), EdifactError> {
        let rest = self.stream.reader.remaining();
        let n = rest.iter().take_while(|&&b| is_inter_segment_ws(b)).count();
        if n > 0 {
            self.stream
                .budget
                .admit_bytes(self.stream.stream_offset.saturating_add(n as u64))?;
            self.consume(n);
        }
        Ok(())
    }

    /// Whether the buffer, which starts at a segment, holds that segment's
    /// terminator or more than `max_segment_bytes` of it.
    fn decided(&mut self) -> bool {
        let rest = self.stream.reader.remaining();
        if rest.is_empty() {
            return false;
        }
        if self.stream.stream_offset < self.decided_until {
            return true;
        }
        let ssa = self.stream.ssa;
        let start = self.stream.stream_offset;
        // Only the bytes added since the last search are searched.
        let mut scanned = self.scanned_until.saturating_sub(start) as usize;
        let last = last_unescaped(&rest[scanned..], ssa.segment_term, ssa.release_char);
        let end = match last {
            Some(at) => {
                scanned += at + 1;
                Some(scanned)
            }
            None => resume_unescaped_term(rest, &mut scanned, ssa.segment_term, ssa.release_char)
                .map(|at| at + 1),
        };
        self.scanned_until = start.saturating_add(scanned as u64);
        if let Some(end) = end {
            // Every segment that starts before this terminator ends at or
            // before it.
            self.decided_until = start.saturating_add(end as u64);
            return true;
        }
        rest.len() > self.max_segment_bytes.saturating_add(1)
    }

    fn consume(&mut self, n: usize) {
        self.stream.reader.consume(n);
        self.stream.stream_offset = self.stream.stream_offset.saturating_add(n as u64);
    }

    fn offset(&self) -> usize {
        usize::try_from(self.stream.stream_offset).unwrap_or(usize::MAX)
    }
}

/// The last unescaped `term` in `buf`: escaped iff an odd run of `release`
/// characters precedes it (each pair is one released release character).
fn last_unescaped(buf: &[u8], term: u8, release: Option<u8>) -> Option<usize> {
    let at = memchr::memrchr(term, buf)?;
    let run = buf[..at]
        .iter()
        .rev()
        .take_while(|&&b| Some(b) == release)
        .count();
    (run % 2 == 0).then_some(at)
}

/// The segments a [`FeedParser`] can hand out from the bytes so far.
///
/// Segments not taken stay queued: the next [`feed`](FeedParser::feed) or
/// [`finish`](FeedParser::finish) hands them out first.
#[derive(Debug)]
pub struct Segments<'a> {
    parser: &'a mut FeedParser,
}

impl Iterator for Segments<'_> {
    type Item = Result<OwnedSegment, EdifactError>;

    fn next(&mut self) -> Option<Self::Item> {
        self.parser.next_item()
    }
}

/// The bytes fed and not yet consumed, as the reader stream's input.
#[derive(Debug, Default)]
struct Buffer {
    bytes: Vec<u8>,
    pos: usize,
}

impl Buffer {
    fn push(&mut self, bytes: &[u8]) {
        // Reclaim consumed bytes once they are at least half the buffer, so
        // each byte is moved at most once on average.
        if self.pos == self.bytes.len() {
            self.bytes.clear();
            self.pos = 0;
        } else if self.pos >= self.bytes.len() / 2 {
            self.bytes.drain(..self.pos);
            self.pos = 0;
        }
        self.bytes.extend_from_slice(bytes);
    }

    fn remaining(&self) -> &[u8] {
        &self.bytes[self.pos..]
    }
}

impl Read for Buffer {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let n = self.remaining().read(out)?;
        self.pos += n;
        Ok(n)
    }
}

impl BufRead for Buffer {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        Ok(self.remaining())
    }

    fn consume(&mut self, amount: usize) {
        self.pos = (self.pos + amount).min(self.bytes.len());
    }
}
