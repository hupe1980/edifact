//! Reading: `parse`, `iter_segments`, `iter_messages` and the read-only views.
//!
//! A parsed interchange is one buffer and one vector of segments that borrow
//! from it ([`Parsed`]). Every Python view holds that pair by `Arc` plus an
//! index; strings are made when Python asks for them.

use std::borrow::Cow;
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use edifact::{EdifactError, OwnedSegment, ReaderConfig, Segment, ServiceStringAdvice};
use pyo3::exceptions::{PyIndexError, PyRuntimeError, PyTypeError};
use pyo3::prelude::*;
use pyo3::pybacked::{PyBackedBytes, PyBackedStr};
use pyo3::types::{PyByteArray, PyBytes, PyDict, PyList, PyMemoryView, PyString, PyTuple};
use self_cell::self_cell;

use crate::{Family, Limits, config, to_py};

/// The bytes a parse reads: Python's own buffer when it is immutable, a copy
/// otherwise.
pub(crate) enum Owner {
    Bytes(PyBackedBytes),
    Str(PyBackedStr),
    Owned(Vec<u8>),
}

impl Owner {
    pub(crate) fn bytes(&self) -> &[u8] {
        match self {
            Self::Bytes(bytes) => bytes,
            Self::Str(text) => text.as_bytes(),
            Self::Owned(bytes) => bytes,
        }
    }
}

/// What a parse produced from its buffer.
pub(crate) struct Body<'a> {
    pub(crate) segments: Vec<Segment<'a>>,
    pub(crate) ssa: ServiceStringAdvice,
}

self_cell!(
    struct Cell {
        owner: Owner,
        #[not_covariant]
        dependent: Body,
    }
);

impl Cell {
    fn empty() -> Self {
        Self::new(Owner::Owned(Vec::new()), |_| Body {
            segments: Vec::new(),
            ssa: ServiceStringAdvice::default(),
        })
    }
}

/// A parse with more segments than this is freed with the GIL released.
const FREE_DETACHED: usize = 4096;

/// A parsed buffer and its segments.
pub(crate) struct Parsed(Cell);

impl Drop for Parsed {
    fn drop(&mut self) {
        // Freeing a large parse takes milliseconds; other threads keep
        // running meanwhile. The owner's reference to Python's buffer is
        // released when the GIL is next held.
        if self.len() > FREE_DETACHED {
            let cell = std::mem::replace(&mut self.0, Cell::empty());
            Python::attach(|py| py.detach(move || drop(cell)));
        }
    }
}

impl Parsed {
    pub(crate) fn input(&self) -> &[u8] {
        self.0.borrow_owner().bytes()
    }
    /// `f` over the parsed segments.
    pub(crate) fn with_segments<R>(&self, f: impl for<'s, 'a> FnOnce(&'s [Segment<'a>]) -> R) -> R {
        self.0.with_dependent(|_, body| f(&body.segments))
    }
    pub(crate) fn len(&self) -> usize {
        self.with_segments(|segments| segments.len())
    }
    fn ssa(&self) -> ServiceStringAdvice {
        self.0.with_dependent(|_, body| body.ssa)
    }
}

/// `owner` parsed with `config`; on failure the error and the bytes it
/// points into.
fn parse_owner(owner: Owner, config: ReaderConfig) -> Result<Parsed, Box<(Owner, EdifactError)>> {
    Cell::try_new_or_recover(owner, |owner| {
        let mut iter = edifact::from_bytes_with_config(owner.bytes(), config);
        let ssa = iter.service_string_advice();
        let segments = iter.by_ref().collect::<Result<Vec<_>, _>>()?;
        Ok(Body { segments, ssa })
    })
    .map(Parsed)
    .map_err(Box::new)
}

