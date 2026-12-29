//! Reading: `parse`, `iter_segments`, `iter_messages` and the read-only views.
//!
//! A parsed interchange is one buffer and one vector of segments that borrow
//! from it ([`Parsed`]). Every Python view holds that pair by `Arc` plus an
//! index; strings are made when Python asks for them.

use std::borrow::Cow;
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use edifact::{EdifactError, OwnedSegment, ReaderConfig, Segment, ServiceStringAdvice};
use pyo3::exceptions::{PyRuntimeError, PyTypeError};
use pyo3::prelude::*;
use pyo3::pybacked::{PyBackedBytes, PyBackedStr};
use pyo3::types::{PyByteArray, PyBytes, PyDict, PyList, PyMemoryView, PyString, PyTuple};
use self_cell::self_cell;

use crate::decode::{Decoder, DecodingReader};
use crate::{Exclusive, Family, Limits, config, to_py};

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

/// Parse `owner`, decoding it to UTF-8 first when `decode` is set. A `str` is
/// text already.
pub(crate) fn parse_bytes(
    py: Python<'_>,
    owner: Owner,
    config: ReaderConfig,
    decode: bool,
) -> PyResult<Arc<Parsed>> {
    let result = py.detach(|| {
        let owner = if decode && !matches!(owner, Owner::Str(_)) {
            match decode_whole(owner.bytes(), config) {
                Ok(Cow::Borrowed(_)) => owner,
                Ok(Cow::Owned(decoded)) => Owner::Owned(decoded),
                Err(failed) => return Err(failed),
            }
        } else {
            owner
        };
        parse_owner(owner, config)
    });
    match result {
        Ok(parsed) => Ok(Arc::new(parsed)),
        Err(failed) => {
            let error = to_py(Family::Parse, &failed.1, Some(failed.0.bytes()));
            if let Some(hint) = path_hint(&failed.0) {
                error.value(py).call_method1("add_note", (hint,))?;
            }
            Err(error)
        }
    }
}

/// `input` decoded, or the first fault `FeedParser` meets in it: a limit or
/// syntax fault may come before the byte that does not decode.
fn decode_whole(
    input: &[u8],
    config: ReaderConfig,
) -> Result<Cow<'_, [u8]>, Box<(Owner, EdifactError)>> {
    let mut decoder = Decoder::new(true);
    let (text, mut error) = decoder.push(input);
    let mut text = text;
    if error.is_none() && decoder.held() > 0 {
        (text, error) = decoder.finish();
    }
    let Some(error) = error else {
        return Ok(text);
    };
    let mut parser = edifact::FeedParser::with_config(config);
    match parser.feed(&text).find_map(Result::err) {
        Some(earlier) => Err(Box::new((Owner::Owned(text.into_owned()), earlier))),
        None => Err(Box::new((Owner::Owned(input.to_vec()), error))),
    }
}

/// A note for text that looks like a file name: `parse` reads a `str` as text.
pub(crate) fn path_hint(owner: &Owner) -> Option<String> {
    let Owner::Str(text) = owner else { return None };
    let name = text.len() < 1024 && !text.is_empty() && !text.contains(['+', '\'', '\n']);
    name.then(|| {
        format!(
            "a str is read as EDIFACT text; to read a file, pass pathlib.Path({:?})",
            crate::escape(text)
        )
    })
}

/// Parse a whole interchange held in memory. Bytes are decoded from the
/// encoding the `UNB` declares unless `decode` is false.
#[pyfunction]
#[pyo3(signature = (data, *, limits=None, decode=true))]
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

/// The text of one occurrence's components.
fn texts<'s>(parts: &'s [(Cow<'_, str>, edifact::Span)]) -> impl Iterator<Item = &'s str> {
    parts.iter().map(|(text, _)| text.as_ref())
}

/// What makes two segments equal: tag and values, not where they stood.
struct Content<'s, 'a>(&'s Segment<'a>);

impl<'b> PartialEq<Content<'_, 'b>> for Content<'_, '_> {
    fn eq(&self, other: &Content<'_, 'b>) -> bool {
        let (a, b) = (self.0, other.0);
        a.tag() == b.tag()
            && a.elements.len() == b.elements.len()
            && a.elements.iter().zip(&b.elements).all(|(a, b)| {
                a.repeat_count() == b.repeat_count()
                    && a.repetitions()
                        .zip(b.repetitions())
                        .all(|(a, b)| texts(a).eq(texts(b)))
            })
    }
}

impl Hash for Content<'_, '_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.tag().hash(state);
        for element in &self.0.elements {
            for parts in element.repetitions() {
                parts.len().hash(state);
                texts(parts).for_each(|text| text.hash(state));
            }
        }
    }
}

