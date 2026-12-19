//! Validating: directory tables from Python data, and the report.

use std::collections::{BTreeMap, HashMap};

use edifact::{
    DirectoryValidator, DirectoryValidatorBuilder, OwnedComponentRef, OwnedElementRef,
    OwnedSegmentDef, Repr, Status, ValidationContext, ValidationIssue, ValidationLayer,
};
use pyo3::exceptions::{PyIndexError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};

use crate::parse::Parsed;

fn status(mandatory: bool) -> Status {
    if mandatory {
        Status::Mandatory
    } else {
        Status::Conditional
    }
}

fn repr_of(owner: &str, id: &str, repr: Option<&str>) -> PyResult<Option<Repr>> {
    repr.map(|text| {
        text.parse::<Repr>()
            .map_err(|error| PyValueError::new_err(format!("{owner} {id:?}: {error}")))
    })
    .transpose()
}

/// One component of a composite: its data element and what it admits.
#[pyclass(module = "edifact", frozen, get_all, from_py_object)]
#[derive(Clone)]
pub(crate) struct ComponentDef {
    id: String,
    mandatory: bool,
    repr: Option<String>,
    codes: Option<Vec<String>>,
}

#[pymethods]
impl ComponentDef {
    #[new]
    #[pyo3(signature = (id, *, mandatory=false, repr=None, codes=None))]
    fn new(
        id: String,
        mandatory: bool,
        repr: Option<String>,
        codes: Option<Vec<String>>,
    ) -> PyResult<Self> {
        repr_of("ComponentDef", &id, repr.as_deref())?;
        Ok(Self {
            id,
            mandatory,
            repr,
            codes,
        })
    }

    fn __repr__(&self) -> String {
        format!(
            "ComponentDef({:?}, mandatory={})",
            self.id,
            if self.mandatory { "True" } else { "False" }
        )
    }
}

/// One data element of a segment: simple, or composite with `components`.
#[pyclass(module = "edifact", frozen, get_all, from_py_object)]
#[derive(Clone)]
pub(crate) struct ElementDef {
    id: String,
    mandatory: bool,
    max_repeat: u8,
    repr: Option<String>,
    components: Option<Vec<ComponentDef>>,
    codes: Option<Vec<String>>,
}

#[pymethods]
impl ElementDef {
    #[new]
    #[pyo3(signature = (id, *, mandatory=false, max_repeat=1, repr=None, components=None, codes=None))]
    fn new(
        id: String,
        mandatory: bool,
        max_repeat: u8,
        repr: Option<String>,
        components: Option<Vec<ComponentDef>>,
        codes: Option<Vec<String>>,
    ) -> PyResult<Self> {
        if max_repeat == 0 {
            return Err(PyValueError::new_err(format!(
                "ElementDef {id:?}: max_repeat must be at least 1"
            )));
        }
        if components
            .as_ref()
            .is_some_and(|parts| parts.len() > usize::from(u8::MAX))
        {
            return Err(PyValueError::new_err(format!(
                "ElementDef {id:?}: more than 255 components"
            )));
        }
        repr_of("ElementDef", &id, repr.as_deref())?;
        Ok(Self {
            id,
            mandatory,
            max_repeat,
            repr,
            components,
            codes,
        })
    }

    fn __repr__(&self) -> String {
        format!(
            "ElementDef({:?}, mandatory={})",
            self.id,
            if self.mandatory { "True" } else { "False" }
        )
    }
}

/// Position `index` (0-based) as the 1-based `u8` the crate takes.
fn one_based(index: usize, what: &str) -> PyResult<u8> {
    u8::try_from(index + 1)
        .map_err(|_| PyValueError::new_err(format!("{what}: more than 255 positions")))
}

