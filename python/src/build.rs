//! Building: `Header`, `InterchangeBuilder`, `MessageBuilder`.

use std::sync::{Arc, Mutex, MutexGuard};

use edifact::{
    Charset, EdifactError, Element, InterchangeHeader, MessageIdentifier, OwnedSegment, Party,
    PreparationDateTime, Segment, SyntaxVersion, Year,
};
use pyo3::exceptions::{PyRuntimeError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyInt, PyList, PyString, PyTuple};

use crate::{Family, to_py};

fn write_error(error: &EdifactError) -> PyErr {
    to_py(Family::Write, error, None)
}

/// A syntax version as Python passes it: `1`–`4` or `"X"`.
#[derive(FromPyObject, Clone)]
pub(crate) enum VersionArg {
    Number(u8),
    Code(String),
}

impl VersionArg {
    pub(crate) const DEFAULT: Self = Self::Number(3);

    pub(crate) fn resolve(&self) -> PyResult<SyntaxVersion> {
        let code = match self {
            Self::Number(number) => number.to_string(),
            Self::Code(code) => code.clone(),
        };
        SyntaxVersion::from_code(&code).ok_or_else(|| {
            PyValueError::new_err(format!(
                "syntax_version is 1 to 4 or \"X\", not {}",
                crate::escape(&code)
            ))
        })
    }
}

/// `version` as Python reads it: an int for 1–4, `"X"` for X.
pub(crate) fn version_object(py: Python<'_>, version: SyntaxVersion) -> PyResult<Py<PyAny>> {
    Ok(match version.code().parse::<u8>() {
        Ok(number) => number.into_pyobject(py)?.into_any().unbind(),
        Err(_) => version.code().into_pyobject(py)?.into_any().unbind(),
    })
}

/// Year, then month, day, hour and minute, of a `datetime`.
pub(crate) fn date_fields(prepared: &Bound<'_, PyAny>) -> PyResult<(u16, [u8; 4])> {
    let datetime = prepared.py().import("datetime")?.getattr("datetime")?;
    if !prepared.is_instance(&datetime)? {
        return Err(PyTypeError::new_err(format!(
            "prepared is a datetime, not {}",
            prepared.get_type().name()?
        )));
    }
    let field = |name: &str| -> PyResult<u8> { prepared.getattr(name)?.extract() };
    Ok((
        prepared.getattr("year")?.extract()?,
        [
            field("month")?,
            field("day")?,
            field("hour")?,
            field("minute")?,
        ],
    ))
}

fn party(id: String, qualifier: Option<String>) -> Party {
    let party = Party::new(id);
    match qualifier {
        Some(qualifier) => party.with_qualifier(qualifier),
        None => party,
    }
}

/// The interchange header (`UNB`): read from input, or written by a builder.
#[pyclass(module = "edifact", frozen)]
#[derive(Clone)]
pub(crate) struct Header(pub(crate) InterchangeHeader);

#[pymethods]
impl Header {
    #[new]
    #[pyo3(signature = (*, sender, recipient, control_ref, prepared, charset="UNOC", syntax_version=VersionArg::DEFAULT, sender_qualifier=None, recipient_qualifier=None, test=false), text_signature = "(*, sender, recipient, control_ref, prepared, charset=\"UNOC\", syntax_version=3, sender_qualifier=None, recipient_qualifier=None, test=False)")]
    #[allow(clippy::too_many_arguments)]
    fn new(
        sender: String,
        recipient: String,
        control_ref: String,
        prepared: &Bound<'_, PyAny>,
        charset: &str,
        syntax_version: VersionArg,
        sender_qualifier: Option<String>,
        recipient_qualifier: Option<String>,
        test: bool,
    ) -> PyResult<Self> {
        let (year, [month, day, hour, minute]) = date_fields(prepared)?;
        let version = syntax_version.resolve()?;
        // Versions 1 to 3 write a two-digit year (DE 0017 n6).
        let stamp = if matches!(version, SyntaxVersion::V4 | SyntaxVersion::X) {
            PreparationDateTime::new(year, month, day, hour, minute)
        } else {
            PreparationDateTime::from_two_digit_year((year % 100) as u8, month, day, hour, minute)
        }
        .map_err(|error| to_py(Family::Usage, &error, None))?;
        let charset = Charset::from_syntax_identifier(charset)
            .map_err(|error| to_py(Family::Usage, &error, None))?;
        let header = InterchangeHeader::new(
            charset,
            version,
            party(sender, sender_qualifier),
            party(recipient, recipient_qualifier),
            stamp,
            control_ref,
        )
        .with_test_indicator(test);
        Ok(Self(header))
    }

