//! Deliberately wrong interchanges, for testing what you build on `edifact`.
//!
//! [`CASES`] holds one complete interchange per fault this crate finds in the
//! bytes alone — wrong in exactly one way — with the outcome it guarantees:
//!
//! - the first error of the check that sees it ([`FaultCheck`]): its stable
//!   [`code`](FaultCase::code) and [`offset`](FaultCase::offset);
//! - the first location of
//!   [`RecoveredInterchange::fault_locations`][crate::RecoveredInterchange::fault_locations]:
//!   its DE 0085 [`syntax_error`](FaultCase::syntax_error) and reporting
//!   [`level`](FaultCase::level), which is what a `CONTRL` reports.
//!
//! The crate's own test asserts every case, so an expectation here is a
//! contract. The same bytes and expectations are in the repository as
//! `crates/edifact/faults/*.edi` and `faults/cases.json` (with the crate's
//! `CONTRL` reply to each case), for tests in any language.
//!
//! ```
//! use edifact::faults;
//! use edifact::{RecoveredInterchange, RecoveryConfig};
//!
//! for case in faults::CASES {
//!     // Your receiver under test; here, the crate's own one call.
//!     let config = RecoveryConfig::new().reader(case.reader_config());
//!     let recovered = RecoveredInterchange::scan(case.bytes, &config);
//!     let first = &recovered.fault_locations()[0];
//!     assert_eq!(first.error(), case.syntax_error, "{}", case.id);
//!     assert_eq!(first.level(), case.level, "{}", case.id);
//! }
//!
//! let unt = faults::get("E005").unwrap();
//! assert_eq!(unt.syntax_error.code(), "29"); // control count does not match
//! ```
//!
//! Codes without a case need data the bytes do not carry (a directory, a
//! group schema, a profile), are warnings, or are not faults of the input
//! (I/O, writer, caller configuration).

use crate::ReaderConfig;
use crate::contrl::{ReportingLevel, SyntaxError};

/// The first check that sees a case's fault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FaultCheck {
    /// The parser ([`from_bytes_with_config`][crate::from_bytes_with_config])
    /// refuses the bytes.
    Parse,
    /// The bytes parse; [`validate_envelope`][crate::validate_envelope] fails.
    Envelope,
    /// The bytes parse and the envelope is valid;
    /// [`SyntaxValidator`][crate::SyntaxValidator] reports an error.
    Syntax,
    /// The bytes parse and the envelope is valid;
    /// [`CharsetValidator`][crate::CharsetValidator] reports an error.
    Charset,
}

/// A [`ReaderConfig`] limit a case sets to make its fault fire on small input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FaultLimit {
    /// [`ReaderConfig::max_segment_bytes`].
    MaxSegmentBytes(usize),
    /// [`ReaderConfig::max_segments`].
    MaxSegments(usize),
}

/// One deliberately wrong interchange and the outcome this crate guarantees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct FaultCase {
    /// The stable code, with a suffix when one code has several cases
    /// (`E016-unt`).
    pub id: &'static str,
    /// The complete interchange.
    pub bytes: &'static [u8],
    /// The first check that sees the fault.
    pub check: FaultCheck,
    /// A non-default limit the case needs, if any.
    pub limit: Option<FaultLimit>,
    /// Stable code of the check's first error.
    pub code: &'static str,
    /// [`EdifactError::offset`][crate::EdifactError::offset] of that error.
    pub offset: Option<usize>,
    /// DE 0085 of the first `fault_locations()` entry.
    pub syntax_error: SyntaxError,
    /// Reporting level of that entry.
    pub level: ReportingLevel,
    /// What is wrong, in one line.
    pub description: &'static str,
}

impl FaultCase {
    /// The default [`ReaderConfig`] with this case's [`limit`](Self::limit).
    #[must_use]
    pub fn reader_config(&self) -> ReaderConfig {
        let config = ReaderConfig::default();
        match self.limit {
            None => config,
            Some(FaultLimit::MaxSegmentBytes(limit)) => config.max_segment_bytes(limit),
            Some(FaultLimit::MaxSegments(limit)) => config.max_segments(limit),
        }
    }
}

/// The case with this [`id`](FaultCase::id).
#[must_use]
pub fn get(id: &str) -> Option<&'static FaultCase> {
    CASES.iter().find(|case| case.id == id)
}

