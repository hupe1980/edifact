//! Implementation guides as data: one checked [`Guide`] validates a message's
//! structure, cardinality, representations and codes.
//!
//! A message implementation guide (MIG) narrows a UN/EDIFACT message: it splits
//! a directory group into several *places* told apart by codes, gives each
//! place a [`Status`] and a maximum, and restricts every data element. Write
//! that as a [`GuideDef`], in Rust or (feature `serde`) as JSON, and compile
//! it with [`Guide::new`]; the crate ships no guide content.
//!
//! ```
//! use edifact::guide::{Guide, GuideDef, GuideElement, GuideGroup, GuideSegment};
//! use edifact::Status::{Conditional, Mandatory, Required};
//!
//! let nad = |place: &str, name: &str, code: &str| {
//!     GuideGroup::new("SG2", Required, 1)
//!         .name(name)
//!         .segment(
//!             GuideSegment::new(place, "NAD", Mandatory, 1)
//!                 .element(GuideElement::new("3035", Mandatory).codes([code]))
//!                 .element(GuideElement::composite("C082", Required, [
//!                     GuideElement::new("3039", Mandatory).repr("an..35".parse().unwrap()),
//!                 ])),
//!         )
//! };
//! let guide = Guide::new(
//!     GuideDef::new("ORDERS")
//!         .segment(GuideSegment::new("0010", "BGM", Mandatory, 1))
//!         .segment(GuideSegment::new("0020", "DTM", Conditional, 35))
//!         .group(nad("0030", "Buyer", "BY"))
//!         .group(nad("0040", "Supplier", "SU")),
//! )?;
//!
//! let message: Vec<_> = edifact::from_bytes(
//!     b"UNH+1+ORDERS:D:96A:UN'BGM+220'NAD+BY+4711'UNT+4+1'",
//! )
//! .collect::<Result<_, _>>()?;
//! let issues = guide.check(&message);
//!
//! assert_eq!(issues.len(), 1);
//! assert_eq!(issues[0].rule_id(), Some("GUIDE-SG2-0040-REQUIRED"));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Status
//!
//! | Status | Letter | Absent | Present |
//! |---|---|---|---|
//! | [`Mandatory`](Status::Mandatory), [`Required`](Status::Required) | `M` `R` | finding | — |
//! | [`Conditional`](Status::Conditional), [`Advised`](Status::Advised), [`Dependent`](Status::Dependent), [`Optional`](Status::Optional) | `C` `A` `D` `O` | — | — |
//! | [`NotUsed`](Status::NotUsed) | `N` | — | finding |
//!
//! A component's status binds only while its composite is present. Conditions a
//! guide states in prose are the caller's: [`Guide::check_with`] asks a closure
//! for the [`Requirement`] of every place and data element.
//!
//! # Telling places apart
//!
//! Places that share a tag are distinguished by their layouts. For each pair,
//! the wire positions are compared front to back, up to the first where their
//! code lists are disjoint or only one of them uses the position. A code no
//! place of the tag lists there is a code finding at the place it reaches; a
//! code of another place moves the segment to that place. Placement itself is
//! [`GroupSchema::resolve`].
//!
//! # Rule ids
//!
//! | Finding | Rule id | Error |
//! |---|---|---|
//! | segment fits no place | `GUIDE-STRUCTURE` | `E068` |
//! | segment place missing, repeated, not used | `GUIDE-{place}-{tag}-REQUIRED`, `-MAX`, `-NOTUSED` | `E015` `E069` `E074` |
//! | group missing, repeated, not used | `GUIDE-{group}-{place}-REQUIRED`, `-MAX`, `-NOTUSED` | `E015` `E070` `E074` |
//! | element missing, repeated, not used | `GUIDE-{place}-{tag}-{element}-REQUIRED`, `-MAX`, `-NOTUSED` | `E008`/`E021` `E047` `E074` |
//! | value breaks its representation | `GUIDE-{place}-{tag}-{element}-FORMAT` | `E048` `E049` `E050` |
//! | value outside a closed code list | `GUIDE-{place}-{tag}-{element}-CODE` | `E014` |
//! | element or component beyond the layout | `GUIDE-{place}-{tag}-EXTRA`, `GUIDE-{place}-{tag}-{element}-EXTRA` | `E012` `E013` |
//! | more than [`max_issues`](Guide::with_max_issues) findings | `GUIDE-LIMIT` | — |
//!
//! [`with_rule_prefix`](Guide::with_rule_prefix) replaces `GUIDE`. Every issue
//! carries layer [`Profile`](ValidationLayer::Profile), its
//! [`FindingKind`], the segment's position and group path,
//! and the place id in the context under `place`.

use crate::directory_validator::{Repr, ReprFault, Status};
use crate::group::{
    Discriminator, Entry, GroupDef, GroupPath, GroupResolution, GroupSchema, Member, SegmentPlace,
};
use crate::validator::{
    MessagePositions, ValidationLayer, ValidationRuleContext, Validator, issue_from_error,
    push_issue,
};
use crate::{
    EdifactError, Element, FindingKind, Segment, Span, ValidationIssue, ValidationReport,
    ValidationSeverity,
};
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::Arc;

/// Findings per message before [`Guide::check`] stops, by default.
const DEFAULT_MAX_ISSUES: usize = 1_000;

// ── model ─────────────────────────────────────────────────────────────────────

/// An implementation guide as written: the message it is for and its places in
/// message order. Compile it with [`Guide::new`].
///
/// `UNH` and `UNT` may be left out; the guide then accepts them unchecked.
///
/// With the `serde` feature this is the documented JSON form, format version 1.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(try_from = "json::Guide", into = "json::Guide")
)]
#[non_exhaustive]
pub struct GuideDef {
    /// Free text naming the guide and its version; the issues' `pack`.
    pub title: Option<String>,
    /// DE 0065 message type, e.g. `ORDERS`.
    pub message_type: String,
    /// DE 0052 message version, e.g. `D`.
    pub version: Option<String>,
    /// DE 0054 message release, e.g. `96A`.
    pub release: Option<String>,
    /// DE 0051 controlling agency, e.g. `UN`.
    pub agency: Option<String>,
    /// DE 0057 association assigned code, e.g. `EAN008`.
    pub association: Option<String>,
    /// The places, in message order.
    pub structure: Vec<GuideNode>,
}

