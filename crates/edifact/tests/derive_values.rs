//! What a derived segment struct reads and writes, value by value: whatever it
//! accepts it writes back unchanged, and what it cannot hold it refuses.
#![cfg(feature = "derive")]

use edifact::{
    DecimalFloat, EdifactCompositeDeserialize, EdifactCompositeSerialize, EdifactDeserialize,
    EdifactError, EdifactSerialize, ServiceStringAdvice, WriterEmitter, from_bytes,
    to_edifact_string,
};

fn read<T: EdifactDeserialize>(input: &str) -> Result<T, EdifactError> {
    edifact::deserialize_str(input)
}

/// `input` reads as a `T` that is written as `input` again.
fn round_trips<T: EdifactDeserialize + EdifactSerialize>(input: &str) -> T {
    let value: T = read(input).unwrap_or_else(|e| panic!("{input}: {e}"));
    let segment = input.rsplit_once(".?*'").map_or(input, |(_, s)| s);
    let mut written = WriterEmitter::with_una(
        Vec::new(),
        ServiceStringAdvice {
            repetition_sep: Some(b'*'),
            ..ServiceStringAdvice::default()
        },
    )
    .unwrap();
    value.edifact_serialize(&mut written).unwrap();
    let written = String::from_utf8(written.finish().unwrap()).unwrap();
    assert_eq!(&written["UNA:+.?*'".len()..], segment);
    value
}

fn invalid(error: &EdifactError) -> (&str, usize, &str) {
    match error {
        EdifactError::InvalidFieldValue {
            tag,
            element_index,
            value,
        } => (tag, *element_index, value),
        other => panic!("{other}"),
    }
}

// ── numbers ──────────────────────────────────────────────────────────────────

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
#[edifact(segment = "QTY")]
struct Qty {
    #[edifact(element = 0, component = 0)]
    code: u32,
    #[edifact(element = 0, component = 1)]
    amount: f64,
    #[edifact(element = 1)]
    exact: Option<DecimalFloat<f32>>,
}

#[test]
fn a_decimal_is_written_with_the_mark_in_use_and_read_with_either() {
    let qty: Qty = round_trips("QTY+21:12.5+0.25'");
    assert_eq!((qty.amount, qty.exact), (12.5, Some(DecimalFloat(0.25))));
    assert_eq!(read::<Qty>("QTY+21:12,5+0,25'").unwrap(), qty);

    let comma = ServiceStringAdvice {
        decimal_mark: b',',
        ..ServiceStringAdvice::default()
    };
    let mut emitter = WriterEmitter::with_una(Vec::new(), comma).unwrap();
    qty.edifact_serialize(&mut emitter).unwrap();
    assert_eq!(emitter.finish().unwrap(), b"UNA:+,? 'QTY+21:12,5+0,25'");
}

#[test]
fn a_value_that_is_no_number_names_its_element() {
    for value in ["NaN", "inf", "+1", "1.", "1 0", ""] {
        let result = read::<Qty>(&format!("QTY+21:{value}'"));
        if value.is_empty() {
            assert!(matches!(
                result,
                Err(EdifactError::MissingRequiredComponent {
                    element_index: 0,
                    component_index: 1,
                    ..
                })
            ));
        } else {
            let error = result.unwrap_err();
            let shown = if value == "+1" { "" } else { value };
            // `+` is the element separator: the component is absent.
            if shown.is_empty() {
                assert_eq!(error.stable_code(), "E021");
            } else {
                assert_eq!(invalid(&error), ("QTY", 0, value));
            }
        }
    }
    assert_eq!(
        invalid(&read::<Qty>("QTY+x:1'").unwrap_err()),
        ("QTY", 0, "x")
    );
    let nan = Qty {
        code: 1,
        amount: f64::NAN,
        exact: None,
    };
    assert_eq!(to_edifact_string(&nan).unwrap_err().stable_code(), "E040");
}

// ── repetitions ──────────────────────────────────────────────────────────────

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
#[edifact(segment = "RFF")]
struct Numbers {
    #[edifact(element = 0, component = 0)]
    code: String,
    #[edifact(element = 0, component = 1, repeat)]
    numbers: Vec<u32>,
    #[edifact(element = 1)]
    single: Option<String>,
}

