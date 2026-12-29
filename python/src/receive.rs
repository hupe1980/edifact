//! Receiving: `recover`, fault locations and CONTRL bytes.

use std::borrow::Cow;

use edifact::contrl::{ContrlLocation, SyntaxError};
use edifact::{
    Contrl, ContrlOptions, ContrlSubject, EdifactError, RecoveredInterchange, RecoveryConfig,
};
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use self_cell::self_cell;

use crate::parse::Owner;
use crate::{Family, Limits, config, to_py};

self_cell!(
    struct Scan {
        owner: Owner,
        #[not_covariant]
        dependent: RecoveredInterchange,
    }
);

impl Scan {
    fn empty() -> Self {
        Self::new(Owner::Owned(Vec::new()), |_| {
            RecoveredInterchange::scan(&[], &RecoveryConfig::new())
        })
    }
}

/// A scan of more input bytes than this is freed with the GIL released.
const FREE_DETACHED_BYTES: usize = 1 << 16;

/// An interchange scanned past its faults.
#[pyclass(module = "edifact", frozen)]
pub(crate) struct Recovered {
    scan: Scan,
}

impl Drop for Recovered {
    fn drop(&mut self) {
        // As for a parse: other threads keep running while a large scan is freed.
        if self.scan.borrow_owner().bytes().len() > FREE_DETACHED_BYTES {
            let scan = std::mem::replace(&mut self.scan, Scan::empty());
            Python::attach(|py| py.detach(move || drop(scan)));
        }
    }
}

/// The fields of a `prepared` datetime the reply `UNB` writes.
struct Stamp {
    date: String,
    time: String,
}

fn stamp(prepared: &Bound<'_, PyAny>, syntax_version: edifact::SyntaxVersion) -> PyResult<Stamp> {
    let (year, [month, day, hour, minute]) = crate::build::date_fields(prepared)?;
    let date = if matches!(
        syntax_version,
        edifact::SyntaxVersion::V4 | edifact::SyntaxVersion::X
    ) {
        format!("{year:04}{month:02}{day:02}")
    } else {
        format!("{:02}{month:02}{day:02}", year % 100)
    };
    Ok(Stamp {
        date,
        time: format!("{hour:02}{minute:02}"),
    })
}

/// DE 0085 `code` as the crate's error, or a `UsageError` naming it.
fn syntax_error(code: &str) -> PyResult<SyntaxError> {
    SyntaxError::from_code(code).ok_or_else(|| {
        let error = edifact::EdifactError::InvalidContrlInput {
            data_element: "0085",
            value: code.to_owned(),
            reason: "not a syntax error code",
        };
        to_py(Family::Usage, &error, None)
    })
}

/// The repertoire of a reply when the caller names none.
const DEFAULT_CHARSET: &str = "UNOC";

/// CONTRL interchange bytes for `locations` in `recovered`. Without `charset`
/// the reply is `UNOC`, or in the subject's own repertoire when `UNOC` cannot
/// carry the names it copies.
#[allow(clippy::too_many_arguments)]
fn contrl_bytes(
    recovered: &RecoveredInterchange<'_>,
    locations: &[ContrlLocation],
    control_ref: &str,
    at: &Stamp,
    charset: Option<&str>,
    syntax_version: edifact::SyntaxVersion,
    message_ref: Option<&str>,
) -> Result<Vec<u8>, Box<(Family, EdifactError)>> {
    let at_family = |family| move |error| Box::new((family, error));
    let subject = ContrlSubject::recovered(recovered).map_err(at_family(Family::Envelope))?;
    let mut contrl = Contrl::from_locations(&subject, locations, &ContrlOptions::default())
        .map_err(at_family(Family::Usage))?;
    if let Some(reference) = message_ref {
        contrl = contrl
            .with_message_reference(reference)
            .map_err(at_family(Family::Usage))?;
    }
    let bytes = |charset: &str| {
        contrl.to_interchange_bytes(
            charset,
            syntax_version.code(),
            &at.date,
            &at.time,
            control_ref,
        )
    };
    match (bytes(charset.unwrap_or(DEFAULT_CHARSET)), charset) {
        (Err(EdifactError::CharacterNotInRepertoire { .. }), None) => {
            bytes(subject.address().syntax_identifier())
        }
        (result, _) => result,
    }
    .map_err(at_family(Family::Write))
}

/// Scan `owner` within `limits`, decoded from the encoding its `UNB` declares
/// when `decode` is set.
fn scan(py: Python<'_>, owner: Owner, limits: Option<&Limits>, decode: bool) -> Scan {
    let config = RecoveryConfig::new().reader(config(limits));
    py.detach(|| {
        let owner = if decode && !matches!(owner, Owner::Str(_)) {
            match crate::decode::decode_past_faults(owner.bytes()) {
                Cow::Borrowed(_) => owner,
                Cow::Owned(decoded) => Owner::Owned(decoded),
            }
        } else {
            owner
        };
        Scan::new(owner, |owner| {
            RecoveredInterchange::scan(owner.bytes(), &config)
        })
    })
}

