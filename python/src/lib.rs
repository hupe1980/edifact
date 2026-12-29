//! The native module behind the Python package `edifact`.
//!
//! Bytes are the crate's business: this module converts types and nothing
//! else. Every check, limit and placement rule is `edifact`'s.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::thread::ThreadId;

use pyo3::conversion::FromPyObjectOwned;
use pyo3::exceptions::{PyException, PyOverflowError, PyRuntimeError, PyValueError};
use pyo3::prelude::*;

mod build;
mod decode;
mod faults;
mod guide;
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

/// `mutex` locked while attached to the interpreter.
///
/// Waiting happens detached: the thread holding the lock may itself be waiting
/// for the GIL. `None` when an earlier holder panicked.
pub(crate) fn lock<'a, T: Send>(py: Python<'_>, mutex: &'a Mutex<T>) -> Option<MutexGuard<'a, T>> {
    loop {
        match mutex.try_lock() {
            Ok(guard) => return Some(guard),
            Err(TryLockError::Poisoned(_)) => return None,
            Err(TryLockError::WouldBlock) => py.detach(|| drop(mutex.lock())),
        }
    }
}

/// A resource whose work may call back into Python: one thread at a time, and
/// a re-entrant call is refused instead of waiting for itself.
pub(crate) struct Exclusive<T> {
    inner: Mutex<T>,
    holder: Mutex<Option<ThreadId>>,
}

impl<T: Send> Exclusive<T> {
    pub(crate) fn new(inner: T) -> Self {
        Self {
            inner: Mutex::new(inner),
            holder: Mutex::new(None),
        }
    }

    /// `f` over the resource, waiting (detached) for another thread to finish.
    pub(crate) fn with<R>(&self, py: Python<'_>, f: impl FnOnce(&mut T) -> R) -> PyResult<R> {
        let failed = || PyRuntimeError::new_err("the iterator failed earlier");
        let me = std::thread::current().id();
        if *lock(py, &self.holder).ok_or_else(failed)? == Some(me) {
            return Err(PyValueError::new_err("the iterator is already executing"));
        }
        let mut inner = lock(py, &self.inner).ok_or_else(failed)?;
        *lock(py, &self.holder).ok_or_else(failed)? = Some(me);
        let result = f(&mut inner);
        *lock(py, &self.holder).ok_or_else(failed)? = None;
        Ok(result)
    }
}

/// Position of the first item for which `is` holds within `start..stop`, both
/// clamped as `list.index` clamps them.
pub(crate) fn find(
    len: usize,
    start: isize,
    stop: Option<isize>,
    mut is: impl FnMut(usize) -> bool,
) -> Option<usize> {
    let clamp = |at: isize| {
        if at < 0 {
            len.saturating_sub(at.unsigned_abs())
        } else {
            at.unsigned_abs().min(len)
        }
    };
    (clamp(start)..stop.map_or(len, clamp)).find(|&i| is(i))
}

pub(crate) fn not_found(what: &str) -> PyErr {
    PyValueError::new_err(format!("the value is not in the {what}"))
}

/// The hash of `value`, stable within a process.
pub(crate) fn hash_of(value: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// `error` as `family` raises it, with `message` in place of its text.
pub(crate) fn to_py_saying(family: Family, error: &edifact::EdifactError, message: &str) -> PyErr {
    let err = to_py(family, error, None);
    Python::attach(|py| {
        let text = format!("{}: {message}", error.stable_code());
        // As in `to_py`: this cannot fail on a fresh exception.
        let _ = err.value(py).setattr("args", (text,));
    });
    err
}

/// An optional limit; a negative or too large one is a `ValueError`.
pub(crate) fn limit<'py, T: FromPyObjectOwned<'py>>(
    name: &str,
    value: Option<&Bound<'py, PyAny>>,
) -> PyResult<Option<T>> {
    let Some(value) = value.filter(|value| !value.is_none()) else {
        return Ok(None);
    };
    value.extract::<T>().map(Some).map_err(|error| {
        let error: PyErr = error.into();
        if error.is_instance_of::<PyOverflowError>(value.py()) {
            PyValueError::new_err(format!("{name} is out of range"))
        } else {
            error
        }
    })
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
        max_segment_bytes: Option<&Bound<'_, PyAny>>,
        max_message_bytes: Option<&Bound<'_, PyAny>>,
        max_input_bytes: Option<&Bound<'_, PyAny>>,
        max_segments: Option<&Bound<'_, PyAny>>,
        max_messages: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let max_segment_bytes = limit::<usize>("max_segment_bytes", max_segment_bytes)?;
        let max_message_bytes = limit::<u64>("max_message_bytes", max_message_bytes)?;
        let max_input_bytes = limit::<u64>("max_input_bytes", max_input_bytes)?;
        let max_segments = limit::<usize>("max_segments", max_segments)?;
        let max_messages = limit::<usize>("max_messages", max_messages)?;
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
        Ok(Self(config))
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
    guide::register(m)?;
    build::register(m)?;
    faults::register(m)?;
    Ok(())
}
