//! The native module behind the Python package `edifact`.
//!
//! Bytes are the crate's business: this module converts types and nothing
//! else. Every check, limit and placement rule is `edifact`'s.

use pyo3::exceptions::PyException;
use pyo3::prelude::*;

mod build;
mod faults;
mod parse;
mod receive;
mod validate;

pyo3::create_exception!(
    edifact,
    EdifactError,
    PyException,
    "Base of every error the package raises: `code` (stable, e.g. \"E019\"), \
     `offset` (byte offset in the input, or None) and `excerpt` (the input around it)."
);
pyo3::create_exception!(
    edifact,
    ParseError,
    EdifactError,
    "The bytes are not EDIFACT."
);
pyo3::create_exception!(
    edifact,
    LimitError,
    ParseError,
    "A configured limit stopped reading (E020, E036, ...): a limit, not a fault in the bytes."
);
pyo3::create_exception!(
    edifact,
    EnvelopeError,
    EdifactError,
    "The envelope cannot be used: no readable UNB, or an invalid header."
);
pyo3::create_exception!(
    edifact,
    ValidationError,
    EdifactError,
    "A value does not fit what was asked of it (a typed field, a date)."
);
pyo3::create_exception!(
    edifact,
    WriteError,
    EdifactError,
    "Building or writing was refused; nothing was produced."
);
pyo3::create_exception!(
    edifact,
    UsageError,
    EdifactError,
    "The caller's data or configuration is invalid (a directory, a location, a layout)."
);

/// Which exception class an error raised at a call site becomes.
#[derive(Clone, Copy)]
pub(crate) enum Family {
    Parse,
    Envelope,
    Validation,
    Write,
    Usage,
}

/// Characters the crate escapes in diagnostic text: control characters,
/// U+2028/U+2029 and every `Bidi_Control` character.
fn needs_escape(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{2028}'
                | '\u{2029}'
                | '\u{061C}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
        )
}