#[pymethods]
impl Recovered {
    /// No fault stopped the scan before the end of the input.
    #[getter]
    fn complete(&self) -> bool {
        self.scan.with_dependent(|_, scan| scan.is_complete())
    }

    /// The scan faults as exceptions, in input order (not raised).
    #[getter]
    fn faults(&self) -> Vec<PyErr> {
        self.scan.with_dependent(|owner, scan| {
            scan.faults()
                .map(|fault| to_py(Family::Parse, fault.error(), Some(owner.bytes())))
                .collect()
        })
    }

    /// Where each fault belongs in a CONTRL, in input order.
    fn fault_locations(&self) -> Vec<FaultLocation> {
        self.scan
            .with_dependent(|_, scan| scan.fault_locations())
            .into_iter()
            .map(FaultLocation)
            .collect()
    }

    /// A CONTRL interchange reporting `locations`, addressed back to the sender.
    #[pyo3(signature = (locations, *, control_ref, prepared, charset=None, syntax_version=crate::build::VersionArg::DEFAULT, message_ref=None), text_signature = "($self, locations, *, control_ref, prepared, charset=None, syntax_version=3, message_ref=None)")]
    #[allow(clippy::too_many_arguments)]
    fn contrl<'py>(
        &self,
        py: Python<'py>,
        locations: Vec<PyRef<'py, FaultLocation>>,
        control_ref: &str,
        prepared: &Bound<'py, PyAny>,
        charset: Option<&str>,
        syntax_version: crate::build::VersionArg,
        message_ref: Option<&str>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let locations: Vec<ContrlLocation> = locations.iter().map(|at| at.0.clone()).collect();
        let syntax_version = syntax_version.resolve()?;
        let at = stamp(prepared, syntax_version)?;
        let bytes = py
            .detach(|| {
                self.scan.with_dependent(|_, scan| {
                    contrl_bytes(
                        scan,
                        &locations,
                        control_ref,
                        &at,
                        charset,
                        syntax_version,
                        message_ref,
                    )
                })
            })
            .map_err(|failed| to_py(failed.0, &failed.1, None))?;
        Ok(PyBytes::new(py, &bytes))
    }

    fn __repr__(&self) -> String {
        self.scan.with_dependent(|_, scan| {
            format!(
                "<Recovered complete={} faults={}>",
                scan.is_complete(),
                scan.faults().count()
            )
        })
    }
}

/// Scan `data` past its faults, decoding it unless `decode` is false.
#[pyfunction]
#[pyo3(signature = (data, *, limits=None, decode=true))]
fn recover(
    py: Python<'_>,
    data: &Bound<'_, PyAny>,
    limits: Option<&Limits>,
    decode: bool,
) -> PyResult<Recovered> {
    let owner = crate::parse::owner_of(py, data, config(limits).max_input_bytes)?;
    Ok(Recovered {
        scan: scan(py, owner, limits, decode),
    })
}

/// The CONTRL interchange for `data`: every fault the scan finds, located.
#[pyfunction]
#[pyo3(signature = (data, *, control_ref, prepared, charset=None, syntax_version=crate::build::VersionArg::DEFAULT, message_ref=None, limits=None, decode=true), text_signature = "(data, *, control_ref, prepared, charset=None, syntax_version=3, message_ref=None, limits=None, decode=True)")]
#[allow(clippy::too_many_arguments)]
fn acknowledge<'py>(
    py: Python<'py>,
    data: &Bound<'py, PyAny>,
    control_ref: &str,
    prepared: &Bound<'py, PyAny>,
    charset: Option<&str>,
    syntax_version: crate::build::VersionArg,
    message_ref: Option<&str>,
    limits: Option<&Limits>,
    decode: bool,
) -> PyResult<Bound<'py, PyBytes>> {
    let owner = crate::parse::owner_of(py, data, config(limits).max_input_bytes)?;
    let syntax_version = syntax_version.resolve()?;
    let at = stamp(prepared, syntax_version)?;
    let hint = crate::parse::path_hint(&owner);
    let scan = scan(py, owner, limits, decode);
    // The scan is dropped here too, without the GIL.
    let bytes = py
        .detach(move || {
            scan.with_dependent(|_, recovered| {
                let locations = recovered.fault_locations();
                contrl_bytes(
                    recovered,
                    &locations,
                    control_ref,
                    &at,
                    charset,
                    syntax_version,
                    message_ref,
                )
            })
        })
        .map_err(|failed| {
            let (family, error) = *failed;
            let raised = to_py(family, &error, None);
            if let (Family::Envelope, Some(hint)) = (family, hint) {
                // As in `to_py`: this cannot fail on a fresh exception.
                let _ = raised.value(py).call_method1("add_note", (hint,));
            }
            raised
        })?;
    Ok(PyBytes::new(py, &bytes))
}