fn element_ref(position: u8, def: &ElementDef) -> PyResult<OwnedElementRef> {
    let to_value = |error: edifact::EdifactError| {
        PyValueError::new_err(format!("ElementDef {:?}: {error}", def.id))
    };
    let mut element = OwnedElementRef::try_new(
        position,
        def.id.clone(),
        status(def.mandatory),
        def.max_repeat,
    )
    .map_err(to_value)?;
    if let Some(repr) = repr_of("ElementDef", &def.id, def.repr.as_deref())? {
        element = element.with_repr(repr);
    }
    if let Some(parts) = &def.components {
        let mut components = Vec::with_capacity(parts.len());
        for (index, part) in parts.iter().enumerate() {
            let mut component = OwnedComponentRef::try_new(
                one_based(index, &def.id)?,
                part.id.clone(),
                status(part.mandatory),
            )
            .map_err(to_value)?;
            if let Some(repr) = repr_of("ComponentDef", &part.id, part.repr.as_deref())? {
                component = component.with_repr(repr);
            }
            components.push(component);
        }
        element = element.with_components(components);
    }
    Ok(element)
}

/// A segment directory: tables, code lists, and the layouts `Segment.value` uses.
#[pyclass(module = "edifact", frozen)]
pub(crate) struct Directory {
    #[pyo3(get)]
    pub(crate) name: String,
    validator: DirectoryValidator,
    definitions: HashMap<String, OwnedSegmentDef>,
}

impl Directory {
    pub(crate) fn definition(&self, tag: &str) -> Option<&OwnedSegmentDef> {
        self.definitions.get(tag)
    }
}

#[pymethods]
impl Directory {
    #[new]
    fn new(name: String, segments: BTreeMap<String, Vec<ElementDef>>) -> PyResult<Self> {
        let mut builder = DirectoryValidatorBuilder::new(name.clone());
        let mut codes: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut definitions = HashMap::new();
        for (tag, elements) in segments {
            let mut refs = Vec::with_capacity(elements.len());
            for (index, element) in elements.iter().enumerate() {
                refs.push(element_ref(one_based(index, &tag)?, element)?);
                let parts = element
                    .components
                    .iter()
                    .flatten()
                    .map(|part| (&part.id, &part.codes));
                for (id, list) in std::iter::once((&element.id, &element.codes)).chain(parts) {
                    if let Some(list) = list {
                        codes
                            .entry(id.clone())
                            .or_default()
                            .extend(list.iter().cloned());
                    }
                }
            }
            let definition = OwnedSegmentDef::try_new(tag.clone(), String::new(), refs)
                .map_err(|error| PyValueError::new_err(format!("segment {tag:?}: {error}")))?;
            builder = builder.add_segment(definition.clone());
            definitions.insert(tag, definition);
        }
        for (id, list) in codes {
            builder = builder.code_list(id, list);
        }
        Ok(Self {
            name,
            validator: builder.build(),
            definitions,
        })
    }

    fn __repr__(&self) -> String {
        format!(
            "<Directory {:?} ({} segments)>",
            self.name,
            self.definitions.len()
        )
    }
}

/// One finding of a validation.
#[pyclass(module = "edifact", frozen, get_all)]
#[derive(Clone)]
pub(crate) struct Issue {
    code: Option<String>,
    severity: &'static str,
    layer: Option<&'static str>,
    rule: Option<String>,
    message: String,
    tag: Option<String>,
    span: Option<(usize, usize)>,
    message_ref: Option<String>,
    segment_position: Option<u32>,
    element: Option<u16>,
    component: Option<u16>,
}

impl Issue {
    fn from_issue(issue: &ValidationIssue) -> Self {
        Self {
            code: issue.error_code().map(str::to_owned),
            severity: issue.severity.as_str(),
            layer: issue.layer().map(ValidationLayer::as_str),
            rule: issue.rule_id.clone(),
            message: crate::escape(&issue.message),
            tag: issue.segment_tag.clone(),
            span: issue.span.map(|span| (span.start, span.end)),
            message_ref: issue.message_ref().map(str::to_owned),
            segment_position: issue.segment_position(),
            element: issue.element_index,
            component: issue.component_index,
        }
    }