    #[getter]
    fn sender(&self) -> &str {
        &self.0.sender.id
    }
    #[getter]
    fn sender_qualifier(&self) -> Option<&str> {
        self.0.sender.qualifier.as_deref()
    }
    #[getter]
    fn recipient(&self) -> &str {
        &self.0.recipient.id
    }
    #[getter]
    fn recipient_qualifier(&self) -> Option<&str> {
        self.0.recipient.qualifier.as_deref()
    }
    #[getter]
    fn control_ref(&self) -> &str {
        &self.0.control_ref
    }
    /// The syntax identifier, e.g. `"UNOC"`.
    #[getter]
    fn charset(&self) -> &'static str {
        self.0.charset.syntax_identifier()
    }
    /// `1`–`4`, or `"X"`.
    #[getter]
    fn syntax_version(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        version_object(py, self.0.syntax_version)
    }
    #[getter]
    fn test(&self) -> bool {
        self.0.test_indicator
    }

    /// The preparation date and time, to the minute. A two-digit year (syntax
    /// versions 1 to 3) from 88 on is 19xx, any other 20xx: ISO 9735 dates
    /// from 1988.
    #[getter]
    fn prepared<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let century = match self.0.prepared.year() {
            Year::TwoDigit(88..) => 19,
            _ => 20,
        };
        let stamp = self
            .0
            .prepared
            .with_century(century)
            .map_err(|error| to_py(Family::Validation, &error, None))?;
        let Year::Full(year) = stamp.year() else {
            return Err(PyRuntimeError::new_err("a resolved year has a century"));
        };
        py.import("datetime")?.getattr("datetime")?.call1((
            year,
            stamp.month(),
            stamp.day(),
            stamp.hour(),
            stamp.minute(),
        ))
    }

    /// Equal in every position of the `UNB`.
    fn __eq__(&self, other: &Self) -> bool {
        self.0 == other.0
    }

    fn __hash__(&self) -> u64 {
        crate::hash_of(&self.0)
    }

    fn __reduce__<'py>(&self, py: Python<'py>) -> PyResult<(Bound<'py, PyAny>, (String,))> {
        let rebuild = py.import("edifact._native")?.getattr("_header")?;
        let json = serde_json::to_string(&self.0)
            .map_err(|error| PyValueError::new_err(error.to_string()))?;
        Ok((rebuild, (json,)))
    }

    fn __repr__(&self) -> String {
        format!(
            "<Header {} -> {} ref {} {}:{}>",
            crate::escape(self.sender()),
            crate::escape(self.recipient()),
            crate::escape(self.control_ref()),
            self.charset(),
            self.0.syntax_version
        )
    }
}

/// Rebuild a header from its pickled form.
#[pyfunction]
fn _header(json: &str) -> PyResult<Header> {
    serde_json::from_str(json)
        .map(Header)
        .map_err(|error| PyValueError::new_err(error.to_string()))
}

/// A Python value as one component: `str`, `None`, `int` or `Decimal`, the
/// numbers in plain notation (no exponent, no `NaN`).
fn component(value: &Bound<'_, PyAny>) -> PyResult<String> {
    if value.is_none() {
        return Ok(String::new());
    }
    if let Ok(text) = value.cast::<PyString>() {
        return Ok(text.to_str()?.to_owned());
    }
    if value.is_instance_of::<PyInt>() && !value.is_instance_of::<PyBool>() {
        // `int`'s own text: an enum member's `str` may be its name.
        let int = value.py().get_type::<PyInt>();
        return int.call_method1("__repr__", (value,))?.extract();
    }
    let py = value.py();
    if value.is_instance(&py.import("decimal")?.getattr("Decimal")?)? {
        if !value.call_method0("is_finite")?.extract::<bool>()? {
            return Err(PyValueError::new_err(format!("{value} is not a number")));
        }
        return value.call_method1("__format__", ("f",))?.extract();
    }
    Err(PyTypeError::new_err(format!(
        "a component is str, int, Decimal or None, not {}",
        value.get_type().name()?
    )))
}

/// A Python value as the components of one occurrence.
fn components(value: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    match value.cast::<PyTuple>() {
        Ok(parts) => parts.iter().map(|part| component(&part)).collect(),
        Err(_) => Ok(vec![component(value)?]),
    }
}