/// The bytes at `path`, at most one byte past `limit` (the parser reports
/// the limit; reading further would only hold memory).
fn read_path(path: &PathBuf, limit: Option<u64>) -> std::io::Result<Vec<u8>> {
    let file = std::fs::File::open(path)?;
    let mut bytes = Vec::new();
    match limit {
        Some(max) => file.take(max.saturating_add(1)).read_to_end(&mut bytes)?,
        None => (&file).read_to_end(&mut bytes)?,
    };
    Ok(bytes)
}

/// The owner for a `parse` argument.
pub(crate) fn owner_of(
    py: Python<'_>,
    data: &Bound<'_, PyAny>,
    limit: Option<u64>,
) -> PyResult<Owner> {
    if let Ok(bytes) = data.cast::<PyBytes>() {
        return Ok(Owner::Bytes(bytes.clone().into()));
    }
    if let Ok(text) = data.cast::<PyString>() {
        return Ok(Owner::Str(text.clone().try_into()?));
    }
    // Mutable buffers are copied: a parse must not see them change.
    if let Ok(array) = data.cast::<PyByteArray>() {
        return Ok(Owner::Owned(array.to_vec()));
    }
    if data.cast::<PyMemoryView>().is_ok() {
        let bytes: Vec<u8> = data
            .call_method0("tobytes")?
            .extract::<PyBackedBytes>()?
            .to_vec();
        return Ok(Owner::Owned(bytes));
    }
    if let Ok(path) = data.extract::<PathBuf>() {
        let bytes = py.detach(|| read_path(&path, limit))?;
        return Ok(Owner::Owned(bytes));
    }
    Err(PyTypeError::new_err(format!(
        "parse() takes bytes, bytearray, memoryview, str or a path, not {}",
        data.get_type().name()?
    )))
}

/// Parse `owner`, decoding it to UTF-8 first when `decode` is set.
pub(crate) fn parse_bytes(
    py: Python<'_>,
    owner: Owner,
    config: ReaderConfig,
    decode: bool,
) -> PyResult<Arc<Parsed>> {
    let result = py.detach(|| {
        let owner = if decode {
            match edifact::decode_interchange(owner.bytes()) {
                Ok(Cow::Borrowed(_)) => owner,
                Ok(Cow::Owned(decoded)) => Owner::Owned(decoded),
                Err(error) => return Err(Box::new((owner, error))),
            }
        } else {
            owner
        };
        parse_owner(owner, config)
    });
    match result {
        Ok(parsed) => Ok(Arc::new(parsed)),
        Err(failed) => Err(to_py(Family::Parse, &failed.1, Some(failed.0.bytes()))),
    }
}

/// Parse a whole interchange held in memory.
#[pyfunction]
#[pyo3(signature = (data, *, limits=None, decode=false))]
fn parse(
    py: Python<'_>,
    data: &Bound<'_, PyAny>,
    limits: Option<&Limits>,
    decode: bool,
) -> PyResult<Interchange> {
    let config = config(limits);
    let owner = owner_of(py, data, config.max_input_bytes)?;
    Ok(Interchange {
        doc: parse_bytes(py, owner, config, decode)?,
    })
}

/// Encode interchange text into the bytes its own `UNB` declares (DE 0001 and
/// DE 0133): the inverse of [`decode_interchange`].
#[pyfunction]
fn encode_interchange<'py>(py: Python<'py>, text: PyBackedStr) -> PyResult<Bound<'py, PyBytes>> {
    let encoded = py.detach(|| edifact::encode_interchange(&text).map(Cow::into_owned));
    match encoded {
        Ok(bytes) => Ok(PyBytes::new(py, &bytes)),
        Err(error) => {
            let family = match error {
                EdifactError::CharacterNotInRepertoire { .. } => Family::Write,
                _ => Family::Parse,
            };
            Err(to_py(family, &error, Some(text.as_bytes())))
        }
    }
}

