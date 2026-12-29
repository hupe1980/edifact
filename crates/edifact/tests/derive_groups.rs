//! Structs for segment groups: `#[edifact(group = "SG…")]`.
//!
//! The shape is that of a transaction message with nested groups, where the
//! same tag occurs at several levels: SG4(IDE){DTM, SG5(LOC), SG6(RFF){DTM},
//! SG8(SEQ){RFF, SG10(CCI){CAV}}}.
#![cfg(feature = "derive")]

use edifact::{EdifactDeserialize, EdifactError, EdifactSerialize, Segment, from_bytes};

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
#[edifact(segment = "BGM")]
struct Bgm {
    #[edifact(element = 0)]
    value: String,
}

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
#[edifact(segment = "NAD")]
struct Nad {
    #[edifact(element = 0)]
    value: String,
}

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
#[edifact(segment = "DTM")]
struct Dtm {
    #[edifact(element = 0)]
    value: String,
}

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
#[edifact(segment = "IDE", qualifier = "24")]
struct Ide {
    #[edifact(element = 1)]
    value: String,
}

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
#[edifact(segment = "LOC", qualifier = "172")]
struct Loc {
    #[edifact(element = 1)]
    value: String,
}

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
#[edifact(segment = "RFF")]
struct Rff {
    #[edifact(element = 0)]
    value: String,
}

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
#[edifact(segment = "SEQ")]
struct Seq {
    #[edifact(element = 0)]
    value: String,
}

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
#[edifact(segment = "CCI")]
struct Cci {
    #[edifact(element = 0)]
    value: String,
}

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
#[edifact(segment = "CAV")]
struct Cav {
    #[edifact(element = 0)]
    value: String,
}

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
#[edifact(group = "SG10")]
struct Sg10 {
    cci: Cci,
    cav: Vec<Cav>,
}

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
#[edifact(group = "SG8")]
struct Sg8 {
    seq: Seq,
    rff: Vec<Rff>,
    #[edifact(group)]
    sg10: Vec<Sg10>,
}

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
#[edifact(group = "SG6")]
struct Sg6 {
    rff: Rff,
    dtm: Vec<Dtm>,
}

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
#[edifact(group = "SG5")]
struct Sg5 {
    loc: Loc,
}

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
#[edifact(group = "SG4")]
struct Sg4 {
    ide: Ide,
    dtm: Vec<Dtm>,
    #[edifact(group)]
    sg5: Option<Sg5>,
    #[edifact(group)]
    sg6: Vec<Sg6>,
    #[edifact(group)]
    sg8: Vec<Sg8>,
}

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
#[edifact(group = "SG2")]
struct Sender {
    #[edifact(qualifier = "MS")]
    nad: Nad,
}

#[derive(Debug, PartialEq, EdifactDeserialize, EdifactSerialize)]
struct Message {
    bgm: Bgm,
    dtm: Option<Dtm>,
    #[edifact(group)]
    sender: Sender,
    #[edifact(qualifier = "MR")]
    receiver: Option<Nad>,
    #[edifact(group)]
    transactions: Vec<Sg4>,
}

/// The same head, reading only what it knows.
#[derive(Debug, PartialEq, EdifactDeserialize)]
#[edifact(allow_unplaced)]
struct Head {
    bgm: Bgm,
    #[edifact(group)]
    sender: Sender,
}

fn segments(input: &str) -> Vec<Segment<'_>> {
    from_bytes(input.as_bytes())
        .collect::<Result<_, _>>()
        .expect("parses")
}

fn read(input: &str) -> Result<Message, EdifactError> {
    Message::edifact_deserialize(&segments(input))
}

const BODY: &str = "BGM+E01'DTM+137'NAD+MS'NAD+MR'\
    IDE+24+A'DTM+92'DTM+93'LOC+172+L1'RFF+Z13'DTM+Z20'RFF+TN'\
    SEQ+Z01'RFF+Z19'CCI+Z30'CAV+Z74'CAV+Z75'CCI+Z15'SEQ+Z02'\
    IDE+24+B'RFF+Z13'";