/// A Python value as one data element; a list is its repetitions.
fn element(value: &Bound<'_, PyAny>) -> PyResult<edifact::OwnedElement> {
    if let Ok(list) = value.cast::<PyList>() {
        let mut occurrences = list.iter();
        let first = match occurrences.next() {
            Some(first) => components(&first)?,
            None => vec![String::new()],
        };
        let mut element = Element::of(&first).into_owned();
        for occurrence in occurrences {
            element = element.and_repeat(&components(&occurrence)?).into_owned();
        }
        return Ok(element);
    }
    Ok(Element::of(&components(value)?).into_owned())
}

/// What the builders share: the header, finished messages, and why the
/// interchange can no longer be built.
struct State {
    header: InterchangeHeader,
    messages: Vec<Arc<Vec<OwnedSegment>>>,
    /// The message being built, as an error names it.
    open: Option<String>,
    poisoned: Option<&'static str>,
}

/// Build one interchange: `UNB`, the messages, `UNZ` with its count.
#[pyclass(module = "edifact", frozen)]
pub(crate) struct InterchangeBuilder {
    state: Arc<Mutex<State>>,
}

// Errors are converted after the lock is released: making an exception runs
// Python code, which may need the same builder.
fn lock<'a, T: Send>(py: Python<'_>, mutex: &'a Mutex<T>) -> PyResult<MutexGuard<'a, T>> {
    crate::lock(py, mutex).ok_or_else(|| PyRuntimeError::new_err("the builder failed earlier"))
}

/// Why the interchange takes no message and cannot be built.
enum Unusable {
    Poisoned(&'static str),
    Open(String),
}

impl State {
    fn check(&self) -> Result<(), Unusable> {
        if let Some(reason) = self.poisoned {
            return Err(Unusable::Poisoned(reason));
        }
        match &self.open {
            Some(message) => Err(Unusable::Open(message.clone())),
            None => Ok(()),
        }
    }
}

impl From<Unusable> for PyErr {
    fn from(reason: Unusable) -> Self {
        match reason {
            Unusable::Poisoned(reason) => write_error(&EdifactError::WriterPoisoned { reason }),
            Unusable::Open(message) => crate::to_py_saying(
                Family::Write,
                &EdifactError::InvalidEventSequence {
                    message: "a message is still open",
                },
                &format!("{message} is still open; build it in a `with` block, which closes it"),
            ),
        }
    }
}

#[pymethods]
impl InterchangeBuilder {
    #[new]
    fn new(header: &Header) -> Self {
        let state = State {
            header: header.0.clone(),
            messages: Vec::new(),
            open: None,
            poisoned: None,
        };
        Self {
            state: Arc::new(Mutex::new(state)),
        }
    }