/// Every case, sorted by [`id`](FaultCase::id).
pub static CASES: &[FaultCase] = &[
    FaultCase {
        id: "E001",
        bytes: include_bytes!("../faults/E001.edi"),
        check: FaultCheck::Parse,
        limit: None,
        code: "E001",
        offset: Some(76),
        syntax_error: SyntaxError::Unspecified,
        level: ReportingLevel::DataElement,
        description: "The last segment has no terminator: a truncated transfer.",
    },
    FaultCase {
        id: "E002",
        bytes: include_bytes!("../faults/E002.edi"),
        check: FaultCheck::Parse,
        limit: None,
        code: "E002",
        offset: Some(77),
        syntax_error: SyntaxError::InvalidServiceCharacters,
        level: ReportingLevel::DataElement,
        description: "An empty segment: two terminators in a row.",
    },
    FaultCase {
        id: "E003",
        bytes: include_bytes!("../faults/E003.edi"),
        check: FaultCheck::Parse,
        limit: None,
        code: "E003",
        offset: Some(73),
        syntax_error: SyntaxError::InvalidCharacters,
        level: ReportingLevel::DataElement,
        description: "A value that is not UTF-8.",
    },
    FaultCase {
        id: "E004",
        bytes: include_bytes!("../faults/E004.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E004",
        offset: Some(85),
        syntax_error: SyntaxError::ControlCountMismatch,
        level: ReportingLevel::Interchange,
        description: "UNZ counts two messages; the interchange holds one (ISO 9735-10:2002 §5.3.5).",
    },
    FaultCase {
        id: "E005",
        bytes: include_bytes!("../faults/E005.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E005",
        offset: Some(77),
        syntax_error: SyntaxError::ControlCountMismatch,
        level: ReportingLevel::Message,
        description: "UNT counts nine segments; the message has three.",
    },
    FaultCase {
        id: "E006",
        bytes: include_bytes!("../faults/E006.edi"),
        check: FaultCheck::Parse,
        limit: None,
        code: "E006",
        offset: Some(65),
        syntax_error: SyntaxError::InvalidValue,
        level: ReportingLevel::DataElement,
        description: "A segment tag that is not three uppercase letters (BGME03).",
    },
    FaultCase {
        id: "E007",
        bytes: include_bytes!("../faults/E007.edi"),
        check: FaultCheck::Parse,
        limit: None,
        code: "E007",
        offset: Some(0),
        syntax_error: SyntaxError::InvalidAsServiceCharacter,
        level: ReportingLevel::Interchange,
        description: "A UNA that repeats a service character (ISO 9735-1 §5).",
    },
    FaultCase {
        id: "E008",
        bytes: include_bytes!("../faults/E008.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E008",
        offset: None,
        syntax_error: SyntaxError::Missing,
        level: ReportingLevel::Message,
        description: "UNH without its message identifier (S009).",
    },
    FaultCase {
        id: "E011",
        bytes: include_bytes!("../faults/E011.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E011",
        offset: Some(77),
        syntax_error: SyntaxError::NotSupportedHere,
        level: ReportingLevel::Segment,
        description: "A UNB inside a message.",
    },
    FaultCase {
        id: "E012",
        bytes: include_bytes!("../faults/E012.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E012",
        offset: Some(85),
        syntax_error: SyntaxError::TooManyConstituents,
        level: ReportingLevel::Message,
        description: "UNT with a third data element: too many constituents.",
    },
    FaultCase {
        id: "E013",
        bytes: include_bytes!("../faults/E013.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E013",
        offset: Some(47),
        syntax_error: SyntaxError::TooManyConstituents,
        level: ReportingLevel::Message,
        description: "DE 0062 in UNH, a simple element, with a second component.",
    },
    FaultCase {
        id: "E014",
        bytes: include_bytes!("../faults/E014.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E014",
        offset: Some(48),
        syntax_error: SyntaxError::InvalidValue,
        level: ReportingLevel::Interchange,
        description: "UNB test indicator (DE 0035) 7; only 1 is defined.",
    },
    FaultCase {
        id: "E015",
        bytes: include_bytes!("../faults/E015.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E015",
        offset: None,
        syntax_error: SyntaxError::Missing,
        level: ReportingLevel::Interchange,
        description: "No UNZ: the interchange ends without its trailer.",
    },
    FaultCase {
        id: "E016",
        bytes: include_bytes!("../faults/E016.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E016",
        offset: Some(85),
        syntax_error: SyntaxError::ReferencesDoNotMatch,
        level: ReportingLevel::Interchange,
        description: "UNZ control reference IC2 differs from UNB's IC1.",
    },
    FaultCase {
        id: "E016-unt",
        bytes: include_bytes!("../faults/E016-unt.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E016",
        offset: Some(77),
        syntax_error: SyntaxError::ReferencesDoNotMatch,
        level: ReportingLevel::Message,
        description: "UNT message reference 2 differs from UNH's 1.",
    },
    FaultCase {
        id: "E019",
        bytes: include_bytes!("../faults/E019.edi"),
        check: FaultCheck::Parse,
        limit: None,
        code: "E019",
        offset: Some(76),
        syntax_error: SyntaxError::InvalidServiceCharacters,
        level: ReportingLevel::DataElement,
        description: "A release character with nothing to release at the end of input.",
    },
    FaultCase {
        id: "E020",
        bytes: include_bytes!("../faults/E020.edi"),
        check: FaultCheck::Parse,
        limit: Some(FaultLimit::MaxSegmentBytes(48)),
        code: "E020",
        offset: Some(65),
        syntax_error: SyntaxError::DataElementTooLong,
        level: ReportingLevel::Message,
        description: "A segment longer than max_segment_bytes (48).",
    },
    FaultCase {
        id: "E021",
        bytes: include_bytes!("../faults/E021.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E021",
        offset: None,
        syntax_error: SyntaxError::Missing,
        level: ReportingLevel::Message,
        description: "UNH S009 without its controlling agency (DE 0051).",
    },
    FaultCase {
        id: "E031",
        bytes: include_bytes!("../faults/E031.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E031",
        offset: None,
        syntax_error: SyntaxError::CharacterSetNotSupported,
        level: ReportingLevel::Interchange,
        description: "A syntax identifier (DE 0001) that names no repertoire.",
    },
    FaultCase {
        id: "E032",
        bytes: include_bytes!("../faults/E032.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E032",
        offset: Some(85),
        syntax_error: SyntaxError::DuplicateDetected,
        level: ReportingLevel::Message,
        description: "Two messages with the same reference (DE 0062).",
    },
    FaultCase {
        id: "E036",
        bytes: include_bytes!("../faults/E036.edi"),
        check: FaultCheck::Parse,
        limit: Some(FaultLimit::MaxSegments(3)),
        code: "E036",
        offset: Some(77),
        syntax_error: SyntaxError::Unspecified,
        level: ReportingLevel::Interchange,
        description: "More segments than max_segments (3).",
    },
    FaultCase {
        id: "E038",
        bytes: include_bytes!("../faults/E038.edi"),
        check: FaultCheck::Charset,
        limit: None,
        code: "E038",
        offset: Some(73),
        syntax_error: SyntaxError::InvalidCharacters,
        level: ReportingLevel::DataElement,
        description: "Lowercase letters in a UNOA interchange.",
    },
    FaultCase {
        id: "E039",
        bytes: include_bytes!("../faults/E039.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E039",
        offset: None,
        syntax_error: SyntaxError::CharacterSetNotSupported,
        level: ReportingLevel::Interchange,
        description: "UNOX (code extension), which this crate does not decode.",
    },
    FaultCase {
        id: "E042",
        bytes: include_bytes!("../faults/E042.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E042",
        offset: None,
        syntax_error: SyntaxError::LowerLevelEmpty,
        level: ReportingLevel::Interchange,
        description: "An interchange with no message and no group (ISO 9735-1 §7.1).",
    },
    FaultCase {
        id: "E043",
        bytes: include_bytes!("../faults/E043.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E043",
        offset: Some(43),
        syntax_error: SyntaxError::Missing,
        level: ReportingLevel::Message,
        description: "A message with nothing between UNH and UNT (ISO 9735-1 §7.3).",
    },
    FaultCase {
        id: "E044",
        bytes: include_bytes!("../faults/E044.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E044",
        offset: Some(43),
        syntax_error: SyntaxError::Unspecified,
        level: ReportingLevel::Interchange,
        description: "A package (UNO…UNP), which this crate does not tokenize (ISO 9735-1 §7.9).",
    },
    FaultCase {
        id: "E046",
        bytes: include_bytes!("../faults/E046.edi"),
        check: FaultCheck::Syntax,
        limit: None,
        code: "E046",
        offset: Some(65),
        syntax_error: SyntaxError::Missing,
        level: ReportingLevel::Segment,
        description: "A segment with nothing but its tag (ISO 9735-1 §7.5).",
    },
    FaultCase {
        id: "E047",
        bytes: include_bytes!("../faults/E047.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E047",
        offset: Some(83),
        syntax_error: SyntaxError::TooManyRepetitions,
        level: ReportingLevel::Message,
        description: "A repeated DE 0074 in a syntax 4 UNT (ISO 9735-1 §7.5).",
    },
    FaultCase {
        id: "E048",
        bytes: include_bytes!("../faults/E048.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E048",
        offset: Some(81),
        syntax_error: SyntaxError::InvalidCharacterType,
        level: ReportingLevel::Message,
        description: "A letter in the numeric segment count (DE 0074).",
    },
    FaultCase {
        id: "E049",
        bytes: include_bytes!("../faults/E049.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E049",
        offset: Some(11),
        syntax_error: SyntaxError::DataElementTooLong,
        level: ReportingLevel::Interchange,
        description: "A 36-character sender identification; DE 0004 is an..35.",
    },
    FaultCase {
        id: "E050",
        bytes: include_bytes!("../faults/E050.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E050",
        offset: Some(27),
        syntax_error: SyntaxError::DataElementTooShort,
        level: ReportingLevel::Interchange,
        description: "A 5-digit preparation date; DE 0017 is n6 in syntax 3.",
    },
    FaultCase {
        id: "E052",
        bytes: include_bytes!("../faults/E052.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E052",
        offset: Some(145),
        syntax_error: SyntaxError::GroupsAndMessagesMixed,
        level: ReportingLevel::Message,
        description: "A group and an ungrouped message in one interchange (ISO 9735-1 §7.1).",
    },
    FaultCase {
        id: "E054",
        bytes: include_bytes!("../faults/E054.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E054",
        offset: Some(136),
        syntax_error: SyntaxError::ControlCountMismatch,
        level: ReportingLevel::Group,
        description: "UNE counts two messages; the group holds one.",
    },
    FaultCase {
        id: "E055",
        bytes: include_bytes!("../faults/E055.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E055",
        offset: Some(0),
        syntax_error: SyntaxError::Unspecified,
        level: ReportingLevel::Interchange,
        description: "An interactive interchange (UIB), which this crate does not support.",
    },
    FaultCase {
        id: "E056",
        bytes: include_bytes!("../faults/E056.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E056",
        offset: Some(65),
        syntax_error: SyntaxError::EnvelopeFunctionalityNotSupported,
        level: ReportingLevel::Message,
        description: "A security header (USH), which this crate does not support.",
    },
    FaultCase {
        id: "E057",
        bytes: include_bytes!("../faults/E057.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E057",
        offset: Some(65),
        syntax_error: SyntaxError::NotSupportedHere,
        level: ReportingLevel::Segment,
        description: "A U-tag that no service segment has (UNX).",
    },
    FaultCase {
        id: "E058",
        bytes: include_bytes!("../faults/E058.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E058",
        offset: Some(95),
        syntax_error: SyntaxError::InvalidOccurrenceOutsideMessage,
        level: ReportingLevel::Interchange,
        description: "A segment after the interchange trailer.",
    },
    FaultCase {
        id: "E058-una",
        bytes: include_bytes!("../faults/E058-una.edi"),
        check: FaultCheck::Parse,
        limit: None,
        code: "E058",
        offset: Some(95),
        syntax_error: SyntaxError::InvalidOccurrenceOutsideMessage,
        level: ReportingLevel::Interchange,
        description: "A second interchange (UNA) after the trailer: one input, one interchange (ISO 9735-2 §5).",
    },
    FaultCase {
        id: "E059",
        bytes: include_bytes!("../faults/E059.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E059",
        offset: Some(9),
        syntax_error: SyntaxError::SyntaxVersionNotSupported,
        level: ReportingLevel::Interchange,
        description: "Syntax version 5 (ISO 9735-1:2002 §2).",
    },
    FaultCase {
        id: "E060",
        bytes: include_bytes!("../faults/E060.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E060",
        offset: Some(27),
        syntax_error: SyntaxError::InvalidValue,
        level: ReportingLevel::Interchange,
        description: "Preparation date with month 13.",
    },
    FaultCase {
        id: "E061",
        bytes: include_bytes!("../faults/E061.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E061",
        offset: Some(43),
        syntax_error: SyntaxError::LowerLevelEmpty,
        level: ReportingLevel::Group,
        description: "A group with no message (ISO 9735-1:2002 §7.3).",
    },
    FaultCase {
        id: "E062",
        bytes: include_bytes!("../faults/E062.edi"),
        check: FaultCheck::Envelope,
        limit: None,
        code: "E062",
        offset: None,
        syntax_error: SyntaxError::CharacterSetNotSupported,
        level: ReportingLevel::Interchange,
        description: "UNOY declared in UCS-2 (DE 0133 5), which this crate does not decode.",
    },
];