/// One entry of a guide's structure.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(try_from = "json::Node", into = "json::Node")
)]
pub enum GuideNode {
    /// A segment place.
    Segment(GuideSegment),
    /// A segment group place.
    Group(GuideGroup),
}

/// A segment at one place of the message.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GuideSegment {
    /// The place's id, unique in the guide (a MIG's running number).
    pub place: String,
    /// Segment tag.
    pub tag: String,
    /// The place's status.
    pub status: Status,
    /// Maximum occurrences in one instance of its group.
    pub max: u32,
    /// The guide's name for the place.
    pub name: Option<String>,
    /// The segment layout in wire order; empty checks no data element.
    pub elements: Vec<GuideElement>,
}

/// A segment group at one place of the message.
///
/// Its first child is the trigger segment, whose place id also identifies the
/// group: two groups may share a name (`SG2` buyer, `SG2` supplier).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GuideGroup {
    /// Group name, e.g. `SG2`.
    pub group: String,
    /// The group's status.
    pub status: Status,
    /// Maximum occurrences in one instance of its parent.
    pub max: u32,
    /// The guide's name for the group.
    pub name: Option<String>,
    /// Trigger segment first, then the rest in message order.
    pub children: Vec<GuideNode>,
}

/// A data element of a segment layout: a simple element, a composite, or a
/// component of one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct GuideElement {
    /// Data element or composite identifier, e.g. `3035`, `C082`.
    pub id: String,
    /// The element's status.
    pub status: Status,
    /// Maximum occurrences (syntax version 4 repetition). Not for a component.
    #[cfg_attr(
        feature = "serde",
        serde(default = "one", skip_serializing_if = "is_one")
    )]
    pub max: u32,
    /// The guide's name for the element.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub name: Option<String>,
    /// Representation, e.g. `an..35`. Not for a composite.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub repr: Option<Repr>,
    /// Admitted codes; empty admits any value. Not for a composite.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub codes: Vec<String>,
    /// `codes` are examples: other values are admitted, and the list does not
    /// tell places apart.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "std::ops::Not::not")
    )]
    pub open: bool,
    /// The components when this is a composite.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub components: Vec<GuideElement>,
}

#[cfg(feature = "serde")]
fn one() -> u32 {
    1
}

#[cfg(feature = "serde")]
#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde's signature")]
fn is_one(max: &u32) -> bool {
    *max == 1
}

impl GuideDef {
    /// A guide for `message_type` (DE 0065) with no places.
    #[must_use]
    pub fn new(message_type: impl Into<String>) -> Self {
        Self {
            title: None,
            message_type: message_type.into(),
            version: None,
            release: None,
            agency: None,
            association: None,
            structure: Vec::new(),
        }
    }

    /// Add a segment place.
    #[must_use]
    pub fn segment(mut self, segment: GuideSegment) -> Self {
        self.structure.push(GuideNode::Segment(segment));
        self
    }

    /// Add a group place.
    #[must_use]
    pub fn group(mut self, group: GuideGroup) -> Self {
        self.structure.push(GuideNode::Group(group));
        self
    }
}

impl GuideSegment {
    /// The place `place` for `tag`, without a layout.
    #[must_use]
    pub fn new(place: impl Into<String>, tag: impl Into<String>, status: Status, max: u32) -> Self {
        Self {
            place: place.into(),
            tag: tag.into(),
            status,
            max,
            name: None,
            elements: Vec::new(),
        }
    }

    /// Set the guide's name for the place.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Add the next data element of the layout.
    #[must_use]
    pub fn element(mut self, element: GuideElement) -> Self {
        self.elements.push(element);
        self
    }
}

impl GuideGroup {
    /// An empty group; its first [`segment`](Self::segment) is the trigger.
    #[must_use]
    pub fn new(group: impl Into<String>, status: Status, max: u32) -> Self {
        Self {
            group: group.into(),
            status,
            max,
            name: None,
            children: Vec::new(),
        }
    }

    /// Set the guide's name for the group.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Add a segment place.
    #[must_use]
    pub fn segment(mut self, segment: GuideSegment) -> Self {
        self.children.push(GuideNode::Segment(segment));
        self
    }

    /// Add a nested group.
    #[must_use]
    pub fn group(mut self, group: GuideGroup) -> Self {
        self.children.push(GuideNode::Group(group));
        self
    }
}

impl GuideElement {
    /// A simple data element or component.
    #[must_use]
    pub fn new(id: impl Into<String>, status: Status) -> Self {
        Self {
            id: id.into(),
            status,
            max: 1,
            name: None,
            repr: None,
            codes: Vec::new(),
            open: false,
            components: Vec::new(),
        }
    }

    /// A composite with its components in wire order.
    #[must_use]
    pub fn composite(
        id: impl Into<String>,
        status: Status,
        components: impl IntoIterator<Item = GuideElement>,
    ) -> Self {
        Self {
            components: components.into_iter().collect(),
            ..Self::new(id, status)
        }
    }

    /// Set the guide's name for the element.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Set the representation.
    #[must_use]
    pub fn repr(mut self, repr: Repr) -> Self {
        self.repr = Some(repr);
        self
    }

    /// Set the maximum occurrences of a repeating element.
    #[must_use]
    pub fn max(mut self, max: u32) -> Self {
        self.max = max;
        self
    }

    /// Admit only `codes`.
    #[must_use]
    pub fn codes<S: Into<String>>(mut self, codes: impl IntoIterator<Item = S>) -> Self {
        self.codes = codes.into_iter().map(Into::into).collect();
        self
    }

    /// Treat the codes as examples.
    #[must_use]
    pub fn open(mut self) -> Self {
        self.open = true;
        self
    }

    /// The codes when they are the only values admitted.
    fn closed_codes(&self) -> Option<&[String]> {
        (!self.codes.is_empty() && !self.open).then_some(self.codes.as_slice())
    }
}