/// Decode interchange bytes to text, reading the encoding from their own `UNB`.
#[pyfunction]
fn decode_interchange<'py>(py: Python<'py>, data: PyBackedBytes) -> PyResult<Bound<'py, PyString>> {
    let decoded = py.detach(|| {
        // Input without a `UNB` comes back unchecked; the text must be UTF-8.
        let bytes = edifact::decode_interchange(&data)?.into_owned();
        String::from_utf8(bytes).map_err(|e| EdifactError::InvalidText {
            offset: e.utf8_error().valid_up_to(),
        })
    });
    match decoded {
        Ok(text) => Ok(PyString::new(py, &text)),
        Err(error) => Err(to_py(Family::Parse, &error, Some(&data))),
    }
}

// ── views ──────────────────────────────────────────────────────────────────

/// Where a segment lives: in a parsed buffer, or owned by a stream item.
#[derive(Clone)]
pub(crate) enum SegRef {
    Doc(Arc<Parsed>, usize),
    Owned(Arc<Vec<OwnedSegment>>, usize),
}

impl SegRef {
    /// `f` over the segment.
    pub(crate) fn with<R>(&self, f: impl for<'s, 'a> FnOnce(&'s Segment<'a>) -> R) -> PyResult<R> {
        let found = match self {
            Self::Doc(doc, index) => doc.with_segments(|segments| segments.get(*index).map(f)),
            Self::Owned(segments, index) => segments.get(*index).map(f),
        };
        found.ok_or_else(|| PyRuntimeError::new_err("segment index out of range"))
    }
}

/// `index` as a position in a sequence of `len`, Python style.
fn position(index: isize, len: usize) -> Option<usize> {
    if index < 0 {
        len.checked_sub(index.unsigned_abs())
    } else {
        Some(index.unsigned_abs()).filter(|&i| i < len)
    }
}

fn span_tuple(span: edifact::Span) -> (usize, usize) {
    (span.start, span.end)
}

/// One segment. `seg[2]` is element 2's first component, `seg[0, 1]` a
/// component; a position the segment does not carry is `None`.
#[pyclass(module = "edifact", frozen, name = "Segment")]
pub(crate) struct SegmentView {
    pub(crate) at: SegRef,
}

#[pymethods]
impl SegmentView {
    #[getter]
    fn tag(&self) -> PyResult<String> {
        self.at.with(|segment| segment.tag().to_owned())
    }

    /// Byte range `(start, end)` in the input.
    #[getter]
    fn span(&self) -> PyResult<(usize, usize)> {
        self.at.with(|segment| span_tuple(segment.span))
    }

    fn __len__(&self) -> PyResult<usize> {
        self.at.with(|segment| segment.elements.len())
    }

    fn __getitem__(&self, key: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
        let (index, component) = if let Ok(index) = key.extract::<isize>() {
            (index, 0)
        } else if let Ok(pair) = key.extract::<(isize, usize)>() {
            pair
        } else {
            return Err(PyTypeError::new_err(
                "a segment is indexed by element, or by (element, component)",
            ));
        };
        self.at.with(|segment| {
            position(index, segment.elements.len())
                .and_then(|i| segment.component_str(i, component))
                .map(str::to_owned)
        })
    }

    /// Element `index` with all its components and repetitions, or `None`.
    fn element(&self, index: isize) -> PyResult<Option<ElementView>> {
        let len = self.at.with(|segment| segment.elements.len())?;
        Ok(position(index, len).map(|element| ElementView {
            at: self.at.clone(),
            element,
            repetition: 0,
        }))
    }

    /// The value of data element `code` (e.g. `"0020"`): located by ISO 9735
    /// for a service segment, by `layout` for any other.
    #[pyo3(signature = (code, layout=None))]
    fn value(
        &self,
        code: &str,
        layout: Option<&crate::validate::Directory>,
    ) -> PyResult<Option<String>> {
        self.at
            .with(|segment| {
                let tag = segment.tag();
                let owned = layout.and_then(|directory| directory.definition(tag));
                let found = match (owned, edifact::service::lookup(tag)) {
                    (Some(definition), _) => segment.value_by_code(definition, code),
                    (None, Some(definition)) => segment.value_by_code(definition, code),
                    (None, None) => Err(EdifactError::UnknownDataElement {
                        tag: tag.to_owned(),
                        data_element: code.to_owned(),
                    }),
                };
                found.map(|value| value.map(str::to_owned))
            })?
            .map_err(|error| to_py(Family::Usage, &error, None))
    }