    /// Start message `reference` of `type`: `"ORDERS:D:96A:UN"`, then as
    /// optional parts the association code, the code list version and the
    /// sub-function; use it as a context manager.
    fn message(&self, py: Python<'_>, reference: &str, r#type: &str) -> PyResult<MessageBuilder> {
        let usable = lock(py, &self.state)?.check();
        usable?;
        let parts: Vec<&str> = r#type.split(':').collect();
        let [name, version, release, agency, ref optional @ ..] = *parts.as_slice() else {
            return Err(bad_type(r#type));
        };
        if optional.len() > 3 {
            return Err(bad_type(r#type));
        }
        let part = |index: usize| optional.get(index).copied().unwrap_or("");
        let id = MessageIdentifier::new(reference, name, version, release, agency)
            .with_association_code(part(0))
            .with_code_list_version(part(1))
            .with_sub_function(part(2));
        let (syntax_version, charset) = {
            let state = lock(py, &self.state)?;
            (state.header.syntax_version, state.header.charset)
        };
        let builder = edifact::MessageBuilder::new(id)
            .and_then(|builder| {
                builder.with_service_string_advice(
                    edifact::ServiceStringAdvice::for_syntax_version(Some(syntax_version)),
                )
            })
            .map_err(|error| write_error(&error))?
            .with_charset(charset);
        let opened = {
            let mut state = lock(py, &self.state)?;
            let usable = state.check();
            if usable.is_ok() {
                state.open = Some(format!(
                    "message \"{}\" ({})",
                    crate::escape(reference),
                    crate::escape(r#type)
                ));
            }
            usable
        };
        opened?;
        Ok(MessageBuilder {
            state: self.state.clone(),
            draft: Mutex::new(Draft {
                builder: Some(builder),
                entered: false,
            }),
        })
    }

    /// The interchange bytes. Nothing is produced when a message failed.
    fn build<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        let ready = {
            let state = lock(py, &self.state)?;
            state
                .check()
                .map(|()| (state.header.clone(), state.messages.clone()))
        };
        let (header, messages) = ready?;
        // Copying the messages is most of the work: it runs without the GIL too.
        let bytes = py
            .detach(|| {
                let mut builder = edifact::InterchangeBuilder::new(header);
                for message in &messages {
                    builder = builder.message_segments(message.to_vec());
                }
                builder.build()
            })
            .map_err(|error| write_error(&error))?;
        Ok(PyBytes::new(py, &bytes))
    }
}

struct Draft {
    /// `None` once the message is finished or discarded.
    builder: Option<edifact::MessageBuilder>,
    entered: bool,
}

/// One message in the making; `UNH` and `UNT` are written for you.
#[pyclass(module = "edifact", frozen)]
pub(crate) struct MessageBuilder {
    state: Arc<Mutex<State>>,
    draft: Mutex<Draft>,
}

const FINISHED: EdifactError = EdifactError::InvalidEventSequence {
    message: "the message is finished; start another with InterchangeBuilder.message",
};

#[pymethods]
impl MessageBuilder {
    /// Append segment `tag`; each value is one data element: `str`, `int`,
    /// `Decimal`, `None` (empty), a tuple of components, or a list of
    /// repetitions.
    #[pyo3(signature = (tag, *values))]
    fn segment(&self, py: Python<'_>, tag: &str, values: &Bound<'_, PyTuple>) -> PyResult<()> {
        let elements = values
            .iter()
            .map(|value| element(&value))
            .collect::<PyResult<Vec<_>>>()?;
        let segment = Segment::new(tag.to_owned(), elements);
        let written = match &mut lock(py, &self.draft)?.builder {
            Some(builder) => builder.write_segment(&segment),
            None => Err(FINISHED),
        };
        written.map_err(|error| write_error(&error))
    }

    fn __enter__(slf: PyRef<'_, Self>) -> PyResult<PyRef<'_, Self>> {
        let refusal = {
            let mut draft = lock(slf.py(), &slf.draft)?;
            if draft.builder.is_none() {
                Some(FINISHED)
            } else if std::mem::replace(&mut draft.entered, true) {
                Some(EdifactError::InvalidEventSequence {
                    message: "the message's `with` block is already open",
                })
            } else {
                None
            }
        };
        match refusal {
            Some(error) => Err(write_error(&error)),
            None => Ok(slf),
        }
    }

    /// Finish the message, or discard it and refuse to build when the block
    /// raised.
    #[pyo3(signature = (exc_type, _exc_value, _traceback))]
    fn __exit__(
        &self,
        py: Python<'_>,
        exc_type: Option<&Bound<'_, PyAny>>,
        _exc_value: Option<&Bound<'_, PyAny>>,
        _traceback: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<bool> {
        let Some(builder) = lock(py, &self.draft)?.builder.take() else {
            return Ok(false);
        };
        let raised = exc_type.is_some_and(|exc| !exc.is_none());
        let finished = {
            let mut state = lock(py, &self.state)?;
            state.open = None;
            if raised {
                state.poisoned = Some("a message block raised; the interchange is incomplete");
                Ok(())
            } else {
                match builder.finish() {
                    Ok(segments) => {
                        state.messages.push(Arc::new(segments));
                        Ok(())
                    }
                    Err(error) => {
                        state.poisoned = Some("a message could not be finished");
                        Err(error)
                    }
                }
            }
        };
        finished
            .map(|()| false)
            .map_err(|error| write_error(&error))
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Header>()?;
    // Private: set, not added, so `__all__` does not list it.
    m.setattr("_header", wrap_pyfunction!(_header, m)?)?;
    m.add_class::<InterchangeBuilder>()?;
    m.add_class::<MessageBuilder>()?;
    Ok(())
}

fn bad_type(given: &str) -> PyErr {
    PyValueError::new_err(format!(
        "type is \"TYPE:VERSION:RELEASE:AGENCY\", optionally followed by the association code, \
         the code list version and the sub-function, not \"{}\"",
        crate::escape(given)
    ))
}