// ── GuideError ────────────────────────────────────────────────────────────────

/// A guide that cannot be compiled: a fault of the guide, never of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GuideError {
    /// Where: the place id, `place element` or group name.
    pub at: String,
    /// What is wrong.
    pub reason: String,
}

impl GuideError {
    fn new(at: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            at: at.into(),
            reason: reason.into(),
        }
    }
}

impl std::fmt::Display for GuideError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "invalid guide at {:?}: {}",
            crate::error::escape_control(&self.at).to_string(),
            crate::error::escape_control(&self.reason)
        )
    }
}

impl std::error::Error for GuideError {}

// ── status hook ───────────────────────────────────────────────────────────────

/// What [`Guide::check_with`]'s closure demands at a [`Slot`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Requirement {
    /// Whatever the guide's [`Status`] says.
    #[default]
    AsGuide,
    /// Must be present.
    Required,
    /// May be present.
    Optional,
    /// Must be absent.
    NotUsed,
}

impl Requirement {
    fn or_status(self, status: Status) -> Self {
        match (self, status) {
            (Self::AsGuide, Status::Mandatory | Status::Required) => Self::Required,
            (Self::AsGuide, Status::NotUsed) => Self::NotUsed,
            (Self::AsGuide, _) => Self::Optional,
            (decided, _) => decided,
        }
    }
}

/// The place or data element a [`Requirement`] is asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Slot<'a> {
    /// Place id; for a group, that of its trigger segment.
    pub place: &'a str,
    /// Segment tag; for a group, that of its trigger segment.
    pub tag: &'a str,
    /// The group's name when the slot is a segment group.
    pub group: Option<&'a str>,
    /// The data element or composite id when the slot is one.
    pub data_element: Option<&'a str>,
    /// Zero-based element index when the slot is a data element.
    pub element_index: Option<usize>,
    /// Zero-based component index when the slot is a component.
    pub component_index: Option<usize>,
    /// The guide's status.
    pub status: Status,
    /// Indices of the checked segments spanned by the group instance the slot
    /// belongs to; the whole message at the root.
    pub instance: Range<usize>,
}

// ── Guide ─────────────────────────────────────────────────────────────────────

/// A compiled, checked implementation guide. Cloning is O(1).
///
/// - [`check`](Self::check) — the findings of one message.
/// - [`check_with`](Self::check_with) — the same, with a caller deciding what
///   is required (a condition language, a process variant).
/// - As a [`Validator`] in a [`ValidationContext`][crate::ValidationContext]:
///   checks every message of the batch the guide [`matches`](Self::matches).
///
/// With the `serde` feature `Guide` deserializes from the JSON form of
/// [`GuideDef`], so a file that loads is a guide that compiled.
#[derive(Debug, Clone)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(try_from = "GuideDef", into = "GuideDef")
)]
pub struct Guide {
    inner: Arc<Inner>,
    prefix: Arc<str>,
    max_issues: usize,
}

#[derive(Debug)]
struct Inner {
    def: GuideDef,
    pack: Arc<str>,
    schema: GroupSchema,
    /// Segment places by id.
    segments: HashMap<String, GuideSegment>,
    /// Status and name of each group, by its trigger's place id.
    groups: HashMap<String, (Status, Option<String>)>,
}

impl TryFrom<GuideDef> for Guide {
    type Error = GuideError;

    fn try_from(def: GuideDef) -> Result<Self, GuideError> {
        Self::new(def)
    }
}

impl From<Guide> for GuideDef {
    fn from(guide: Guide) -> Self {
        guide.inner.def.clone()
    }
}

impl Guide {
    /// Compile `def`.
    ///
    /// # Errors
    ///
    /// [`GuideError`] when a place id is empty or used twice, a tag is not
    /// three upper-case ASCII letters, a maximum is 0, a group's first child is
    /// not a segment, an element mixes the fields of a composite and a value,
    /// or groups nest deeper than 64.
    pub fn new(mut def: GuideDef) -> Result<Self, GuideError> {
        if def.message_type.is_empty() {
            return Err(GuideError::new("", "message type is empty"));
        }
        if def.structure.is_empty() {
            return Err(GuideError::new(&def.message_type, "structure is empty"));
        }
        let given = def.clone();
        let tag_of = |node: Option<&GuideNode>| match node {
            Some(GuideNode::Segment(s)) => Some(s.tag.clone()),
            _ => None,
        };
        if tag_of(def.structure.first()).as_deref() != Some("UNH") {
            let unh = GuideSegment::new("UNH", "UNH", Status::Optional, 1);
            def.structure.insert(0, GuideNode::Segment(unh));
        }
        if tag_of(def.structure.last()).as_deref() != Some("UNT") {
            let unt = GuideSegment::new("UNT", "UNT", Status::Optional, 1);
            def.structure.push(GuideNode::Segment(unt));
        }

        let mut compiler = Compiler::default();
        for node in &def.structure {
            compiler.collect(node, 1)?;
        }
        let keys = compiler.discriminators();
        let entries = def
            .structure
            .iter()
            .map(|node| entry(node, &keys))
            .collect::<Result<Vec<_>, _>>()?;
        let schema = GroupSchema::ordered(def.message_type.as_str(), entries)
            .map_err(|e| schema_error(&def.message_type, &e))?;
        let pack = given.title.as_deref().unwrap_or(&given.message_type).into();
        Ok(Self {
            inner: Arc::new(Inner {
                pack,
                schema,
                segments: compiler.segments,
                groups: compiler.groups,
                def: given,
            }),
            prefix: "GUIDE".into(),
            max_issues: DEFAULT_MAX_ISSUES,
        })
    }

    /// Start rule ids with `prefix` instead of `GUIDE`.
    #[must_use]
    pub fn with_rule_prefix(mut self, prefix: impl Into<Arc<str>>) -> Self {
        self.prefix = prefix.into();
        self
    }

    /// Stop after `max` findings per message (default 1000) and say so in one
    /// more, a `GUIDE-LIMIT` error.
    #[must_use]
    pub fn with_max_issues(mut self, max: usize) -> Self {
        self.max_issues = max;
        self
    }

