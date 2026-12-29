//! `Guide`: an implementation guide as JSON, checked against messages.

use edifact::guide::GuideDef;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::pybacked::{PyBackedBytes, PyBackedStr};

use crate::parse::Message;
use crate::validate::Report;

/// JSON text as `json.load` takes it: `str` or UTF-8 `bytes`.
#[derive(FromPyObject)]
enum Json {
    Text(PyBackedStr),
    Bytes(PyBackedBytes),
}

impl Json {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Text(text) => text.as_bytes(),
            Self::Bytes(bytes) => bytes,
        }
    }
}

/// An implementation guide: the segments, groups, data elements and codes a
/// message may and must carry.
#[pyclass(module = "edifact", frozen)]
#[derive(Clone)]
pub(crate) struct Guide(pub(crate) edifact::guide::Guide);

impl Guide {
    fn def(&self) -> &GuideDef {
        self.0.def()
    }
}

#[pymethods]
impl Guide {
    /// Compile the guide in `text` (the `edifact-guide` JSON format). Rule ids
    /// start with `rule_prefix`; a message gets at most `max_issues` findings.
    #[staticmethod]
    #[pyo3(signature = (text, *, rule_prefix="GUIDE", max_issues=1000))]
    fn from_json(
        py: Python<'_>,
        text: Json,
        rule_prefix: &str,
        max_issues: usize,
    ) -> PyResult<Self> {
        let guide: edifact::guide::Guide = py
            .detach(|| serde_json::from_slice(text.bytes()))
            .map_err(|error| PyValueError::new_err(crate::escape(&error.to_string())))?;
        Ok(Self(
            guide
                .with_rule_prefix(rule_prefix)
                .with_max_issues(max_issues),
        ))
    }

    /// The guide as JSON text, which `from_json` reads back.
    fn to_json(&self) -> PyResult<String> {
        serde_json::to_string_pretty(self.def())
            .map_err(|error| PyValueError::new_err(error.to_string()))
    }

    #[getter]
    fn title(&self) -> Option<&str> {
        self.def().title.as_deref()
    }
    /// DE 0065, e.g. `"ORDERS"`.
    #[getter]
    fn message_type(&self) -> &str {
        &self.def().message_type
    }
    /// DE 0052, or `None` when the guide leaves it open.
    #[getter]
    fn version(&self) -> Option<&str> {
        self.def().version.as_deref()
    }
    /// DE 0054.
    #[getter]
    fn release(&self) -> Option<&str> {
        self.def().release.as_deref()
    }
    /// DE 0051.
    #[getter]
    fn agency(&self) -> Option<&str> {
        self.def().agency.as_deref()
    }
    /// DE 0057.
    #[getter]
    fn association(&self) -> Option<&str> {
        self.def().association.as_deref()
    }

    /// Whether the message's `UNH` identifier has every part the guide states.
    fn matches(&self, message: PyRef<'_, Message>) -> PyResult<bool> {
        message.with_slice(|segments| self.0.matches(segments))
    }

    /// Check `message` against the guide, whether or not it `matches`.
    fn check(&self, py: Python<'_>, message: PyRef<'_, Message>) -> PyResult<Report> {
        let message = message.clone();
        py.detach(|| {
            message.with_slice(|segments| {
                let reference = segments
                    .first()
                    .filter(|segment| segment.tag() == "UNH")
                    .and_then(|unh| unh.element_str(0));
                Report::of(
                    self.0
                        .check(segments)
                        .into_iter()
                        .map(|issue| match reference {
                            Some(reference) => issue.with_message_ref(reference),
                            None => issue,
                        }),
                )
            })
        })
    }

    fn __repr__(&self) -> String {
        format!(
            "<Guide {} {}>",
            crate::escape(self.message_type()),
            crate::escape(self.title().unwrap_or("untitled"))
        )
    }
}

/// The `guide` argument of `validate`: one guide or several.
#[derive(FromPyObject)]
pub(crate) enum Guides<'py> {
    One(PyRef<'py, Guide>),
    Many(Vec<PyRef<'py, Guide>>),
}

impl Guides<'_> {
    pub(crate) fn list(&self) -> Vec<edifact::guide::Guide> {
        match self {
            Self::One(guide) => vec![guide.0.clone()],
            Self::Many(guides) => guides.iter().map(|guide| guide.0.clone()).collect(),
        }
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Guide>()
}
