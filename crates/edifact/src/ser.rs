//! Custom serialization trait for EDIFACT.
//!
//! [`EdifactSerialize`] emits typed EDIFACT events rather than the generic
//! key/value tokens of standard `serde`.  This matches EDIFACT's positional,
//! qualifier-based data model — see `docs/writing.md` for the design rationale.

use crate::EdifactError;
use crate::event::{EdifactEvent, EventEmitter, WriterEmitter};
use std::io::Write;

// ── trait ─────────────────────────────────────────────────────────────────────

/// Types that can serialize themselves to an EDIFACT event stream.
///
/// Implement manually or derive with `#[derive(EdifactSerialize)]` from the
/// `edifact-derive` crate.
pub trait EdifactSerialize {
    /// Serialize `self` by emitting events into `emitter`.
    fn edifact_serialize<E: EventEmitter>(&self, emitter: &mut E) -> Result<(), EdifactError>;
}

/// Types that can serialize themselves as a composite EDIFACT element.
///
/// Implement this for custom composite structs used with
/// `#[edifact(composite)]` in derive macros.
pub trait EdifactCompositeSerialize {
    /// Serialize `self` as one composite element into `emitter`.
    fn edifact_serialize_composite<E: EventEmitter>(
        &self,
        emitter: &mut E,
    ) -> Result<(), EdifactError>;
}

impl EdifactCompositeSerialize for Vec<String> {
    fn edifact_serialize_composite<E: EventEmitter>(
        &self,
        emitter: &mut E,
    ) -> Result<(), EdifactError> {
        if self.is_empty() {
            return emitter.emit(EdifactEvent::element(""));
        }

        emitter.emit(EdifactEvent::element(&self[0]))?;
        for component in self.iter().skip(1) {
            emitter.emit(EdifactEvent::component(component))?;
        }
        Ok(())
    }
}

// ── blanket impls for scalar types ────────────────────────────────────────────

impl EdifactSerialize for str {
    #[inline]
    fn edifact_serialize<E: EventEmitter>(&self, emitter: &mut E) -> Result<(), EdifactError> {
        emitter.emit(EdifactEvent::element(self))
    }
}

impl EdifactSerialize for String {
    #[inline]
    fn edifact_serialize<E: EventEmitter>(&self, emitter: &mut E) -> Result<(), EdifactError> {
        emitter.emit(EdifactEvent::element(self.as_str()))
    }
}

/// `None` → empty element `""`; `Some(v)` → `v.edifact_serialize(emitter)`.
impl<T: EdifactSerialize> EdifactSerialize for Option<T> {
    fn edifact_serialize<E: EventEmitter>(&self, emitter: &mut E) -> Result<(), EdifactError> {
        match self {
            Some(v) => v.edifact_serialize(emitter),
            None => emitter.emit(EdifactEvent::element("")),
        }
    }
}

/// Each element is serialized independently (repeated segments for groups).
impl<T: EdifactSerialize> EdifactSerialize for Vec<T> {
    fn edifact_serialize<E: EventEmitter>(&self, emitter: &mut E) -> Result<(), EdifactError> {
        for item in self {
            item.edifact_serialize(emitter)?;
        }
        Ok(())
    }
}

/// Each element is serialized independently (repeated segments for groups).
impl<T: EdifactSerialize> EdifactSerialize for [T] {
    fn edifact_serialize<E: EventEmitter>(&self, emitter: &mut E) -> Result<(), EdifactError> {
        for item in self {
            item.edifact_serialize(emitter)?;
        }
        Ok(())
    }
}

macro_rules! impl_serialize_int {
    ($($t:ty),+ $(,)?) => {
        $(
            impl EdifactSerialize for $t {
                fn edifact_serialize<E: EventEmitter>(&self, emitter: &mut E) -> Result<(), EdifactError> {
                    // 42-byte buffer: i128::MIN is 40 chars; 2 spare bytes as safety margin.
                    use std::io::Write as _;
                    let mut buf = [0u8; 42];
                    let mut w: &mut [u8] = &mut buf;
                    if write!(w, "{self}").is_ok() {
                        let written = 42 - w.len();
                        // Display output for all integer/bool types is ASCII-only.
                        let s = std::str::from_utf8(&buf[..written]).map_err(|_| EdifactError::InvalidUtf8)?;
                        emitter.emit(EdifactEvent::element(s))
                    } else {
                        // Extraordinary case: fall back to heap to avoid any panic.
                        let s = format!("{self}");
                        emitter.emit(EdifactEvent::element(&s))
                    }
                }
            }
        )+
    };
}

// Boolean is also bounded (max "false" = 5 bytes).
impl_serialize_int!(
    u8, u16, u32, u64, u128, usize, i8, i16, i32, i64, i128, isize, bool
);

// ── decimal-mark-aware float wrapper ─────────────────────────────────────────