    /// The guide as given.
    #[must_use]
    pub fn def(&self) -> &GuideDef {
        &self.inner.def
    }

    /// The segment place with id `place`.
    #[must_use]
    pub fn place(&self, place: &str) -> Option<&GuideSegment> {
        self.inner.segments.get(place)
    }

    /// The placement schema: [`resolve`](GroupSchema::resolve) gives the group
    /// tree and, per segment, the [`SegmentPlace`] whose id is the place id.
    #[must_use]
    pub fn schema(&self) -> &GroupSchema {
        &self.inner.schema
    }

    /// Whether `segments` starts with a `UNH` whose message identifier (S009)
    /// has this guide's type and every other part the guide states.
    #[must_use]
    pub fn matches(&self, segments: &[Segment<'_>]) -> bool {
        let Some(unh) = segments.first().filter(|s| s.tag() == "UNH") else {
            return false;
        };
        let def = &self.inner.def;
        let part = |component: usize, want: Option<&String>| {
            want.is_none_or(|want| unh.component_str(1, component).unwrap_or("") == want)
        };
        part(0, Some(&def.message_type))
            && part(1, def.version.as_ref())
            && part(2, def.release.as_ref())
            && part(3, def.agency.as_ref())
            && part(4, def.association.as_ref())
    }

    /// Check one message, `UNH` to `UNT` (or its body), and return the findings
    /// in message order, missing places last.
    ///
    /// The message identifier is not compared with the guide's: see
    /// [`matches`](Self::matches).
    #[must_use]
    pub fn check(&self, segments: &[Segment<'_>]) -> Vec<ValidationIssue> {
        self.check_with(segments, |_| Requirement::AsGuide)
    }

    /// [`check`](Self::check), asking `requirement` about every place and data
    /// element. Issues it decided carry `decided_by` = `caller` in the context.
    ///
    /// ```
    /// use edifact::guide::{Guide, GuideDef, GuideSegment, Requirement};
    /// use edifact::Status::{Dependent, Mandatory};
    ///
    /// let guide = Guide::new(
    ///     GuideDef::new("ORDERS")
    ///         .segment(GuideSegment::new("0010", "BGM", Mandatory, 1))
    ///         .segment(GuideSegment::new("0020", "RFF", Dependent, 1)),
    /// )?;
    /// let message: Vec<_> =
    ///     edifact::from_bytes(b"BGM+230'").collect::<Result<_, _>>()?;
    /// assert!(guide.check(&message).is_empty());
    ///
    /// // An order change (230) must name the order it changes.
    /// let change = message[0].element_str(0) == Some("230");
    /// let issues = guide.check_with(&message, |slot| match slot.place {
    ///     "0020" if change => Requirement::Required,
    ///     _ => Requirement::AsGuide,
    /// });
    /// assert_eq!(issues[0].rule_id(), Some("GUIDE-0020-RFF-REQUIRED"));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn check_with(
        &self,
        segments: &[Segment<'_>],
        requirement: impl Fn(&Slot<'_>) -> Requirement,
    ) -> Vec<ValidationIssue> {
        let resolution = self.inner.schema.resolve(segments);
        let mut check = Check {
            guide: self,
            segments,
            resolution: &resolution,
            positions: MessagePositions::new(segments),
            hook: requirement,
            issues: Vec::new(),
        };
        check.run();
        check.issues
    }
}

impl Validator for Guide {
    /// Checks each message (`UNH` to `UNT`) the guide [`matches`](Guide::matches);
    /// others are skipped. A batch without any `UNH` is checked as one body.
    fn validate_batch(
        &self,
        segments: &[Segment<'_>],
        report: &mut ValidationReport,
        _context: &ValidationRuleContext<'_>,
    ) {
        let positions = MessagePositions::new(segments);
        let mut found = Vec::new();
        if positions.ranges().next().is_none() {
            found = self.check(segments);
        }
        for range in positions.ranges() {
            let message = &segments[range];
            if self.matches(message) {
                let reference = message[0].element_str(0).unwrap_or("");
                found.extend(
                    self.check(message)
                        .into_iter()
                        .map(|issue| issue.with_message_ref(reference)),
                );
            }
        }
        for issue in found {
            push_issue(report, issue);
        }
    }

    fn fork(&self) -> Option<Box<dyn Validator + Send + Sync>> {
        Some(Box::new(self.clone()))
    }
}

// ── compiling ─────────────────────────────────────────────────────────────────

fn schema_error(at: &str, error: &EdifactError) -> GuideError {
    match error {
        EdifactError::InvalidGroupSchema { reason, .. } => GuideError::new(at, *reason),
        other => GuideError::new(at, other.to_string()),
    }
}

fn is_demanded(status: Status) -> bool {
    matches!(status, Status::Mandatory | Status::Required)
}

/// A zero-based (element, component) wire position.
type Position = (u16, u16);

/// How a place reads one wire position.
#[derive(PartialEq, Eq)]
enum Reads<'g> {
    /// Not used, or beyond the layout.
    Nothing,
    Codes {
        codes: &'g [String],
        required: bool,
    },
    Anything,
}

fn reads(segment: &GuideSegment, (element, component): Position) -> Reads<'_> {
    let Some(composite) = segment.elements.get(usize::from(element)) else {
        return Reads::Nothing;
    };
    let (leaf, required) = if composite.components.is_empty() {
        if component != 0 {
            return Reads::Nothing;
        }
        (composite, is_demanded(composite.status))
    } else {
        let Some(leaf) = composite.components.get(usize::from(component)) else {
            return Reads::Nothing;
        };
        (
            leaf,
            is_demanded(composite.status) && is_demanded(leaf.status),
        )
    };
    if leaf.status == Status::NotUsed || composite.status == Status::NotUsed {
        return Reads::Nothing;
    }
    match leaf.closed_codes() {
        Some(codes) => Reads::Codes { codes, required },
        None => Reads::Anything,
    }
}

/// Whether two readings can never both accept the same value.
fn disjoint(a: &Reads<'_>, b: &Reads<'_>) -> bool {
    match (a, b) {
        (Reads::Codes { codes: a, .. }, Reads::Codes { codes: b, .. }) => {
            !a.iter().any(|code| b.contains(code))
        }
        (Reads::Nothing, Reads::Codes { required, .. })
        | (Reads::Codes { required, .. }, Reads::Nothing) => *required,
        _ => false,
    }
}

#[derive(Default)]
struct Compiler {
    segments: HashMap<String, GuideSegment>,
    groups: HashMap<String, (Status, Option<String>)>,
    /// Place ids by tag, in guide order.
    by_tag: BTreeMap<String, Vec<String>>,
}

impl Compiler {
    fn collect(&mut self, node: &GuideNode, depth: usize) -> Result<(), GuideError> {
        match node {
            GuideNode::Segment(segment) => self.collect_segment(segment),
            GuideNode::Group(group) => {
                if depth > crate::group::MAX_DEPTH {
                    return Err(GuideError::new(
                        &group.group,
                        "groups nest deeper than 64 levels",
                    ));
                }
                let Some(GuideNode::Segment(trigger)) = group.children.first() else {
                    return Err(GuideError::new(
                        &group.group,
                        "the first child of a group must be its trigger segment",
                    ));
                };
                self.groups
                    .insert(trigger.place.clone(), (group.status, group.name.clone()));
                group
                    .children
                    .iter()
                    .try_for_each(|child| self.collect(child, depth + 1))
            }
        }
    }

    fn collect_segment(&mut self, segment: &GuideSegment) -> Result<(), GuideError> {
        let place = &segment.place;
        if place.is_empty() {
            return Err(GuideError::new(&segment.tag, "place id is empty"));
        }
        if !crate::tokenizer::is_valid_segment_tag(&segment.tag) {
            return Err(GuideError::new(
                place,
                "segment tag is not three upper-case ASCII letters",
            ));
        }
        if segment.elements.len() > usize::from(u16::MAX) {
            return Err(GuideError::new(place, "too many data elements"));
        }
        for element in &segment.elements {
            check_element(place, element, false)?;
        }
        if self
            .segments
            .insert(place.clone(), segment.clone())
            .is_some()
        {
            return Err(GuideError::new(place, "place id is used twice"));
        }
        self.by_tag
            .entry(segment.tag.clone())
            .or_default()
            .push(place.clone());
        Ok(())
    }

    /// The discriminators of every place that shares its tag with another.
    fn discriminators(&self) -> HashMap<&str, Vec<Discriminator>> {
        let mut out = HashMap::new();
        for places in self.by_tag.values() {
            // A place without a layout says nothing about its values.
            let places: Vec<&GuideSegment> = places
                .iter()
                .map(|place| &self.segments[place])
                .filter(|segment| !segment.elements.is_empty())
                .collect();
            let positions = telling_positions(&places);
            for segment in places {
                let keys = positions
                    .iter()
                    .filter_map(|&(element, component)| {
                        match reads(segment, (element, component)) {
                            Reads::Nothing => Some(Discriminator::not_used(element, component)),
                            Reads::Codes { codes, required } => {
                                let key = Discriminator::one_of(
                                    element,
                                    component,
                                    codes.iter().map(String::as_str),
                                )
                                .accept_unclaimed();
                                // Only the leading value rules a place out by
                                // its absence. Deeper in the segment, naming
                                // the missing element says more than "fits no
                                // place".
                                let leading = (element, component) == (0, 0);
                                Some(if required && leading {
                                    key
                                } else {
                                    key.optional()
                                })
                            }
                            Reads::Anything => None,
                        }
                    })
                    .collect();
                out.insert(segment.place.as_str(), keys);
            }
        }
        out
    }
}

/// The positions that tell `places` apart: for each pair, those where they
/// read differently, up to the first where they are disjoint.
fn telling_positions(places: &[&GuideSegment]) -> Vec<Position> {
    let mut all: Vec<Position> = places
        .iter()
        .flat_map(|segment| {
            (0u16..).zip(&segment.elements).flat_map(|(e, element)| {
                (0..element.components.len().max(1))
                    .filter_map(move |c| Some((e, u16::try_from(c).ok()?)))
            })
        })
        .collect();
    all.sort_unstable();
    all.dedup();
    let mut telling = Vec::new();
    for (i, a) in places.iter().enumerate() {
        for b in &places[i + 1..] {
            for &position in &all {
                let (a, b) = (reads(a, position), reads(b, position));
                if a != b && !telling.contains(&position) {
                    telling.push(position);
                }
                if disjoint(&a, &b) {
                    break;
                }
            }
        }
    }
    telling
}

fn check_element(
    place: &str,
    element: &GuideElement,
    is_component: bool,
) -> Result<(), GuideError> {
    let error = |reason: &str| Err(GuideError::new(format!("{place} {}", element.id), reason));
    if element.id.is_empty() {
        return error("data element id is empty");
    }
    if element.max == 0 {
        return error("max is 0");
    }
    if element.open && element.codes.is_empty() {
        return error("an open code list has no codes");
    }
    if is_component {
        if element.max != 1 {
            return error("a component cannot repeat; set max on its composite");
        }
        if !element.components.is_empty() {
            return error("a component cannot have components");
        }
    }
    if !element.components.is_empty() && (element.repr.is_some() || !element.codes.is_empty()) {
        return error("a composite has no representation or codes; its components do");
    }
    element
        .components
        .iter()
        .try_for_each(|component| check_element(place, component, true))
}

fn segment_place(segment: &GuideSegment, keys: &HashMap<&str, Vec<Discriminator>>) -> SegmentPlace {
    keys.get(segment.place.as_str())
        .into_iter()
        .flatten()
        .cloned()
        .fold(
            SegmentPlace::owned(segment.tag.as_str())
                .with_id(segment.place.as_str())
                .with_min(u32::from(is_demanded(segment.status)))
                .with_max(segment.max),
            SegmentPlace::when,
        )
}

fn entry(node: &GuideNode, keys: &HashMap<&str, Vec<Discriminator>>) -> Result<Entry, GuideError> {
    match node {
        GuideNode::Segment(segment) => Ok(Entry::Segment(segment_place(segment, keys))),
        GuideNode::Group(group) => {
            let mut children = group.children.iter();
            let Some(GuideNode::Segment(trigger)) = children.next() else {
                unreachable!("checked by `Compiler::collect`");
            };
            let mut builder = GroupDef::builder(group.group.as_str(), segment_place(trigger, keys))
                .id(trigger.place.as_str())
                .min(u32::from(is_demanded(group.status)))
                .max(group.max)
                .ordered();
            for child in children {
                builder = match entry(child, keys)? {
                    Entry::Segment(place) => builder.segment(place),
                    Entry::Group(group) => builder.group(group),
                };
            }
            builder
                .build()
                .map(Entry::Group)
                .map_err(|e| schema_error(&trigger.place, &e))
        }
    }
}

// ── checking ──────────────────────────────────────────────────────────────────

struct Check<'c, 'd, F> {
    guide: &'c Guide,
    segments: &'c [Segment<'d>],
    resolution: &'c GroupResolution<'c>,
    positions: MessagePositions,
    hook: F,
    issues: Vec<ValidationIssue>,
}

/// One finding on its way into the report.
struct Finding<'a> {
    error: EdifactError,
    /// The rule id is the guide's prefix, `parts` and `suffix`.
    parts: &'a [&'a str],
    suffix: &'a str,
    /// The segment the finding is about.
    index: Option<usize>,
    /// Where something missing belongs: the first segment of its group.
    within: usize,
    path: Option<GroupPath>,
    place: Option<&'a str>,
    /// Whether the per-place hook, not the guide, decided the status.
    by_caller: bool,
}

