//! Building: `Header`, `InterchangeBuilder`, `MessageBuilder`.

use std::sync::Mutex;

use edifact::{
    Charset, EdifactError, Element, InterchangeHeader, MessageIdentifier, OwnedSegment, Party,
    PreparationDateTime, Segment, SyntaxVersion, Year,
};
use pyo3::exceptions::{PyRuntimeError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyList, PyString, PyTuple};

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
        let field = |name: &str| -> PyResult<u16> { prepared.getattr(name)?.extract() };
        let narrow = |value: u16| {
            u8::try_from(value).map_err(|_| PyValueError::new_err("prepared is out of range"))
        };
        let (year, month, day) = (
            field("year")?,
            narrow(field("month")?)?,
            narrow(field("day")?)?,
        );
        let (hour, minute) = (narrow(field("hour")?)?, narrow(field("minute")?)?);
        let version = syntax_version.resolve()?;
        // Versions 1 to 3 write a two-digit year (DE 0017 n6).
        let stamp = if matches!(version, SyntaxVersion::V4 | SyntaxVersion::X) {
            PreparationDateTime::new(year, month, day, hour, minute)
        } else {
            PreparationDateTime::from_two_digit_year(narrow(year % 100)?, month, day, hour, minute)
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
        self.0.is_test()
    }

    /// The preparation date and time. A two-digit year (syntax versions 1
    /// to 3) needs `century`, e.g. `20` for 2026: nothing in the header
    /// says which century it is.
    #[pyo3(signature = (century=None))]
    fn prepared<'py>(&self, py: Python<'py>, century: Option<u16>) -> PyResult<Bound<'py, PyAny>> {
        let stamp = match (self.0.prepared.year(), century) {
            (Year::Full(_), _) => self.0.prepared,
            (Year::TwoDigit(_), Some(century)) => self
                .0
                .prepared
                .with_century(century)
                .map_err(|error| to_py(Family::Validation, &error, None))?,
            (Year::TwoDigit(yy), None) => {
                return Err(PyValueError::new_err(format!(
                    "the header has the two-digit year {yy:02}: pass century="
                )));
            }
            _ => return Err(PyRuntimeError::new_err("unknown year form")),
        };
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

/// A Python value as the components of one occurrence.
fn components(value: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    if value.is_none() {
        return Ok(vec![String::new()]);
    }
    if let Ok(text) = value.cast::<PyString>() {
        return Ok(vec![text.to_str()?.to_owned()]);
    }
    if let Ok(parts) = value.cast::<PyTuple>() {
        return parts
            .iter()
            .map(|part| {
                if part.is_none() {
                    Ok(String::new())
                } else {
                    part.cast::<PyString>()?.to_str().map(str::to_owned)
                }
            })
            .collect();
    }
    Err(PyTypeError::new_err(format!(
        "a value is str, None or a tuple of components, not {}",
        value.get_type().name()?
    )))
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
    messages: Vec<Vec<OwnedSegment>>,
    open: bool,
    poisoned: Option<&'static str>,
}

/// Build one interchange: `UNB`, the messages, `UNZ` with its count.
#[pyclass(module = "edifact", frozen)]
pub(crate) struct InterchangeBuilder {
    state: std::sync::Arc<Mutex<State>>,
}

fn lock(state: &Mutex<State>) -> PyResult<std::sync::MutexGuard<'_, State>> {
    state
        .lock()
        .map_err(|_| PyRuntimeError::new_err("the builder failed earlier"))
}

fn check_usable(state: &State) -> PyResult<()> {
    if let Some(reason) = state.poisoned {
        return Err(write_error(&EdifactError::WriterPoisoned { reason }));
    }
    if state.open {
        return Err(write_error(&EdifactError::InvalidEventSequence {
            message: "a message is still open; leave its `with` block first",
        }));
    }
    Ok(())
}

#[pymethods]
impl InterchangeBuilder {
    #[new]
    fn new(header: &Header) -> Self {
        let state = State {
            header: header.0.clone(),
            messages: Vec::new(),
            open: false,
            poisoned: None,
        };
        Self {
            state: std::sync::Arc::new(Mutex::new(state)),
        }
    }