/// Decimal-mark-aware wrapper for numeric serialization.
///
/// Rust's [`Display`][std::fmt::Display] always writes `.` as the decimal
/// separator. An EDIFACT interchange may declare a different decimal mark in its
/// `UNA` service string — `,` is the common alternative — and this wrapper is
/// what routes a value through that setting.
///
/// # Required for float serialization
///
/// `edifact` deliberately provides **no** blanket `EdifactSerialize` impl for
/// `f32`/`f64`, so that the decimal-mark intent is always explicit at the call
/// site rather than silently defaulted:
///
/// ```
/// use edifact::{DecimalFloat, EdifactEvent, EdifactSerialize, VecEmitter};
///
/// let mut emitter = VecEmitter::default();
/// DecimalFloat(12.5_f64).edifact_serialize(&mut emitter)?;
/// assert!(matches!(&emitter.events[0], EdifactEvent::Element { value } if value == "12.5"));
/// # Ok::<(), edifact::EdifactError>(())
/// ```
///
/// When the emitter's [`EventEmitter::decimal_mark`] is `b','`, the same value
/// goes out as `"12,5"`.
///
/// # Inner types
///
/// Anything that implements [`Display`][std::fmt::Display] and renders a decimal
/// point: `f32`, `f64`, `rust_decimal::Decimal`, `bigdecimal::BigDecimal`, and so
/// on. There is deliberately only one wrapper — a float-only variant alongside a
/// `Display` one meant the two could (and did) disagree about non-finite values.
///
/// # Non-finite values are refused
///
/// `NaN` and the infinities have no EDIFACT representation, so serializing one
/// is [`EdifactError::NonFiniteNumber`] rather than a wire format no receiver can
/// parse:
///
/// ```
/// use edifact::{DecimalFloat, EdifactError, EdifactSerialize, VecEmitter};
///
/// let mut emitter = VecEmitter::default();
/// let err = DecimalFloat(f64::NAN).edifact_serialize(&mut emitter).unwrap_err();
/// assert!(matches!(err, EdifactError::NonFiniteNumber { .. }));
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DecimalFloat<T>(pub T);

impl<T: std::fmt::Display> std::fmt::Display for DecimalFloat<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// Reads an ISO 9735-1 §10 number with either decimal mark.
///
/// ```
/// use edifact::DecimalFloat;
///
/// assert_eq!("12,5".parse(), Ok(DecimalFloat(12.5_f64)));
/// assert!("+12.5".parse::<DecimalFloat<f64>>().is_err());
/// assert!("NaN".parse::<DecimalFloat<f64>>().is_err());
/// ```
impl<T: std::str::FromStr> std::str::FromStr for DecimalFloat<T> {
    type Err = ParseDecimalError;

    fn from_str(value: &str) -> Result<Self, ParseDecimalError> {
        parse_decimal(value)
            .map(Self)
            .ok_or_else(|| ParseDecimalError(value.to_owned()))
    }
}

/// A text that is no ISO 9735-1 §10 number, or none of the target type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseDecimalError(String);

impl std::fmt::Display for ParseDecimalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{:?} is not a decimal number",
            crate::error::escape_control(&self.0)
        )
    }
}

impl std::error::Error for ParseDecimalError {}

/// `value` as text with `mark` as its decimal mark. Only `,` replaces the
/// `.` every number type writes: ISO 9735-1 §10 knows no third mark.
pub(crate) fn decimal_text(
    value: &dyn std::fmt::Display,
    mark: u8,
) -> Result<String, EdifactError> {
    let text = value.to_string();
    let bare = text.strip_prefix(['+', '-']).unwrap_or(&text);
    if ["nan", "inf", "infinity"]
        .iter()
        .any(|word| bare.eq_ignore_ascii_case(word))
    {
        return Err(EdifactError::NonFiniteNumber { value: text });
    }
    Ok(match mark {
        b',' => text.replace('.', ","),
        _ => text,
    })
}

/// `value` as a `T` when it is an ISO 9735-1 §10 number.
pub(crate) fn parse_decimal<T: std::str::FromStr>(value: &str) -> Option<T> {
    if !crate::directory_validator::is_iso6093_numeric(value) {
        return None;
    }
    if value.contains(',') {
        value.replace(',', ".").parse().ok()
    } else {
        value.parse().ok()
    }
}

impl<T: std::fmt::Display> EdifactSerialize for DecimalFloat<T> {
    #[inline]
    fn edifact_serialize<E: EventEmitter>(&self, emitter: &mut E) -> Result<(), EdifactError> {
        let text = decimal_text(&self.0, emitter.decimal_mark())?;
        emitter.emit(EdifactEvent::element(&text))
    }
}

/// Serialize `value` to the given [`Write`] implementation.
pub fn to_writer<T, W>(inner: W, value: &T) -> Result<(), EdifactError>
where
    T: EdifactSerialize,
    W: Write,
{
    let mut emitter = WriterEmitter::new(inner);
    value.edifact_serialize(&mut emitter)?;
    emitter.finish().map(|_| ())
}

/// Serialize `value` to an owned `Vec<u8>`.
pub fn to_bytes<T: EdifactSerialize>(value: &T) -> Result<Vec<u8>, EdifactError> {
    let mut buf = Vec::new();
    to_writer(&mut buf, value)?;
    Ok(buf)
}