    fn is_error(&self) -> bool {
        matches!(self.severity, "critical" | "error")
    }
}

#[pymethods]
impl Issue {
    fn to_data<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let data = PyDict::new(py);
        data.set_item("code", &self.code)?;
        data.set_item("severity", self.severity)?;
        data.set_item("layer", self.layer)?;
        data.set_item("rule", &self.rule)?;
        data.set_item("message", &self.message)?;
        data.set_item("tag", &self.tag)?;
        data.set_item("span", self.span.map(|(start, end)| [start, end]))?;
        data.set_item("message_ref", &self.message_ref)?;
        data.set_item("segment_position", self.segment_position)?;
        data.set_item("element", self.element)?;
        data.set_item("component", self.component)?;
        Ok(data)
    }

    fn __repr__(&self) -> String {
        format!(
            "<Issue {} {} {}>",
            self.code.as_deref().unwrap_or("-"),
            self.severity,
            self.message
        )
    }
}

/// Every issue a validation found, errors first in input order.
#[pyclass(module = "edifact", frozen, sequence)]
pub(crate) struct Report {
    issues: Vec<Issue>,
}

#[pymethods]
impl Report {
    /// No issue of error severity.
    #[getter]
    fn ok(&self) -> bool {
        !self.issues.iter().any(Issue::is_error)
    }

    #[getter]
    fn errors(&self) -> Vec<Issue> {
        self.issues
            .iter()
            .filter(|issue| issue.is_error())
            .cloned()
            .collect()
    }

    #[getter]
    fn warnings(&self) -> Vec<Issue> {
        self.issues
            .iter()
            .filter(|issue| !issue.is_error())
            .cloned()
            .collect()
    }

    fn __len__(&self) -> usize {
        self.issues.len()
    }

    fn __getitem__(&self, py: Python<'_>, key: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let issue = |i: usize| {
            self.issues
                .get(i)
                .cloned()
                .ok_or_else(|| PyIndexError::new_err("report index out of range"))
        };
        match crate::index(key, self.issues.len(), "report")? {
            crate::Index::One(i) => Ok(Py::new(py, issue(i)?)?.into_any()),
            crate::Index::Many(picked) => {
                let issues = picked
                    .into_iter()
                    .map(issue)
                    .collect::<PyResult<Vec<_>>>()?;
                Ok(PyList::new(py, issues)?.into_any().unbind())
            }
        }
    }

    fn to_data<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let items = self
            .issues
            .iter()
            .map(|issue| issue.to_data(py))
            .collect::<PyResult<Vec<_>>>()?;
        PyList::new(py, items)
    }

    fn __bool__(&self) -> bool {
        !self.issues.is_empty()
    }

    fn __repr__(&self) -> String {
        format!(
            "<Report ok={} issues={}>",
            if self.ok() { "True" } else { "False" },
            self.issues.len()
        )
    }
}

/// Envelope, syntax and charset validation of `doc`, plus `directory`.
pub(crate) fn validate(py: Python<'_>, doc: &Parsed, directory: Option<&Directory>) -> Report {
    let mut builder = ValidationContext::builder()
        .with_envelope_validation()
        .with_syntax_validation()
        .with_charset_validation();
    if let Some(directory) = directory {
        builder = builder.with_validator(ValidationLayer::Structure, directory.validator.clone());
    }
    let context = builder.build();
    let report = py.detach(|| doc.with_segments(|segments| context.validate(segments)));
    let mut issues: Vec<Issue> = report.errors().iter().map(Issue::from_issue).collect();
    issues.extend(report.warnings().iter().map(Issue::from_issue));
    Report { issues }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Directory>()?;
    m.add_class::<ElementDef>()?;
    m.add_class::<ComponentDef>()?;
    m.add_class::<Issue>()?;
    m.add_class::<Report>()?;
    Ok(())
}