/// The segments of `a` and `b`, equal one by one.
fn same_segments(a: &[Segment<'_>], b: &[Segment<'_>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Content(a) == Content(b))
}

fn hash_segments(segments: &[Segment<'_>]) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    segments.iter().for_each(|s| Content(s).hash(&mut hasher));
    hasher.finish()
}

/// Rebuild a segment view from its pickled parts.
#[pyfunction]
fn _segment(tag: String, elements: Vec<Vec<Vec<String>>>, span: (usize, usize)) -> SegmentView {
    let elements = elements
        .into_iter()
        .map(|repetitions| {
            let mut repetitions = repetitions.into_iter();
            let first = repetitions.next().unwrap_or_default();
            repetitions.fold(edifact::Element::of(&first), |element, parts| {
                element.and_repeat(&parts)
            })
        })
        .collect();
    let mut segment = Segment::new(tag, elements);
    segment.span = edifact::Span::new(span.0, span.1);
    SegmentView {
        at: SegRef::Owned(Arc::new(vec![segment]), 0),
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
            repetition: None,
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
                repetition: None,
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

    /// Equal tag and values; the position in the input does not count.
    fn __eq__(&self, other: &Self) -> PyResult<bool> {
        self.at
            .with(|a| other.at.with(|b| Content(a) == Content(b)))?
    }

    fn __hash__(&self) -> PyResult<u64> {
        self.at.with(|segment| crate::hash_of(&Content(segment)))
    }

    #[allow(clippy::type_complexity)]
    fn __reduce__<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<(
        Bound<'py, PyAny>,
        (String, Vec<Vec<Vec<String>>>, (usize, usize)),
    )> {
        let rebuild = py.import("edifact._native")?.getattr("_segment")?;
        let parts = self.at.with(|segment| {
            let elements = segment
                .elements
                .iter()
                .map(|element| {
                    element
                        .repetitions()
                        .map(|parts| texts(parts).map(str::to_owned).collect())
                        .collect()
                })
                .collect();
            (segment.tag().to_owned(), elements, span_tuple(segment.span))
        })?;
        Ok((rebuild, parts))
    }
}

/// One data element: its components, and its repetitions when it repeats.
#[pyclass(module = "edifact", frozen, name = "Element")]
pub(crate) struct ElementView {
    at: SegRef,
    element: usize,
    /// One occurrence of a repeating element; `None` is the whole element,
    /// read through its first.
    repetition: Option<usize>,
}

impl ElementView {
    fn view(&self, repetition: Option<usize>) -> Self {
        Self {
            at: self.at.clone(),
            element: self.element,
            repetition,
        }
    }

    /// The components of every occurrence this view stands for.
    fn content(&self) -> PyResult<Vec<Vec<String>>> {
        if self.repetition.is_some() {
            return Ok(vec![self.components_of()?]);
        }
        self.at.with(|segment| {
            segment
                .elements
                .get(self.element)
                .into_iter()
                .flat_map(edifact::Element::repetitions)
                .map(|parts| texts(parts).map(str::to_owned).collect())
                .collect()
        })
    }

    fn components_of(&self) -> PyResult<Vec<String>> {
        self.at.with(|segment| {
            segment
                .elements
                .get(self.element)
                .and_then(|element| element.repetition(self.repetition.unwrap_or(0)))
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
        if self.repetition.is_some() {
            return Ok(vec![self.view(self.repetition)]);
        }
        let count = self.at.with(|segment| {
            segment
                .elements
                .get(self.element)
                .map_or(0, edifact::Element::repeat_count)
        })?;
        Ok((0..count)
            .map(|repetition| self.view(Some(repetition)))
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

    /// Equal components in every occurrence.
    fn __eq__(&self, other: &Self) -> PyResult<bool> {
        Ok(self.content()? == other.content()?)
    }

    fn __hash__(&self) -> PyResult<u64> {
        Ok(crate::hash_of(&self.content()?))
    }
}

/// Consecutive segments, by where the first one lives.
#[derive(Clone)]
enum Window {
    Doc(Arc<Parsed>, Range<usize>),
    Owned(Arc<Vec<OwnedSegment>>),
}

/// The segments of one message, from its `UNH` to its `UNT`.
#[pyclass(module = "edifact", frozen, from_py_object)]
#[derive(Clone)]
pub(crate) struct Message {
    window: Window,
}

impl Message {
    /// `f` over the message's segments.
    pub(crate) fn with_slice<R>(
        &self,
        f: impl for<'s, 'a> FnOnce(&'s [Segment<'a>]) -> R,
    ) -> PyResult<R> {
        match &self.window {
            Window::Doc(doc, range) => {
                doc.with_segments(|segments| segments.get(range.clone()).map(f))
            }
            Window::Owned(segments) => Some(f(segments)),
        }
        .ok_or_else(|| PyRuntimeError::new_err("message range out of range"))
    }

    fn len(&self) -> usize {
        match &self.window {
            Window::Doc(_, range) => range.len(),
            Window::Owned(segments) => segments.len(),
        }
    }

    fn view(&self, i: usize) -> SegmentView {
        SegmentView {
            at: match &self.window {
                Window::Doc(doc, range) => SegRef::Doc(doc.clone(), range.start + i),
                Window::Owned(segments) => SegRef::Owned(segments.clone(), i),
            },
        }
    }

    /// `f` over `UNH`, or `R::default()` for an empty message.
    fn with_unh<R: Default>(
        &self,
        f: impl for<'s, 'a> FnOnce(&'s Segment<'a>) -> R,
    ) -> PyResult<R> {
        self.with_slice(|segments| segments.first().map(f).unwrap_or_default())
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

    /// The message ends with its `UNT`; one cut short ends where the next
    /// message, the trailer or the input does.
    #[getter]
    fn complete(&self) -> PyResult<bool> {
        self.with_slice(|segments| segments.last().is_some_and(|last| last.tag() == "UNT"))
    }

    #[getter]
    fn span(&self) -> PyResult<(usize, usize)> {
        self.with_slice(|segments| {
            (
                segments.first().map_or(0, |segment| segment.span.start),
                segments.last().map_or(0, |segment| segment.span.end),
            )
        })
    }

    fn __len__(&self) -> usize {
        self.len()
    }

    /// Position of the first segment equal to `value`.
    #[pyo3(signature = (value, start=0, stop=None))]
    fn index(
        &self,
        value: &Bound<'_, PyAny>,
        start: isize,
        stop: Option<isize>,
    ) -> PyResult<usize> {
        let Ok(value) = value.cast::<SegmentView>() else {
            return Err(crate::not_found("sequence"));
        };
        let value = value.get();
        value
            .at
            .with(|value| self.with_slice(|segments| position_of(segments, value, start, stop)))??
            .ok_or_else(|| crate::not_found("sequence"))
    }

    /// How many segments equal `value`.
    fn count(&self, value: &Bound<'_, PyAny>) -> PyResult<usize> {
        let Ok(value) = value.cast::<SegmentView>() else {
            return Ok(0);
        };
        let value = value.get();
        value
            .at
            .with(|value| self.with_slice(|segments| occurrences(segments, value)))?
    }

    fn __eq__(&self, other: &Self) -> PyResult<bool> {
        self.with_slice(|a| other.with_slice(|b| same_segments(a, b)))?
    }

    fn __hash__(&self) -> PyResult<u64> {
        self.with_slice(hash_segments)
    }

    fn __getitem__(&self, py: Python<'_>, key: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        match crate::index(key, self.len(), "message")? {
            crate::Index::One(i) => Ok(Py::new(py, self.view(i))?.into_any()),
            crate::Index::Many(picked) => {
                let views = picked.into_iter().map(|i| self.view(i));
                Ok(PyList::new(py, views)?.into_any().unbind())
            }
        }
    }

    fn __repr__(&self) -> PyResult<String> {
        Ok(format!(
            "<Message {} {} ({} segments)>",
            crate::escape(&self.reference()?),
            crate::escape(&self.r#type()?),
            self.len()
        ))
    }
}

/// The first segment equal to `value` within `start..stop`.
fn position_of(
    segments: &[Segment<'_>],
    value: &Segment<'_>,
    start: isize,
    stop: Option<isize>,
) -> Option<usize> {
    crate::find(segments.len(), start, stop, |i| {
        segments
            .get(i)
            .is_some_and(|segment| Content(segment) == Content(value))
    })
}

fn occurrences(segments: &[Segment<'_>], value: &Segment<'_>) -> usize {
    segments
        .iter()
        .filter(|segment| Content(segment) == Content(value))
        .count()
}

/// The messages of `segments`: from each `UNH` through its `UNT`, or to the
/// next envelope segment when there is none.
fn message_ranges(segments: &[Segment<'_>]) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut open = None;
    for (index, segment) in segments.iter().enumerate() {
        match segment.tag() {
            "UNH" | "UNG" | "UNE" | "UNZ" => {
                ranges.extend(open.take().map(|start| start..index));
                if segment.tag() == "UNH" {
                    open = Some(index);
                }
            }
            "UNT" => ranges.extend(open.take().map(|start| start..index + 1)),
            _ => {}
        }
    }
    ranges.extend(open.map(|start| start..segments.len()));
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

    /// Every message, in order; one without its `UNT` is not `complete`.
    #[getter]
    fn messages(&self) -> Vec<Message> {
        self.doc
            .with_segments(message_ranges)
            .into_iter()
            .map(|range| Message {
                window: Window::Doc(self.doc.clone(), range),
            })
            .collect()
    }

    /// The six service characters in effect, in `UNA` order.
    #[getter]
    fn service_chars(&self) -> String {
        self.doc.ssa().to_bytes().map(char::from).iter().collect()
    }

    /// Validate envelope, syntax and charset; with `directory`, its tables;
    /// with `guide` (one or several), every message a guide matches.
    #[pyo3(signature = (*, directory=None, guide=None))]
    fn validate(
        &self,
        py: Python<'_>,
        directory: Option<&crate::validate::Directory>,
        guide: Option<crate::guide::Guides<'_>>,
    ) -> crate::validate::Report {
        let guides = guide.map(|guide| guide.list()).unwrap_or_default();
        crate::validate::validate(py, &self.doc, directory, guides)
    }

    /// Position of the first segment equal to `value`.
    #[pyo3(signature = (value, start=0, stop=None))]
    fn index(
        &self,
        value: &Bound<'_, PyAny>,
        start: isize,
        stop: Option<isize>,
    ) -> PyResult<usize> {
        let Ok(value) = value.cast::<SegmentView>() else {
            return Err(crate::not_found("sequence"));
        };
        let value = value.get();
        value
            .at
            .with(|value| {
                self.doc
                    .with_segments(|segments| position_of(segments, value, start, stop))
            })?
            .ok_or_else(|| crate::not_found("sequence"))
    }

    /// How many segments equal `value`.
    fn count(&self, value: &Bound<'_, PyAny>) -> PyResult<usize> {
        let Ok(value) = value.cast::<SegmentView>() else {
            return Ok(0);
        };
        let value = value.get();
        value.at.with(|value| {
            self.doc
                .with_segments(|segments| occurrences(segments, value))
        })
    }

    fn __eq__(&self, other: &Self) -> bool {
        self.doc
            .with_segments(|a| other.doc.with_segments(|b| same_segments(a, b)))
    }

    fn __hash__(&self) -> u64 {
        self.doc.with_segments(hash_segments)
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

/// The exception a file object raised, kept until the iterator can raise it.
type Raised = Arc<Mutex<Option<PyErr>>>;

/// A Python binary file object as `Read`.
///
/// `read1` where the object has it: it returns what is available, so a pipe
/// or socket yields its segments as they arrive.
struct PyReader {
    file: Py<PyAny>,
    method: &'static str,
    raised: Raised,
}

/// Bytes asked of a file object per call: each call takes the GIL.
const PY_READ_CHUNK: usize = 1 << 20;

impl PyReader {
    fn chunk(&self, py: Python<'_>, len: usize) -> PyResult<PyBackedBytes> {
        let chunk = self.file.call_method1(py, self.method, (len,))?;
        let chunk = chunk.bind(py);
        if chunk.is_instance_of::<PyString>() {
            return Err(PyTypeError::new_err(
                "the file object returned str: open it in binary mode",
            ));
        }
        Ok(chunk.extract::<PyBackedBytes>()?)
    }
}

impl Read for PyReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        Python::attach(|py| {
            let bytes = self.chunk(py, buf.len()).map_err(|error| {
                if let Some(mut raised) = crate::lock(py, &self.raised) {
                    *raised = Some(error);
                }
                std::io::Error::other("the file object raised")
            })?;
            let n = bytes.len().min(buf.len());
            if let (Some(into), Some(from)) = (buf.get_mut(..n), bytes.get(..n)) {
                into.copy_from_slice(from);
            }
            Ok(n)
        })
    }
}

/// What an iterator raises for `error`: the file object's own exception, an
/// `OSError` for a file read here, else a `ParseError`.
fn stream_error(py: Python<'_>, error: &EdifactError, raised: &Raised) -> PyErr {
    if let Some(error) = crate::lock(py, raised).and_then(|mut raised| raised.take()) {
        return error;
    }
    match error {
        EdifactError::Io(error) => {
            let error = error.inner();
            match error.raw_os_error() {
                Some(code) => std::io::Error::from_raw_os_error(code).into(),
                None => std::io::Error::new(error.kind(), error.to_string()).into(),
            }
        }
        _ => to_py(Family::Parse, error, None),
    }
}

/// The reader for a stream argument: a path opened in Rust, or a file object.
fn reader_of(
    source: &Bound<'_, PyAny>,
    decode: bool,
    raised: &Raised,
) -> PyResult<Box<dyn Read + Send>> {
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
                raised: raised.clone(),
            },
        ))
    } else if let Ok(path) = source.extract::<PathBuf>() {
        Box::new(std::fs::File::open(path)?)
    } else {
        return Err(PyTypeError::new_err(
            "a stream is a binary file object or a path",
        ));
    };
    Ok(if decode {
        Box::new(DecodingReader::new(reader))
    } else {
        reader
    })
}

type SegmentStream = Box<dyn Iterator<Item = Result<OwnedSegment, EdifactError>> + Send>;

/// Segments read one at a time; memory is one segment and a read buffer.
#[pyclass(module = "edifact", frozen)]
pub(crate) struct SegmentIterator {
    inner: Exclusive<SegmentStream>,
    raised: Raised,
}

#[pymethods]
impl SegmentIterator {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(&self, py: Python<'_>) -> PyResult<Option<SegmentView>> {
        // A segment is bounded and short work: releasing the GIL per segment
        // costs more than it saves. The file object's `read` releases it.
        match self.inner.with(py, Iterator::next)? {
            Some(Ok(segment)) => Ok(Some(SegmentView {
                at: SegRef::Owned(Arc::new(vec![segment]), 0),
            })),
            Some(Err(error)) => Err(stream_error(py, &error, &self.raised)),
            None => Ok(None),
        }
    }
}

/// Stream the segments of `source` within `limits`.
#[pyfunction]
#[pyo3(signature = (source, *, limits=None, decode=true))]
fn iter_segments(
    source: &Bound<'_, PyAny>,
    limits: Option<&Limits>,
    decode: bool,
) -> PyResult<SegmentIterator> {
    let raised = Raised::default();
    let reader = reader_of(source, decode, &raised)?;
    let stream: SegmentStream = Box::new(edifact::from_reader_with_config(reader, config(limits)));
    Ok(SegmentIterator {
        inner: Exclusive::new(stream),
        raised,
    })
}

type MessageStream =
    Box<dyn Iterator<Item = Result<edifact::OwnedMessageWindow, EdifactError>> + Send>;

/// Messages read one at a time; memory is one message.
#[pyclass(module = "edifact", frozen)]
pub(crate) struct MessageIterator {
    inner: Exclusive<MessageStream>,
    raised: Raised,
}

#[pymethods]
impl MessageIterator {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(&self, py: Python<'_>) -> PyResult<Option<Message>> {
        match self.inner.with(py, |inner| py.detach(|| inner.next()))? {
            Some(Ok(window)) => Ok(Some(Message {
                window: Window::Owned(Arc::new(window.segments)),
            })),
            Some(Err(error)) => Err(stream_error(py, &error, &self.raised)),
            None => Ok(None),
        }
    }
}

/// Stream the `UNH`…`UNT` messages of `source` within `limits`.
#[pyfunction]
#[pyo3(signature = (source, *, limits=None, decode=true))]
fn iter_messages(
    source: &Bound<'_, PyAny>,
    limits: Option<&Limits>,
    decode: bool,
) -> PyResult<MessageIterator> {
    let raised = Raised::default();
    let reader = reader_of(source, decode, &raised)?;
    let stream: MessageStream = Box::new(edifact::message_windows_from_reader_with_config(
        reader,
        config(limits),
    ));
    Ok(MessageIterator {
        inner: Exclusive::new(stream),
        raised,
    })
}

// ── feed parser ────────────────────────────────────────────────────────────

/// A decoder in front of the crate's push parser.
struct Feed {
    decoder: Decoder,
    parser: edifact::FeedParser,
    /// A decoding error: raised once the segments before it are taken.
    error: Option<EdifactError>,
    ended: bool,
}

impl Feed {
    fn push(&mut self, bytes: &[u8]) {
        if self.is_closed() {
            return;
        }
        let (text, error) = self.decoder.push(bytes);
        let _queued = self.parser.feed(&text);
        self.error = error;
    }

    fn finish(&mut self) {
        if self.is_closed() {
            return;
        }
        let (text, error) = self.decoder.finish();
        let _queued = self.parser.feed(&text);
        if error.is_none() {
            let _queued = self.parser.finish();
        }
        self.error = error;
    }

    fn next(&mut self) -> Option<Result<OwnedSegment, EdifactError>> {
        if self.ended {
            return None;
        }
        // Feeding nothing hands out what is queued.
        let next = self
            .parser
            .feed(&[])
            .next()
            .or_else(|| self.error.take().map(Err));
        self.ended = matches!(next, Some(Err(_)));
        next
    }

    fn is_closed(&self) -> bool {
        self.ended || self.error.is_some() || self.parser.is_finished()
    }

    fn buffered(&self) -> usize {
        self.decoder.held() + self.parser.buffered()
    }
}

/// Bytes pushed as they arrive; segments handed out as they complete.
#[pyclass(module = "edifact", frozen)]
pub(crate) struct FeedParser {
    inner: Arc<Mutex<Feed>>,
}

#[pymethods]
impl FeedParser {
    #[new]
    #[pyo3(signature = (*, limits=None, decode=true))]
    fn new(limits: Option<&Limits>, decode: bool) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Feed {
                decoder: Decoder::new(decode),
                parser: edifact::FeedParser::with_config(config(limits)),
                error: None,
                ended: false,
            })),
        }
    }

    /// Add `data` and return the segments it completes.
    #[pyo3(signature = (data, /))]
    fn feed(&self, py: Python<'_>, data: &Bound<'_, PyAny>) -> PyResult<FeedIterator> {
        let bytes: Cow<'_, [u8]> = if let Ok(bytes) = data.cast::<PyBytes>() {
            Cow::Borrowed(bytes.as_bytes())
        } else if let Ok(array) = data.cast::<PyByteArray>() {
            Cow::Owned(array.to_vec())
        } else if data.cast::<PyMemoryView>().is_ok() {
            let bytes = data.call_method0("tobytes")?.extract::<PyBackedBytes>()?;
            Cow::Owned(bytes.to_vec())
        } else {
            return Err(PyTypeError::new_err(
                "feed takes bytes, bytearray or memoryview",
            ));
        };
        self.lock(py)?.push(&bytes);
        Ok(self.iterator())
    }

    /// End the input and return the remaining segments.
    fn close(&self, py: Python<'_>) -> PyResult<FeedIterator> {
        self.lock(py)?.finish();
        Ok(self.iterator())
    }

    /// The input ended, or an error ended it.
    #[getter]
    fn closed(&self, py: Python<'_>) -> PyResult<bool> {
        Ok(self.lock(py)?.is_closed())
    }

    /// Bytes held that are not yet part of a segment handed out.
    #[getter]
    fn buffered(&self, py: Python<'_>) -> PyResult<usize> {
        Ok(self.lock(py)?.buffered())
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let feed = self.lock(py)?;
        Ok(format!(
            "<FeedParser buffered={} closed={}>",
            feed.buffered(),
            if feed.is_closed() { "True" } else { "False" }
        ))
    }
}

fn lock_feed<'a>(py: Python<'_>, feed: &'a Mutex<Feed>) -> PyResult<MutexGuard<'a, Feed>> {
    crate::lock(py, feed).ok_or_else(|| PyRuntimeError::new_err("the parser failed earlier"))
}

impl FeedParser {
    fn lock(&self, py: Python<'_>) -> PyResult<MutexGuard<'_, Feed>> {
        lock_feed(py, &self.inner)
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
    parser: Arc<Mutex<Feed>>,
}

#[pymethods]
impl FeedIterator {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(&self, py: Python<'_>) -> PyResult<Option<SegmentView>> {
        let next = lock_feed(py, &self.parser)?.next();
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
    // Private: set, not added, so `__all__` does not list it.
    m.setattr("_segment", wrap_pyfunction!(_segment, m)?)?;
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