    fn __iter__(slf: PyRef<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let len = slf.at.with(|segment| segment.elements.len())?;
        let items = (0..len)
            .map(|element| ElementView {
                at: slf.at.clone(),
                element,
                repetition: 0,
            })
            .collect::<Vec<_>>();
        Ok(PyList::new(py, items)?.call_method0("__iter__")?.unbind())
    }

    fn __repr__(&self) -> PyResult<String> {
        self.at.with(|segment| {
            let mut text = crate::escape(segment.tag());
            for element in &segment.elements {
                text.push('+');
                let parts: Vec<&str> = element.components().collect();
                text.push_str(&crate::escape(&parts.join(":")));
            }
            format!("<Segment {text}>")
        })
    }
}

/// One data element: its components, and its repetitions when it repeats.
#[pyclass(module = "edifact", frozen, name = "Element")]
pub(crate) struct ElementView {
    at: SegRef,
    element: usize,
    repetition: usize,
}

impl ElementView {
    fn components_of(&self) -> PyResult<Vec<String>> {
        self.at.with(|segment| {
            segment
                .elements
                .get(self.element)
                .and_then(|element| element.repetition(self.repetition))
                .map(|parts| parts.iter().map(|(text, _)| text.to_string()).collect())
                .unwrap_or_default()
        })
    }
}

#[pymethods]
impl ElementView {
    /// The first component.
    #[getter]
    fn value(&self) -> PyResult<Option<String>> {
        Ok(self.components_of()?.into_iter().next())
    }

    #[getter]
    fn components<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(py, self.components_of()?)
    }

    /// Every occurrence, the first included; one entry when not repeated.
    #[getter]
    fn repetitions(&self) -> PyResult<Vec<ElementView>> {
        let count = self.at.with(|segment| {
            segment
                .elements
                .get(self.element)
                .map_or(0, edifact::Element::repeat_count)
        })?;
        Ok((0..count)
            .map(|repetition| ElementView {
                at: self.at.clone(),
                element: self.element,
                repetition,
            })
            .collect())
    }

    fn __len__(&self) -> PyResult<usize> {
        Ok(self.components_of()?.len())
    }

    fn __getitem__(&self, index: isize) -> PyResult<Option<String>> {
        let parts = self.components_of()?;
        Ok(position(index, parts.len()).and_then(|i| parts.into_iter().nth(i)))
    }

    fn __repr__(&self) -> PyResult<String> {
        Ok(format!(
            "<Element {}>",
            crate::escape(&self.components_of()?.join(":"))
        ))
    }
}

/// The segments of one `UNH`…`UNT` message.
#[pyclass(module = "edifact", frozen)]
pub(crate) struct Message {
    segments: Vec<SegRef>,
}

impl Message {
    /// `f` over `UNH`, or `R::default()` for an empty message.
    fn with_unh<R: Default>(
        &self,
        f: impl for<'s, 'a> FnOnce(&'s Segment<'a>) -> R,
    ) -> PyResult<R> {
        match self.segments.first() {
            Some(at) => at.with(f),
            None => Ok(R::default()),
        }
    }
}

#[pymethods]
impl Message {
    /// `UNH` DE 0062.
    #[getter]
    fn reference(&self) -> PyResult<String> {
        self.with_unh(|unh| unh.element_str(0).unwrap_or_default().to_owned())
    }