#[test]
fn repetitions_round_trip_and_none_is_an_empty_list() {
    assert_eq!(
        round_trips::<Numbers>("UNA:+.?*'RFF+ON:1*ON:2*ON:3+X'").numbers,
        [1, 2, 3]
    );
    assert!(
        round_trips::<Numbers>("UNA:+.?*'RFF+ON+X'")
            .numbers
            .is_empty()
    );
}

#[test]
fn a_repetition_no_field_holds_is_refused() {
    let error = read::<Numbers>("UNA:+.?*'RFF+ON:1+X*Y'").unwrap_err();
    assert!(
        matches!(
            &error,
            EdifactError::TooManyRepetitions {
                element_index: 1,
                max: 1,
                actual: 2,
                ..
            }
        ),
        "{error}"
    );
    // `code` is one value for all occurrences.
    let error = read::<Numbers>("UNA:+.?*'RFF+ON:1*AB:2'").unwrap_err();
    assert_eq!(invalid(&error), ("RFF", 0, "AB"));
}

// ── composites ───────────────────────────────────────────────────────────────

#[derive(Debug, PartialEq, EdifactCompositeDeserialize, EdifactCompositeSerialize)]
struct Place {
    id: String,
    list: Option<String>,
}

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
#[edifact(segment = "LOC")]
struct Loc {
    code: String,
    #[edifact(element = 1, composite)]
    place: Option<Place>,
    #[edifact(element = 2)]
    after: Option<String>,
}

#[test]
fn an_absent_composite_is_none() {
    assert_eq!(round_trips::<Loc>("LOC+7++X'").place, None);
    assert_eq!(round_trips::<Loc>("LOC+7+A:9+X'").place.unwrap().id, "A");
}

#[test]
fn a_component_missing_from_a_composite_names_segment_and_element() {
    let error = read::<Loc>("LOC+7+:9'").unwrap_err();
    assert!(
        matches!(&error, EdifactError::MissingRequiredComponent { tag, element_index: 1, component_index: 0 }
            if tag == "LOC"),
        "{error}"
    );
}

// ── qualifiers ───────────────────────────────────────────────────────────────

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
#[edifact(segment = "NAD", qualifier = "M*")]
struct MarketParty {
    #[edifact(element = 0)]
    role: String,
    #[edifact(element = 1)]
    id: String,
}

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
#[edifact(segment = "NAD", qualifier = "BY")]
struct Buyer {
    #[edifact(element = 1)]
    id: String,
}

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
struct Parties {
    buyer: Option<Buyer>,
    market: Vec<MarketParty>,
}

#[test]
fn a_qualifier_pattern_reads_and_writes_the_code_it_matched() {
    let party: MarketParty = round_trips("NAD+MR+1'");
    assert_eq!(party.role, "MR");
    let other = MarketParty {
        role: "BY".to_owned(),
        ..party
    };
    assert_eq!(
        invalid(&to_edifact_string(&other).unwrap_err()),
        ("NAD", 0, "BY")
    );
}

/// An optional field is absent when only segments of another qualifier are
/// there, not an error.
#[test]
fn an_optional_field_uses_its_types_qualifier() {
    let parties: Parties = read("NAD+MS+1'NAD+MR+2'").unwrap();
    assert_eq!(parties.buyer, None);
    assert_eq!(parties.market.len(), 2);
    let parties: Parties = read("NAD+MS+1'NAD+BY+3'").unwrap();
    assert_eq!(parties.buyer.unwrap().id, "3");
}

// ── names ────────────────────────────────────────────────────────────────────

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
struct Awkward {
    segments: Buyer,
    emitter: Vec<MarketParty>,
}

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
#[edifact(segment = "TST")]
struct AwkwardSegment {
    segments: String,
    r#type: String,
    emitter: Option<u8>,
}

#[test]
fn field_names_do_not_clash_with_generated_code() {
    round_trips::<Awkward>("NAD+BY+1'NAD+MS+2'");
    round_trips::<AwkwardSegment>("TST+a+b+1'");
    let parsed: Vec<_> = from_bytes(b"NAD+BY+1'").collect::<Result<_, _>>().unwrap();
    assert!(
        Awkward::edifact_deserialize(&parsed)
            .unwrap()
            .emitter
            .is_empty()
    );
}