    /// Start message `reference` of `type` (`"ORDERS:D:96A:UN"`, an
    /// association code as fifth part); use it as a context manager.
    fn message(&self, reference: &str, r#type: &str) -> PyResult<MessageBuilder> {
        let mut state = lock(&self.state)?;
        check_usable(&state)?;
        let parts: Vec<&str> = r#type.split(':').collect();
        let (Some(name), Some(version), Some(release), Some(agency)) =
            (parts.first(), parts.get(1), parts.get(2), parts.get(3))
        else {
            return Err(PyValueError::new_err(format!(
                "type is \"TYPE:VERSION:RELEASE:AGENCY\", not {:?}",
                crate::escape(r#type)
            )));
        };
        let mut id = MessageIdentifier::new(reference, name, version, release, agency);
        if let Some(code) = parts.get(4) {
            id = id.with_association_code(code);
        }
        let version = state.header.syntax_version;
        let builder = edifact::MessageBuilder::new(id)
            .and_then(|builder| {
                builder.with_service_string_advice(
                    edifact::ServiceStringAdvice::for_syntax_version(Some(version)),
                )
            })
            .map_err(|error| write_error(&error))?
            .with_charset(state.header.charset);
        state.open = true;
        Ok(MessageBuilder {
            state: self.state.clone(),
            builder: Mutex::new(Some(builder)),
        })
    }

    /// The interchange bytes. Nothing is produced when a message failed.
    fn build<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        let state = lock(&self.state)?;
        check_usable(&state)?;
        let (header, messages) = (&state.header, &state.messages);
        // Copying the messages is most of the work: it runs without the GIL too.
        let bytes = py
            .detach(|| {
                let mut builder = edifact::InterchangeBuilder::new(header.clone());
                for message in messages {
                    builder = builder.message_segments(message.clone());
                }
                builder.build()
            })
            .map_err(|error| write_error(&error))?;
        Ok(PyBytes::new(py, &bytes))
    }
}

/// One message in the making; `UNH` and `UNT` are written for you.
#[pyclass(module = "edifact", frozen)]
pub(crate) struct MessageBuilder {
    state: std::sync::Arc<Mutex<State>>,
    builder: Mutex<Option<edifact::MessageBuilder>>,
}

#[pymethods]
impl MessageBuilder {
    /// Append segment `tag`; each value is one data element: `str`, `None`
    /// (empty), a tuple of components, or a list of repetitions.
    #[pyo3(signature = (tag, *values))]
    fn segment(&self, tag: &str, values: &Bound<'_, PyTuple>) -> PyResult<()> {
        let elements = values
            .iter()
            .map(|value| element(&value))
            .collect::<PyResult<Vec<_>>>()?;
        let mut builder = self
            .builder
            .lock()
            .map_err(|_| PyRuntimeError::new_err("the builder failed earlier"))?;
        let Some(builder) = builder.as_mut() else {
            return Err(write_error(&EdifactError::InvalidEventSequence {
                message: "the message is finished; start another with InterchangeBuilder.message",
            }));
        };
        builder
            .write_segment(&Segment::new(tag.to_owned(), elements))
            .map_err(|error| write_error(&error))
    }

    fn __enter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    /// Finish the message, or discard it and refuse to build when the block
    /// raised.
    #[pyo3(signature = (exc_type, _exc_value, _traceback))]
    fn __exit__(
        &self,
        exc_type: Option<&Bound<'_, PyAny>>,
        _exc_value: Option<&Bound<'_, PyAny>>,
        _traceback: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<bool> {
        let builder = self
            .builder
            .lock()
            .map_err(|_| PyRuntimeError::new_err("the builder failed earlier"))?
            .take();
        let mut state = lock(&self.state)?;
        state.open = false;
        if exc_type.is_some_and(|exc| !exc.is_none()) {
            state.poisoned = Some("a message block raised; the interchange is incomplete");
            return Ok(false);
        }
        let Some(builder) = builder else {
            return Ok(false);
        };
        match builder.finish() {
            Ok(segments) => {
                state.messages.push(segments);
                Ok(false)
            }
            Err(error) => {
                state.poisoned = Some("a message could not be finished");
                Err(write_error(&error))
            }
        }
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Header>()?;
    m.add_class::<InterchangeBuilder>()?;
    m.add_class::<MessageBuilder>()?;
    Ok(())
}