    /// `UNH` S009 as written, e.g. `"ORDERS:D:96A:UN"`.
    #[getter]
    fn r#type(&self) -> PyResult<String> {
        self.with_unh(|unh| {
            unh.get_element(1)
                .map(|element| element.components().collect::<Vec<_>>().join(":"))
                .unwrap_or_default()
        })
    }

    #[getter]
    fn span(&self) -> PyResult<(usize, usize)> {
        let start = match self.segments.first() {
            Some(at) => at.with(|segment| segment.span.start)?,
            None => 0,
        };
        let end = match self.segments.last() {
            Some(at) => at.with(|segment| segment.span.end)?,
            None => 0,
        };
        Ok((start, end))
    }

    fn __len__(&self) -> usize {
        self.segments.len()
    }

    fn __getitem__(&self, py: Python<'_>, key: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let view = |i: usize| {
            self.segments
                .get(i)
                .map(|at| SegmentView { at: at.clone() })
                .ok_or_else(|| PyIndexError::new_err("message index out of range"))
        };
        match crate::index(key, self.segments.len(), "message")? {
            crate::Index::One(i) => Ok(Py::new(py, view(i)?)?.into_any()),
            crate::Index::Many(picked) => {
                let views = picked.into_iter().map(view).collect::<PyResult<Vec<_>>>()?;
                Ok(PyList::new(py, views)?.into_any().unbind())
            }
        }
    }

    fn __repr__(&self) -> PyResult<String> {
        Ok(format!(
            "<Message {} {} ({} segments)>",
            crate::escape(&self.reference()?),
            crate::escape(&self.r#type()?),
            self.segments.len()
        ))
    }
}

/// The `UNH`…`UNT` windows of `doc`, by segment index.
fn message_ranges(segments: &[Segment<'_>]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut open = None;
    for (index, segment) in segments.iter().enumerate() {
        match segment.tag() {
            "UNH" => open = Some(index),
            "UNT" => {
                if let Some(start) = open.take() {
                    ranges.push((start, index + 1));
                }
            }
            _ => {}
        }
    }
    ranges
}

/// A parsed interchange: a sequence of its segments.
#[pyclass(module = "edifact", frozen, sequence)]
pub(crate) struct Interchange {
    pub(crate) doc: Arc<Parsed>,
}

#[pymethods]
impl Interchange {
    fn __len__(&self) -> usize {
        self.doc.len()
    }

    fn __getitem__(&self, py: Python<'_>, key: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let view = |i: usize| SegmentView {
            at: SegRef::Doc(self.doc.clone(), i),
        };
        match crate::index(key, self.doc.len(), "interchange")? {
            crate::Index::One(i) => Ok(Py::new(py, view(i))?.into_any()),
            crate::Index::Many(picked) => Ok(PyList::new(py, picked.into_iter().map(view))?
                .into_any()
                .unbind()),
        }
    }

    /// The typed `UNB`, or `None` when the input has none.
    #[getter]
    fn header(&self) -> PyResult<Option<crate::build::Header>> {
        self.doc
            .with_segments(|segments| {
                segments
                    .iter()
                    .find(|segment| segment.tag() == "UNB")
                    .map(edifact::InterchangeHeader::parse)
                    .transpose()
            })
            .map(|header| header.map(crate::build::Header))
            .map_err(|error| to_py(Family::Envelope, &error, Some(self.doc.input())))
    }

    /// Every `UNH`…`UNT` message, in order.
    #[getter]
    fn messages(&self) -> Vec<Message> {
        self.doc
            .with_segments(message_ranges)
            .into_iter()
            .map(|(start, end)| Message {
                segments: (start..end)
                    .map(|i| SegRef::Doc(self.doc.clone(), i))
                    .collect(),
            })
            .collect()
    }

    /// The six service characters in effect, in `UNA` order.
    #[getter]
    fn service_chars(&self) -> String {
        let ssa = self.doc.ssa();
        [
            ssa.component_sep,
            ssa.element_sep,
            ssa.decimal_mark,
            ssa.release_char,
            ssa.repetition_sep,
            ssa.segment_term,
        ]
        .iter()
        .map(|&b| char::from(b))
        .collect()
    }

    /// Validate envelope, syntax and charset; with `directory`, its tables too.
    #[pyo3(signature = (*, directory=None))]
    fn validate(
        &self,
        py: Python<'_>,
        directory: Option<&crate::validate::Directory>,
    ) -> crate::validate::Report {
        crate::validate::validate(py, &self.doc, directory)
    }

    /// The plain-data form (format 1): dicts, lists and strings only.
    #[pyo3(signature = (*, spans=false))]
    fn to_data<'py>(&self, py: Python<'py>, spans: bool) -> PyResult<Bound<'py, PyDict>> {
        let data = PyDict::new(py);
        data.set_item("format", "edifact")?;
        data.set_item("version", 1)?;
        data.set_item("service_chars", self.service_chars())?;
        let segments = self
            .doc
            .with_segments(|segments| -> PyResult<Bound<'py, PyList>> {
                let list = PyList::empty(py);
                for segment in segments {
                    let item = PyDict::new(py);
                    item.set_item("tag", segment.tag())?;
                    let elements = PyList::empty(py);
                    for element in &segment.elements {
                        let repetitions = PyList::empty(py);
                        for parts in element.repetitions() {
                            let texts: Vec<&str> =
                                parts.iter().map(|(text, _)| text.as_ref()).collect();
                            repetitions.append(PyList::new(py, texts)?)?;
                        }
                        elements.append(repetitions)?;
                    }
                    item.set_item("elements", elements)?;
                    if spans {
                        item.set_item("span", [segment.span.start, segment.span.end])?;
                    }
                    list.append(item)?;
                }
                Ok(list)
            })?;
        data.set_item("segments", segments)?;
        Ok(data)
    }

    /// `to_data` as JSON text.
    #[pyo3(signature = (*, spans=false))]
    fn to_json(&self, py: Python<'_>, spans: bool) -> PyResult<String> {
        let data = self.to_data(py, spans)?;
        py.import("json")?.call_method1("dumps", (data,))?.extract()
    }

    fn __repr__(&self) -> String {
        format!("<Interchange {} segments>", self.doc.len())
    }
}