/// The slot under check with its decided requirement.
struct Asked {
    need: Requirement,
    by_caller: bool,
}

/// One placed segment under check.
struct Placed<'c, 'd> {
    layout: &'c GuideSegment,
    segment: &'c Segment<'d>,
    index: usize,
    instance: Range<usize>,
}

impl<F: Fn(&Slot<'_>) -> Requirement> Check<'_, '_, F> {
    fn run(&mut self) {
        let mut unplaced = self.resolution.unplaced().iter().peekable();
        for (index, segment) in self.segments.iter().enumerate() {
            if self.is_full() {
                return;
            }
            if unplaced.next_if(|u| u.index == index).is_some_and(|u| {
                self.unplaced(index, u.reason);
                true
            }) {
                continue;
            }
            let Some(placement) = self.resolution.placement(index) else {
                continue;
            };
            let Some(layout) = placement.place.id().and_then(|id| self.guide.place(id)) else {
                continue;
            };
            if !layout.elements.is_empty() {
                self.segment(&Placed {
                    layout,
                    segment,
                    index,
                    instance: self.resolution.instance_span(index),
                });
            }
        }
        self.places();
    }

    fn is_full(&mut self) -> bool {
        let max = self.guide.max_issues;
        if self.issues.len() < max {
            return false;
        }
        self.issues.truncate(max);
        self.issues.push(
            ValidationIssue::new(
                ValidationSeverity::Error,
                format!("checking stopped after {max} findings"),
            )
            .with_rule_id(format!("{}-LIMIT", self.guide.prefix))
            .with_kind(FindingKind::Limit)
            .with_layer(ValidationLayer::Profile)
            .with_pack(Arc::clone(&self.guide.inner.pack)),
        );
        true
    }

    fn ask(&self, slot: &Slot<'_>) -> Asked {
        let answer = (self.hook)(slot);
        Asked {
            need: answer.or_status(slot.status),
            by_caller: answer != Requirement::AsGuide,
        }
    }

    fn report(&mut self, finding: Finding<'_>) {
        let Finding {
            error,
            parts,
            suffix,
            index,
            within,
            path,
            place,
            by_caller,
        } = finding;
        let mut rule = self.guide.prefix.to_string();
        for part in parts.iter().chain([&suffix]) {
            rule.push('-');
            rule.push_str(part);
        }
        let mut issue = issue_from_error(error)
            .with_rule_id(rule)
            .with_layer(ValidationLayer::Profile)
            .with_pack(Arc::clone(&self.guide.inner.pack));
        // A closed list of a guide is not the extensible list of a directory.
        issue.severity = ValidationSeverity::Error;
        if issue.span().is_none()
            && let Some(segment) = self.segments.get(index.unwrap_or(within))
        {
            issue = issue.with_span(segment.span);
        }
        if let Some(position) = index.and_then(|i| self.positions.position(i)) {
            issue = issue.with_segment_position(position);
        }
        if let Some(path) = path {
            issue = issue.with_group_path(path);
        }
        if let Some(place) = place {
            issue = issue.with_context_entry("place", place);
            let name = self.guide.place(place).and_then(|s| s.name.as_deref());
            if let Some(name) = name {
                issue = issue.with_context_entry("name", name);
            }
        }
        if by_caller {
            issue = issue.with_context_entry("decided_by", "caller");
        }
        self.issues.push(issue);
    }

    fn unplaced(&mut self, index: usize, reason: crate::group::UnplacedReason) {
        let segment = &self.segments[index];
        let error = EdifactError::SegmentNotPlaced {
            tag: segment.tag().to_owned(),
            reason,
            span: segment.span,
        };
        let path = self.resolution.group_path(index);
        self.report(Finding {
            error,
            parts: &[],
            suffix: "STRUCTURE",
            index: Some(index),
            within: index,
            path,
            place: None,
            by_caller: false,
        });
    }

    /// Presence and maximum of every place in every group instance.
    fn places(&mut self) {
        for member in self.resolution.members() {
            if self.is_full() {
                return;
            }
            let (group, place, tag, status, max) = match member.place {
                Member::Segment(place) => {
                    let Some(segment) = place.id().and_then(|id| self.guide.place(id)) else {
                        continue;
                    };
                    let (id, tag) = (segment.place.as_str(), segment.tag.as_str());
                    (None, id, tag, segment.status, segment.max)
                }
                Member::Group(group) => {
                    let Some((id, (status, _))) = group
                        .id()
                        .and_then(|id| Some((id, self.guide.inner.groups.get(id)?)))
                    else {
                        continue;
                    };
                    let max = group.max().unwrap_or(u32::MAX);
                    (Some(group.name()), id, group.trigger_tag(), *status, max)
                }
            };
            let asked = self.ask(&Slot {
                place,
                tag,
                group,
                data_element: None,
                element_index: None,
                component_index: None,
                status,
                instance: member.span.clone(),
            });
            let parts = match group {
                Some(group) => [group, place],
                None => [place, tag],
            };
            let path = self.resolution.instance_path(member.instance);
            let span = member
                .latest
                .map_or_else(Span::default, |i| self.segments[i].span);
            let (error, suffix) = if asked.need == Requirement::Required && member.count == 0 {
                let within = path.as_ref().map_or_else(
                    || self.guide.inner.def.message_type.clone(),
                    ToString::to_string,
                );
                let expected_position = match group {
                    Some(group) => format!("{within}, {group} at place {place}"),
                    None => format!("{within}, place {place}"),
                };
                let tag = tag.to_owned();
                (
                    EdifactError::MissingSegment {
                        tag,
                        expected_position,
                    },
                    "REQUIRED",
                )
            } else if asked.need == Requirement::NotUsed && member.count > 0 {
                (
                    EdifactError::NotUsed {
                        tag: tag.to_owned(),
                        element_index: None,
                        component_index: None,
                        span,
                    },
                    "NOTUSED",
                )
            } else if member.count > max {
                let error = match group {
                    Some(group) => EdifactError::TooManyGroupOccurrences {
                        group: group.to_owned(),
                        max,
                        span,
                    },
                    None => EdifactError::TooManySegmentOccurrences {
                        tag: tag.to_owned(),
                        max,
                        span,
                    },
                };
                (error, "MAX")
            } else {
                continue;
            };
            self.report(Finding {
                error,
                parts: &parts,
                suffix,
                index: member.latest,
                within: member.span.start,
                path,
                place: Some(place),
                by_caller: asked.by_caller,
            });
        }
    }

    fn segment(&mut self, placed: &Placed<'_, '_>) {
        let Placed {
            layout, segment, ..
        } = *placed;
        for (e, def) in layout.elements.iter().enumerate() {
            self.element(placed, e, def, segment.get_element(e));
        }
        let defined = layout.elements.len();
        if segment.elements.iter().skip(defined).any(is_present) {
            let error = EdifactError::InvalidElementCount {
                tag: layout.tag.clone(),
                min: 0,
                max: defined,
                actual: segment.elements.len(),
                span: segment.span,
            };
            self.element_issue(placed, None, "EXTRA", error, false);
        }
    }

    fn element_issue(
        &mut self,
        placed: &Placed<'_, '_>,
        id: Option<&str>,
        suffix: &str,
        error: EdifactError,
        by_caller: bool,
    ) {
        let layout = placed.layout;
        let mut parts = vec![layout.place.as_str(), layout.tag.as_str()];
        parts.extend(id);
        let path = self.resolution.group_path(placed.index);
        self.report(Finding {
            error,
            parts: &parts,
            suffix,
            index: Some(placed.index),
            within: placed.index,
            path,
            place: Some(&layout.place),
            by_caller,
        });
    }

    fn element(
        &mut self,
        placed: &Placed<'_, '_>,
        e: usize,
        def: &GuideElement,
        element: Option<&Element<'_>>,
    ) {
        let tag = || placed.layout.tag.clone();
        let present = element.is_some_and(is_present);
        let asked = self.ask(&placed.slot(e, None, def));
        match (asked.need, element) {
            (Requirement::Required, _) if !present => {
                let error = EdifactError::MissingRequiredElement {
                    tag: tag(),
                    element_index: e,
                };
                self.element_issue(placed, Some(&def.id), "REQUIRED", error, asked.by_caller);
                return;
            }
            (Requirement::NotUsed, Some(element)) if present => {
                let error = EdifactError::NotUsed {
                    tag: tag(),
                    element_index: Some(e),
                    component_index: None,
                    span: element.span,
                };
                self.element_issue(placed, Some(&def.id), "NOTUSED", error, asked.by_caller);
                return;
            }
            _ => {}
        }
        let Some(element) = element.filter(|_| present) else {
            return;
        };
        if element.repeat_count() > def.max as usize {
            let error = EdifactError::TooManyRepetitions {
                tag: tag(),
                element_index: e,
                max: def.max,
                actual: element.repeat_count(),
                span: element.span,
            };
            self.element_issue(placed, Some(&def.id), "MAX", error, false);
        }
        for occurrence in element.repetitions() {
            if occurrence.iter().all(|(value, _)| value.is_empty()) {
                continue;
            }
            if def.components.is_empty() {
                if let Some((value, span)) = occurrence.first() {
                    self.value(placed, (e, 0), def, value, *span);
                }
            } else {
                for (c, component) in def.components.iter().enumerate() {
                    self.component(placed, (e, c), component, occurrence.get(c));
                }
            }
            let defined = def.components.len().max(1);
            if occurrence.iter().skip(defined).any(|(v, _)| !v.is_empty()) {
                let error = EdifactError::InvalidComponentCount {
                    tag: tag(),
                    element_index: e,
                    expected: defined,
                    actual: occurrence.len(),
                    span: element.span,
                };
                self.element_issue(placed, Some(&def.id), "EXTRA", error, false);
            }
        }
    }

    fn component(
        &mut self,
        placed: &Placed<'_, '_>,
        (e, c): (usize, usize),
        def: &GuideElement,
        value: Option<&(std::borrow::Cow<'_, str>, Span)>,
    ) {
        let tag = || placed.layout.tag.clone();
        let asked = self.ask(&placed.slot(e, Some(c), def));
        match value.filter(|(value, _)| !value.is_empty()) {
            None if asked.need == Requirement::Required => {
                let error = EdifactError::MissingRequiredComponent {
                    tag: tag(),
                    element_index: e,
                    component_index: c,
                };
                self.element_issue(placed, Some(&def.id), "REQUIRED", error, asked.by_caller);
            }
            Some((_, span)) if asked.need == Requirement::NotUsed => {
                let error = EdifactError::NotUsed {
                    tag: tag(),
                    element_index: Some(e),
                    component_index: Some(c),
                    span: *span,
                };
                self.element_issue(placed, Some(&def.id), "NOTUSED", error, asked.by_caller);
            }
            Some((value, span)) => self.value(placed, (e, c), def, value, *span),
            None => {}
        }
    }

    /// Representation and code of a non-empty value.
    fn value(
        &mut self,
        placed: &Placed<'_, '_>,
        (element_index, component_index): (usize, usize),
        def: &GuideElement,
        value: &str,
        span: Span,
    ) {
        if value.is_empty() {
            return;
        }
        let tag = placed.layout.tag.clone();
        if let Some(repr) = def.repr
            && let Err(fault) = repr.check(value)
        {
            let (tag, repr) = (tag.clone(), repr.to_string());
            let error = match fault {
                ReprFault::Characters => EdifactError::InvalidCharacterType {
                    tag,
                    element_index,
                    component_index,
                    repr,
                    value: value.to_owned(),
                    span,
                },
                ReprFault::TooLong { actual } => EdifactError::DataElementTooLong {
                    tag,
                    element_index,
                    component_index,
                    repr,
                    actual,
                    span,
                },
                ReprFault::TooShort { actual } => EdifactError::DataElementTooShort {
                    tag,
                    element_index,
                    component_index,
                    repr,
                    actual,
                    span,
                },
            };
            self.element_issue(placed, Some(&def.id), "FORMAT", error, false);
        }
        if let Some(codes) = def.closed_codes()
            && !codes.iter().any(|code| code == value)
        {
            let error = EdifactError::InvalidCodeValue {
                tag,
                element_index,
                component_index,
                value: value.to_owned(),
                code_list: def.id.clone(),
                span,
                suggestion: None,
            };
            self.element_issue(placed, Some(&def.id), "CODE", error, false);
        }
    }
}

impl Placed<'_, '_> {
    fn slot<'s>(&'s self, e: usize, c: Option<usize>, def: &'s GuideElement) -> Slot<'s> {
        Slot {
            place: &self.layout.place,
            tag: &self.layout.tag,
            group: None,
            data_element: Some(&def.id),
            element_index: Some(e),
            component_index: c,
            status: def.status,
            instance: self.instance.clone(),
        }
    }
}

fn is_present(element: &Element<'_>) -> bool {
    element
        .repetitions()
        .any(|occurrence| occurrence.iter().any(|(value, _)| !value.is_empty()))
}

// ── JSON form ─────────────────────────────────────────────────────────────────

/// The wire shapes behind the serde impls, format version 1.
#[cfg(feature = "serde")]
mod json {
    use super::{GuideDef, GuideElement, GuideGroup, GuideNode, GuideSegment, Status, one};
    use serde::{Deserialize, Serialize};

    const FORMAT: &str = "edifact-guide";
    const VERSION: u32 = 1;

    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct Guide {
        format: String,
        format_version: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        message: Message,
        structure: Vec<GuideNode>,
    }

    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Message {
        r#type: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        release: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agency: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        association: Option<String>,
    }

    /// A segment (`place`, `segment`) or a group (`group`, `children`).
    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct Node {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        segment: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<String>,
        status: Status,
        #[serde(default = "one")]
        max: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        elements: Vec<GuideElement>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        children: Vec<GuideNode>,
    }

    impl TryFrom<Guide> for GuideDef {
        type Error = String;

        fn try_from(json: Guide) -> Result<Self, String> {
            if json.format != FORMAT {
                return Err(format!("format is {:?}, expected {FORMAT:?}", json.format));
            }
            if json.format_version != VERSION {
                return Err(format!(
                    "format_version {} is not supported, expected {VERSION}",
                    json.format_version
                ));
            }
            Ok(Self {
                title: json.title,
                message_type: json.message.r#type,
                version: json.message.version,
                release: json.message.release,
                agency: json.message.agency,
                association: json.message.association,
                structure: json.structure,
            })
        }
    }

    impl From<GuideDef> for Guide {
        fn from(def: GuideDef) -> Self {
            Self {
                format: FORMAT.to_owned(),
                format_version: VERSION,
                title: def.title,
                message: Message {
                    r#type: def.message_type,
                    version: def.version,
                    release: def.release,
                    agency: def.agency,
                    association: def.association,
                },
                structure: def.structure,
            }
        }
    }

    impl TryFrom<Node> for GuideNode {
        type Error = String;

        fn try_from(node: Node) -> Result<Self, String> {
            match node {
                Node {
                    place: Some(place),
                    segment: Some(tag),
                    group: None,
                    status,
                    max,
                    name,
                    elements,
                    children,
                } if children.is_empty() => Ok(Self::Segment(GuideSegment {
                    place,
                    tag,
                    status,
                    max,
                    name,
                    elements,
                })),
                Node {
                    place: None,
                    segment: None,
                    group: Some(group),
                    status,
                    max,
                    name,
                    elements,
                    children,
                } if elements.is_empty() => Ok(Self::Group(GuideGroup {
                    group,
                    status,
                    max,
                    name,
                    children,
                })),
                node => Err(format!(
                    "structure entry {:?} is neither a segment (`place`, `segment`, `elements`) \
                     nor a group (`group`, `children`)",
                    node.place
                        .or(node.segment)
                        .or(node.group)
                        .unwrap_or_default()
                )),
            }
        }
    }

    impl From<GuideNode> for Node {
        fn from(node: GuideNode) -> Self {
            match node {
                GuideNode::Segment(s) => Self {
                    place: Some(s.place),
                    segment: Some(s.tag),
                    group: None,
                    status: s.status,
                    max: s.max,
                    name: s.name,
                    elements: s.elements,
                    children: Vec::new(),
                },
                GuideNode::Group(g) => Self {
                    place: None,
                    segment: None,
                    group: Some(g.group),
                    status: g.status,
                    max: g.max,
                    name: g.name,
                    elements: Vec::new(),
                    children: g.children,
                },
            }
        }
    }
}