/// `text` with every character [`needs_escape`] names written as an escape.
pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if needs_escape(c) {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

/// Bytes shown on each side of the offset.
const EXCERPT_RADIUS: usize = 24;

/// One escaped line of `input` around `offset`, and a caret under it.
fn excerpt(input: &[u8], offset: usize) -> String {
    let start = offset.saturating_sub(EXCERPT_RADIUS);
    let end = offset.saturating_add(EXCERPT_RADIUS).min(input.len());
    let before = escape(&String::from_utf8_lossy(
        input.get(start..offset.min(end)).unwrap_or_default(),
    ));
    let after = escape(&String::from_utf8_lossy(
        input.get(offset.min(end)..end).unwrap_or_default(),
    ));
    let lead = if start > 0 { "…" } else { "" };
    let tail = if end < input.len() { "…" } else { "" };
    let caret = " ".repeat(lead.chars().count() + before.chars().count());
    format!("{lead}{before}{after}{tail}\n{caret}^ byte {offset}")
}

/// `error` as the Python exception of `family`, with `code`, `offset`,
/// `excerpt` and, when there is an excerpt, a PEP 678 note showing it.
pub(crate) fn to_py(family: Family, error: &edifact::EdifactError, input: Option<&[u8]>) -> PyErr {
    let limit = matches!(
        edifact::FindingKind::for_error(error),
        edifact::FindingKind::Limit
    );
    let message = format!("{}: {error}", error.stable_code());
    let err = match family {
        Family::Parse if limit => LimitError::new_err(message),
        Family::Parse => ParseError::new_err(message),
        Family::Envelope => EnvelopeError::new_err(message),
        Family::Validation => ValidationError::new_err(message),
        Family::Write => WriteError::new_err(message),
        Family::Usage => UsageError::new_err(message),
    };
    Python::attach(|py| {
        let value = err.value(py);
        let offset = error.offset();
        let shown = offset.zip(input).map(|(at, bytes)| excerpt(bytes, at));
        // Setting attributes on a fresh exception cannot fail short of memory
        // exhaustion; the error stays raisable either way.
        let _ = value.setattr("code", error.stable_code());
        let _ = value.setattr("offset", offset);
        let _ = value.setattr("excerpt", shown.as_deref());
        if let Some(text) = shown {
            let _ = value.call_method1("add_note", (text,));
        }
    });
    err
}

/// What a sequence `__getitem__` was asked for.
pub(crate) enum Index {
    One(usize),
    Many(Vec<usize>),
}

/// `key` (an int, negative from the end, or a slice) over `len` items.
pub(crate) fn index(key: &Bound<'_, PyAny>, len: usize, what: &str) -> PyResult<Index> {
    if let Ok(slice) = key.cast::<pyo3::types::PySlice>() {
        let at = slice.indices(isize::try_from(len).unwrap_or(isize::MAX))?;
        let mut picked = Vec::with_capacity(at.slicelength);
        let mut i = at.start;
        for _ in 0..at.slicelength {
            picked.push(i.unsigned_abs());
            i += at.step;
        }
        return Ok(Index::Many(picked));
    }
    let i: isize = key.extract()?;
    let found = if i < 0 {
        len.checked_sub(i.unsigned_abs())
    } else {
        Some(i.unsigned_abs()).filter(|&i| i < len)
    };
    found.map(Index::One).ok_or_else(|| {
        pyo3::exceptions::PyIndexError::new_err(format!("{what} index out of range"))
    })
}

/// Reading limits; the defaults are the crate's.
#[pyclass(module = "edifact", frozen)]
#[derive(Clone)]
pub(crate) struct Limits(pub(crate) edifact::ReaderConfig);

#[pymethods]
impl Limits {
    #[new]
    #[pyo3(signature = (*, max_segment_bytes=None, max_message_bytes=None, max_input_bytes=None, max_segments=None, max_messages=None))]
    fn new(
        max_segment_bytes: Option<usize>,
        max_message_bytes: Option<u64>,
        max_input_bytes: Option<u64>,
        max_segments: Option<usize>,
        max_messages: Option<usize>,
    ) -> Self {
        let mut config = edifact::ReaderConfig::default();
        if let Some(limit) = max_segment_bytes {
            config.max_segment_bytes = limit;
        }
        if let Some(limit) = max_message_bytes {
            config.max_message_bytes = Some(limit);
        }
        if let Some(limit) = max_input_bytes {
            config.max_input_bytes = Some(limit);
        }
        if max_segments.is_some() {
            config.max_segments = max_segments;
        }
        if max_messages.is_some() {
            config.max_messages = max_messages;
        }
        Self(config)
    }

    /// No limits at all: for input you trust.
    #[staticmethod]
    fn unbounded() -> Self {
        Self(edifact::ReaderConfig::unbounded())
    }

    #[getter]
    fn max_segment_bytes(&self) -> Option<usize> {
        (self.0.max_segment_bytes != usize::MAX).then_some(self.0.max_segment_bytes)
    }
    #[getter]
    fn max_message_bytes(&self) -> Option<u64> {
        self.0.max_message_bytes
    }
    #[getter]
    fn max_input_bytes(&self) -> Option<u64> {
        self.0.max_input_bytes
    }
    #[getter]
    fn max_segments(&self) -> Option<usize> {
        self.0.max_segments
    }
    #[getter]
    fn max_messages(&self) -> Option<usize> {
        self.0.max_messages
    }

    fn __repr__(&self) -> String {
        let show = |v: Option<String>| v.unwrap_or_else(|| "None".to_owned());
        format!(
            "Limits(max_segment_bytes={}, max_message_bytes={}, max_input_bytes={}, max_segments={}, max_messages={})",
            show(self.max_segment_bytes().map(|v| v.to_string())),
            show(self.0.max_message_bytes.map(|v| v.to_string())),
            show(self.0.max_input_bytes.map(|v| v.to_string())),
            show(self.0.max_segments.map(|v| v.to_string())),
            show(self.0.max_messages.map(|v| v.to_string())),
        )
    }
}

/// The reader configuration of an optional `limits` argument.
pub(crate) fn config(limits: Option<&Limits>) -> edifact::ReaderConfig {
    limits.map_or_else(edifact::ReaderConfig::default, |l| l.0)
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add("EdifactError", py.get_type::<EdifactError>())?;
    m.add("ParseError", py.get_type::<ParseError>())?;
    m.add("LimitError", py.get_type::<LimitError>())?;
    m.add("EnvelopeError", py.get_type::<EnvelopeError>())?;
    m.add("ValidationError", py.get_type::<ValidationError>())?;
    m.add("WriteError", py.get_type::<WriteError>())?;
    m.add("UsageError", py.get_type::<UsageError>())?;
    m.add_class::<Limits>()?;
    parse::register(m)?;
    receive::register(m)?;
    validate::register(m)?;
    build::register(m)?;
    faults::register(m)?;
    Ok(())
}