// ── streams ────────────────────────────────────────────────────────────────

/// A Python binary file object as `Read`, called with the GIL held.
///
/// `read1` where the object has it: it returns what is available, so a pipe
/// or socket yields its segments as they arrive.
struct PyReader {
    file: Py<PyAny>,
    method: &'static str,
}

/// Bytes asked of a file object per call: each call takes the GIL.
const PY_READ_CHUNK: usize = 1 << 20;

impl Read for PyReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        Python::attach(|py| {
            let chunk = self
                .file
                .call_method1(py, self.method, (buf.len(),))
                .map_err(std::io::Error::other)?;
            let bytes = chunk
                .extract::<PyBackedBytes>(py)
                .map_err(|error| std::io::Error::other(PyErr::from(error)))?;
            let n = bytes.len().min(buf.len());
            if let (Some(into), Some(from)) = (buf.get_mut(..n), bytes.get(..n)) {
                into.copy_from_slice(from);
            }
            Ok(n)
        })
    }
}

type SegmentStream = Box<dyn Iterator<Item = Result<OwnedSegment, EdifactError>> + Send>;

/// The reader for a stream argument: a path opened in Rust, or a file object.
fn reader_of(source: &Bound<'_, PyAny>, decode: bool) -> PyResult<Box<dyn Read + Send>> {
    let reader: Box<dyn Read + Send> = if source.hasattr("read")? {
        let method = if source.hasattr("read1")? {
            "read1"
        } else {
            "read"
        };
        Box::new(std::io::BufReader::with_capacity(
            PY_READ_CHUNK,
            PyReader {
                file: source.clone().unbind(),
                method,
            },
        ))
    } else if let Ok(path) = source.extract::<PathBuf>() {
        Box::new(std::fs::File::open(path)?)
    } else {
        return Err(PyTypeError::new_err(
            "a stream is a binary file object or a path",
        ));
    };
    if decode {
        Ok(Box::new(
            edifact::decode_reader(reader).map_err(|error| to_py(Family::Parse, &error, None))?,
        ))
    } else {
        Ok(reader)
    }
}