/// Serialize `value` to a UTF-8 `String`.
///
/// # Allocations
///
/// Allocates one `Vec<u8>` via [`to_bytes`].  The subsequent conversion to
/// `String` reuses that allocation in-place via [`String::from_utf8`] — no
/// second allocation occurs.  When you only need raw bytes (e.g. for a network
/// write), prefer [`to_bytes`] directly.
pub fn to_edifact_string<T: EdifactSerialize>(value: &T) -> Result<String, EdifactError> {
    let bytes = to_bytes(value)?;
    String::from_utf8(bytes).map_err(|_| EdifactError::InvalidUtf8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{EdifactEvent, VecEmitter};

    struct BgmSegment {
        doc_name_code: String,
        pruef_id: String,
        msg_function: Option<String>,
    }

    impl EdifactSerialize for BgmSegment {
        fn edifact_serialize<E: EventEmitter>(&self, emitter: &mut E) -> Result<(), EdifactError> {
            emitter.emit(EdifactEvent::start("BGM"))?;
            emitter.emit(EdifactEvent::element(&self.doc_name_code))?;
            emitter.emit(EdifactEvent::element(&self.pruef_id))?;
            self.msg_function.edifact_serialize(emitter)?;
            emitter.emit(EdifactEvent::EndSegment)?;
            Ok(())
        }
    }

    #[test]
    fn vec_emitter_captures_segment_events() {
        let seg = BgmSegment {
            doc_name_code: "E03".to_owned(),
            pruef_id: "11042".to_owned(),
            msg_function: None,
        };
        let mut emitter = VecEmitter::default();
        seg.edifact_serialize(&mut emitter).unwrap();

        assert_eq!(emitter.events[0], EdifactEvent::start("BGM".to_owned()));
        assert_eq!(emitter.events.last(), Some(&EdifactEvent::EndSegment));
    }

    #[test]
    fn to_bytes_produces_valid_edifact() {
        let seg = BgmSegment {
            doc_name_code: "E03".to_owned(),
            pruef_id: "11042".to_owned(),
            msg_function: Some("9".to_owned()),
        };
        let bytes = to_bytes(&seg).unwrap();
        assert_eq!(std::str::from_utf8(&bytes).unwrap(), "BGM+E03+11042+9'");
    }

    #[test]
    fn option_none_emits_empty_element() {
        let val: Option<String> = None;
        let mut emitter = VecEmitter::default();
        val.edifact_serialize(&mut emitter).unwrap();
        assert_eq!(emitter.events[0], EdifactEvent::element(String::new()));
    }

    #[test]
    fn option_some_emits_value() {
        let val: Option<String> = Some("TEST".to_owned());
        let mut emitter = VecEmitter::default();
        val.edifact_serialize(&mut emitter).unwrap();
        assert_eq!(emitter.events[0], EdifactEvent::element("TEST".to_owned()));
    }

    #[test]
    fn integer_types_serialize_without_alloc() {
        let mut emitter = VecEmitter::default();
        42u32.edifact_serialize(&mut emitter).unwrap();
        assert_eq!(emitter.events[0], EdifactEvent::element("42".to_owned()));
        // i128::MIN should fit exactly in the 40-byte buffer
        let mut emitter2 = VecEmitter::default();
        i128::MIN.edifact_serialize(&mut emitter2).unwrap();
        assert_eq!(
            emitter2.events[0],
            EdifactEvent::element("-170141183460469231731687303715884105728".to_owned())
        );
    }

    #[test]
    fn float_extremes_do_not_panic() {
        use super::DecimalFloat;
        // Rust Display for f64 picks the shortest round-trip form; a 320-byte buffer covers all values.
        let mut emitter = VecEmitter::default();
        DecimalFloat(f64::MAX)
            .edifact_serialize(&mut emitter)
            .unwrap();
        let s = match &emitter.events[0] {
            EdifactEvent::Element { value } => value.clone(),
            _ => panic!("expected Element event"),
        };
        assert!(!s.is_empty());
        // f32::MAX too
        let mut emitter2 = VecEmitter::default();
        DecimalFloat(f32::MAX)
            .edifact_serialize(&mut emitter2)
            .unwrap();
        assert!(matches!(&emitter2.events[0], EdifactEvent::Element { .. }));
    }

    #[test]
    fn vec_serializes_each_item() {
        let segments = vec![
            BgmSegment {
                doc_name_code: "E03".to_owned(),
                pruef_id: "11042".to_owned(),
                msg_function: None,
            },
            BgmSegment {
                doc_name_code: "E01".to_owned(),
                pruef_id: "11043".to_owned(),
                msg_function: None,
            },
        ];
        let bytes = to_bytes(&segments).unwrap();
        let s = std::str::from_utf8(&bytes).unwrap();
        assert!(s.contains("BGM+E03+11042"));
        assert!(s.contains("BGM+E01+11043"));
    }
}