/// Where a fault belongs in a CONTRL: level, positions and DE 0085 code.
#[pyclass(module = "edifact", frozen, eq)]
#[derive(Clone, PartialEq)]
pub(crate) struct FaultLocation(ContrlLocation);

fn location(result: Result<ContrlLocation, edifact::EdifactError>) -> PyResult<FaultLocation> {
    result
        .map(FaultLocation)
        .map_err(|error| to_py(Family::Usage, &error, None))
}

#[pymethods]
impl FaultLocation {
    /// The interchange as a whole (`UCI`).
    #[staticmethod]
    #[pyo3(signature = (error, *, service_segment=None))]
    fn uci(error: &str, service_segment: Option<&str>) -> PyResult<Self> {
        let at = location(ContrlLocation::uci(syntax_error(error)?))?;
        at.with_service_segment(service_segment)
    }

    /// Functional group `group`, counted from 0 (`UCF`).
    #[staticmethod]
    #[pyo3(signature = (group, error, *, service_segment=None))]
    fn ucf(group: usize, error: &str, service_segment: Option<&str>) -> PyResult<Self> {
        let at = location(ContrlLocation::ucf(group, syntax_error(error)?))?;
        at.with_service_segment(service_segment)
    }

    /// Message `message`, counted from 0 (`UCM`).
    #[staticmethod]
    #[pyo3(signature = (message, error, *, service_segment=None))]
    fn ucm(message: usize, error: &str, service_segment: Option<&str>) -> PyResult<Self> {
        let at = location(ContrlLocation::ucm(message, syntax_error(error)?))?;
        at.with_service_segment(service_segment)
    }

    /// Segment `position` (1 = `UNH`) of message `message` (`UCS`).
    #[staticmethod]
    fn ucs(message: usize, position: u32, error: &str) -> PyResult<Self> {
        location(ContrlLocation::ucs(message, position, syntax_error(error)?))
    }

    /// Element `element` (and `component`) of segment `position` (`UCD`).
    #[staticmethod]
    #[pyo3(signature = (message, position, element, error, component=None))]
    fn ucd(
        message: usize,
        position: u32,
        element: u32,
        error: &str,
        component: Option<u32>,
    ) -> PyResult<Self> {
        let at = ContrlLocation::ucd(message, position, element, syntax_error(error)?);
        match component {
            Some(component) => location(at.and_then(|at| at.with_component(component))),
            None => location(at),
        }
    }

    /// `"UCI"`, `"UCF"`, `"UCM"`, `"UCS"` or `"UCD"`.
    #[getter]
    fn level(&self) -> &'static str {
        self.0.level().tag()
    }
    /// DE 0085, e.g. `"29"`.
    #[getter]
    fn error(&self) -> &'static str {
        self.0.error().code()
    }
    #[getter]
    fn group(&self) -> Option<usize> {
        self.0.group()
    }
    #[getter]
    fn message(&self) -> Option<usize> {
        self.0.message()
    }
    #[getter]
    fn segment_position(&self) -> Option<u32> {
        self.0.segment_position()
    }
    #[getter]
    fn service_segment(&self) -> Option<&'static str> {
        self.0.service_segment()
    }
    #[getter]
    fn element_position(&self) -> Option<u32> {
        self.0.element_position()
    }
    #[getter]
    fn component_position(&self) -> Option<u32> {
        self.0.component_position()
    }
    /// The position is the fault's own, not the nearest one the level allows.
    #[getter]
    fn exact(&self) -> bool {
        self.0.is_exact()
    }

    fn __repr__(&self) -> String {
        let mut text = format!("<FaultLocation {} {}", self.level(), self.error());
        for (name, value) in [
            ("group", self.group().map(|v| v.to_string())),
            ("message", self.message().map(|v| v.to_string())),
            ("segment", self.segment_position().map(|v| v.to_string())),
            ("service_segment", self.service_segment().map(str::to_owned)),
            ("element", self.element_position().map(|v| v.to_string())),
            (
                "component",
                self.component_position().map(|v| v.to_string()),
            ),
        ] {
            if let Some(value) = value {
                text.push_str(&format!(" {name}={value}"));
            }
        }
        text.push('>');
        text
    }
}

impl FaultLocation {
    fn with_service_segment(self, tag: Option<&str>) -> PyResult<Self> {
        match tag {
            Some(tag) => location(self.0.with_service_segment(tag)),
            None => Ok(self),
        }
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(recover, m)?)?;
    m.add_function(wrap_pyfunction!(acknowledge, m)?)?;
    m.add_class::<Recovered>()?;
    m.add_class::<FaultLocation>()?;
    Ok(())
}