/// Segments read one at a time; memory is one segment and a read buffer.
#[pyclass(module = "edifact", frozen)]
pub(crate) struct SegmentIterator {
    inner: Mutex<SegmentStream>,
}

#[pymethods]
impl SegmentIterator {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(&self) -> PyResult<Option<SegmentView>> {
        // A segment is bounded and short work: releasing the GIL per segment
        // costs more than it saves when other threads want it.
        let next = match self.inner.lock() {
            Ok(mut inner) => Ok(inner.next()),
            Err(_) => Err(()),
        };
        match next {
            Ok(Some(Ok(segment))) => Ok(Some(SegmentView {
                at: SegRef::Owned(Arc::new(vec![segment]), 0),
            })),
            Ok(Some(Err(error))) => Err(to_py(Family::Parse, &error, None)),
            Ok(None) => Ok(None),
            Err(()) => Err(PyRuntimeError::new_err("the iterator failed earlier")),
        }
    }
}

/// Stream the segments of `source` within `limits`.
#[pyfunction]
#[pyo3(signature = (source, *, limits=None, decode=false))]
fn iter_segments(
    source: &Bound<'_, PyAny>,
    limits: Option<&Limits>,
    decode: bool,
) -> PyResult<SegmentIterator> {
    let reader = reader_of(source, decode)?;
    let stream: SegmentStream = Box::new(edifact::from_reader_with_config(reader, config(limits)));
    Ok(SegmentIterator {
        inner: Mutex::new(stream),
    })
}

type MessageStream =
    Box<dyn Iterator<Item = Result<edifact::OwnedMessageWindow, EdifactError>> + Send>;

/// Messages read one at a time; memory is one message.
#[pyclass(module = "edifact", frozen)]
pub(crate) struct MessageIterator {
    inner: Mutex<MessageStream>,
}

#[pymethods]
impl MessageIterator {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(&self, py: Python<'_>) -> PyResult<Option<Message>> {
        let next = py.detach(|| match self.inner.lock() {
            Ok(mut inner) => Ok(inner.next()),
            Err(_) => Err(()),
        });
        match next {
            Ok(Some(Ok(window))) => {
                let segments = Arc::new(window.segments);
                Ok(Some(Message {
                    segments: (0..segments.len())
                        .map(|i| SegRef::Owned(segments.clone(), i))
                        .collect(),
                }))
            }
            Ok(Some(Err(error))) => Err(to_py(Family::Parse, &error, None)),
            Ok(None) => Ok(None),
            Err(()) => Err(PyRuntimeError::new_err("the iterator failed earlier")),
        }
    }
}

/// Stream the `UNH`…`UNT` messages of `source` within `limits`.
#[pyfunction]
#[pyo3(signature = (source, *, limits=None, decode=false))]
fn iter_messages(
    source: &Bound<'_, PyAny>,
    limits: Option<&Limits>,
    decode: bool,
) -> PyResult<MessageIterator> {
    let reader = reader_of(source, decode)?;
    let stream: MessageStream = Box::new(edifact::message_windows_from_reader_with_config(
        reader,
        config(limits),
    ));
    Ok(MessageIterator {
        inner: Mutex::new(stream),
    })
}

// ── feed parser ────────────────────────────────────────────────────────────

/// Bytes pushed as they arrive; segments handed out as they complete.
#[pyclass(module = "edifact", frozen)]
pub(crate) struct FeedParser {
    inner: Arc<Mutex<edifact::FeedParser>>,
}

