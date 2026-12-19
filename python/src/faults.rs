//! The fault catalogue, and the DTM decoder the typed model uses.

use edifact::faults::{CASES, FaultCase as Case, FaultCheck};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyTuple};

use crate::Limits;

/// One deliberately wrong interchange and the outcome the parser guarantees.
#[pyclass(module = "edifact.faults", frozen)]
pub(crate) struct FaultCase(&'static Case);

#[pymethods]
impl FaultCase {
    #[getter]
    fn id(&self) -> &'static str {
        self.0.id
    }
    #[getter]
    fn data<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, self.0.bytes)
    }
    /// The first check that sees the fault: `parse`, `envelope`, `syntax` or `charset`.
    #[getter]
    fn check(&self) -> &'static str {
        match self.0.check {
            FaultCheck::Parse => "parse",
            FaultCheck::Envelope => "envelope",
            FaultCheck::Syntax => "syntax",
            FaultCheck::Charset => "charset",
            _ => "unknown",
        }
    }
    /// The limits that make the fault fire: the defaults, or one set lower.
    #[getter]
    fn limits(&self) -> Limits {
        Limits(self.0.reader_config())
    }
    /// The stable error code, e.g. `"E019"`.
    #[getter]
    fn code(&self) -> &'static str {
        self.0.code
    }
    #[getter]
    fn offset(&self) -> Option<usize> {
        self.0.offset
    }
    /// DE 0085 the fault is reported with.
    #[getter]
    fn syntax_error(&self) -> &'static str {
        self.0.syntax_error.code()
    }
    /// `UCI`, `UCF`, `UCM`, `UCS` or `UCD`.
    #[getter]
    fn level(&self) -> &'static str {
        self.0.level.tag()
    }
    #[getter]
    fn description(&self) -> &'static str {
        self.0.description
    }

    fn __repr__(&self) -> String {
        format!("<FaultCase {} {} {}>", self.0.id, self.0.code, self.check())
    }
}

/// Every case, in catalogue order.
#[pyfunction]
fn fault_cases<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
    PyTuple::new(py, CASES.iter().map(FaultCase))
}

/// `value` decoded by DE 2379 `code`: `(year, month, day, hour, minute,
/// second, offset_hours)`, each `None` when the format does not carry it.
#[pyfunction]
#[allow(clippy::type_complexity)]
fn parse_dtm(
    value: &str,
    code: &str,
) -> PyResult<(
    Option<u16>,
    Option<u8>,
    Option<u8>,
    Option<u8>,
    Option<u8>,
    Option<u8>,
    Option<i8>,
)> {
    let parsed = edifact::DtmValue::parse(value, code)
        .map_err(|error| PyValueError::new_err(error.to_string()))?;
    Ok((
        parsed.year(),
        parsed.month(),
        parsed.day(),
        parsed.hour(),
        parsed.minute(),
        parsed.second(),
        parsed.offset_hours(),
    ))
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<FaultCase>()?;
    m.add_function(wrap_pyfunction!(fault_cases, m)?)?;
    m.add_function(wrap_pyfunction!(parse_dtm, m)?)?;
    Ok(())
}