#[test]
fn every_segment_lands_in_its_own_group() {
    let message = read(BODY).expect("fits");
    assert_eq!(message.dtm.as_ref().unwrap().value, "137");
    assert_eq!(message.receiver.as_ref().unwrap().value, "MR");
    let [a, b] = &message.transactions[..] else {
        panic!("{message:?}")
    };
    // The same tags at four levels: each stays where the message has it.
    assert_eq!(a.ide.value, "A");
    assert_eq!(
        a.dtm.iter().map(|d| &d.value[..]).collect::<Vec<_>>(),
        ["92", "93"]
    );
    assert_eq!(a.sg5.as_ref().unwrap().loc.value, "L1");
    assert_eq!(a.sg6.len(), 2);
    assert_eq!(a.sg6[0].dtm[0].value, "Z20");
    assert!(a.sg6[1].dtm.is_empty());
    assert_eq!(a.sg8.len(), 2);
    assert_eq!(a.sg8[0].rff[0].value, "Z19");
    assert_eq!(a.sg8[0].sg10.len(), 2);
    assert_eq!(a.sg8[0].sg10[0].cav.len(), 2);
    assert!(a.sg8[1].rff.is_empty());
    assert_eq!(b.ide.value, "B");
    assert_eq!(b.sg6.len(), 1);
    assert!(b.sg8.is_empty() && b.sg5.is_none());
}

#[test]
fn a_message_with_groups_round_trips() {
    let message = read(BODY).unwrap();
    assert_eq!(edifact::to_edifact_string(&message).unwrap(), BODY);
}

#[test]
fn the_envelope_around_a_message_is_not_its_content() {
    let whole =
        format!("UNB+UNOC:3+S+R+260101:0900+1'UNH+1+UTILMD:D:11A:UN'{BODY}UNT+20+1'UNZ+1+1'");
    assert_eq!(read(&whole).unwrap(), read(BODY).unwrap());
    let windows: Vec<Message> = edifact::deserialize_messages(whole.as_bytes())
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(windows, [read(BODY).unwrap()]);
}

/// Nothing is lost silently: a segment without a place is an error naming it.
#[test]
fn a_segment_that_fits_no_field_is_refused() {
    let error = read("BGM+E01'NAD+MS'IDE+24+A'QTY+1'").unwrap_err();
    assert!(
        matches!(&error, EdifactError::SegmentNotPlaced { tag, .. } if tag == "QTY"),
        "{error}"
    );
    // A second value for a field that holds one.
    let error = read("BGM+E01'BGM+E02'NAD+MS'").unwrap_err();
    assert!(
        matches!(&error, EdifactError::TooManySegmentOccurrences { tag, max: 1, .. } if tag == "BGM"),
        "{error}"
    );
    let error = read("BGM+E01'NAD+MS'IDE+24+A'LOC+172+1'LOC+172+2'").unwrap_err();
    assert!(
        matches!(&error, EdifactError::TooManyGroupOccurrences { group, max: 1, .. } if group == "SG5"),
        "{error}"
    );
}

#[test]
fn a_missing_mandatory_place_names_its_segment_and_group() {
    for (input, expected) in [("NAD+MS'", "BGM"), ("BGM+E01'", "NAD")] {
        match read(input).unwrap_err() {
            EdifactError::MissingSegment {
                tag,
                expected_position,
            } => assert_eq!((&tag[..], &expected_position[..]), (expected, "Message")),
            other => panic!("{other}"),
        }
    }
}

#[test]
fn allow_unplaced_skips_what_the_struct_does_not_model() {
    let head = Head::edifact_deserialize(&segments(BODY)).unwrap();
    assert_eq!(head.sender.nad.value, "MS");
    // One value too many for a field is still refused.
    assert!(Head::edifact_deserialize(&segments("BGM+1'BGM+2'NAD+MS'")).is_err());
}

/// A field's qualifier is what reading selects by, so writing refuses another.
#[test]
fn a_qualified_field_is_written_only_with_its_qualifier() {
    let mut message = read(BODY).unwrap();
    message.receiver.as_mut().unwrap().value = "BY".to_owned();
    let error = edifact::to_edifact_string(&message).unwrap_err();
    assert!(
        matches!(&error, EdifactError::InvalidFieldValue { tag, element_index: 0, value }
            if tag == "NAD" && value == "BY"),
        "{error}"
    );
}