#[pymethods]
impl FeedParser {
    #[new]
    #[pyo3(signature = (*, limits=None))]
    fn new(limits: Option<&Limits>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(edifact::FeedParser::with_config(config(limits)))),
        }
    }

    /// Add `data` and return the segments it completes.
    #[pyo3(signature = (data, /))]
    fn feed(&self, data: &Bound<'_, PyAny>) -> PyResult<FeedIterator> {
        let mut parser = self.lock()?;
        if let Ok(bytes) = data.cast::<PyBytes>() {
            let _queued = parser.feed(bytes.as_bytes());
        } else if let Ok(array) = data.cast::<PyByteArray>() {
            let _queued = parser.feed(&array.to_vec());
        } else if data.cast::<PyMemoryView>().is_ok() {
            let bytes = data.call_method0("tobytes")?.extract::<PyBackedBytes>()?;
            let _queued = parser.feed(&bytes);
        } else {
            return Err(PyTypeError::new_err(
                "feed takes bytes, bytearray or memoryview",
            ));
        }
        Ok(self.iterator())
    }

    /// End the input and return the remaining segments.
    fn close(&self) -> PyResult<FeedIterator> {
        let _queued = self.lock()?.finish();
        Ok(self.iterator())
    }

    /// The input ended, or an error ended it.
    #[getter]
    fn closed(&self) -> PyResult<bool> {
        Ok(self.lock()?.is_finished())
    }

    /// Bytes held that are not yet part of a segment handed out.
    #[getter]
    fn buffered(&self) -> PyResult<usize> {
        Ok(self.lock()?.buffered())
    }

    fn __repr__(&self) -> PyResult<String> {
        let parser = self.lock()?;
        Ok(format!(
            "<FeedParser buffered={} closed={}>",
            parser.buffered(),
            if parser.is_finished() {
                "True"
            } else {
                "False"
            }
        ))
    }
}

impl FeedParser {
    fn lock(&self) -> PyResult<std::sync::MutexGuard<'_, edifact::FeedParser>> {
        self.inner
            .lock()
            .map_err(|_| PyRuntimeError::new_err("the parser failed earlier"))
    }

    fn iterator(&self) -> FeedIterator {
        FeedIterator {
            parser: self.inner.clone(),
        }
    }
}

/// The segments a feed or close made ready; segments not taken stay queued.
#[pyclass(module = "edifact", frozen)]
pub(crate) struct FeedIterator {
    parser: Arc<Mutex<edifact::FeedParser>>,
}

#[pymethods]
impl FeedIterator {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(&self) -> PyResult<Option<SegmentView>> {
        let next = match self.parser.lock() {
            // Feeding nothing hands out what is queued.
            Ok(mut parser) => parser.feed(&[]).next(),
            Err(_) => return Err(PyRuntimeError::new_err("the parser failed earlier")),
        };
        match next {
            Some(Ok(segment)) => Ok(Some(SegmentView {
                at: SegRef::Owned(Arc::new(vec![segment]), 0),
            })),
            Some(Err(error)) => Err(to_py(Family::Parse, &error, None)),
            None => Ok(None),
        }
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<FeedParser>()?;
    m.add_class::<FeedIterator>()?;
    m.add_function(wrap_pyfunction!(parse, m)?)?;
    m.add_function(wrap_pyfunction!(iter_segments, m)?)?;
    m.add_function(wrap_pyfunction!(iter_messages, m)?)?;
    m.add_function(wrap_pyfunction!(encode_interchange, m)?)?;
    m.add_function(wrap_pyfunction!(decode_interchange, m)?)?;
    m.add_class::<Interchange>()?;
    m.add_class::<Message>()?;
    m.add_class::<SegmentView>()?;
    m.add_class::<ElementView>()?;
    m.add_class::<SegmentIterator>()?;
    m.add_class::<MessageIterator>()?;
    Ok(())
}
