//! The wire encoding: repertoire (DE 0001) in the byte form DE 0133 selects,
//! the same on every encode, decode and write path.

use edifact::{
    Charset, EdifactError, Encoding, InterchangeBuilder, InterchangeHeader, MessageBuilder,
    MessageIdentifier, Party, PreparationDateTime, SyntaxVersion, Writer, decode_interchange,
    encode_interchange, from_bytes, sniff_encoding,
};
use std::borrow::Cow;

/// Every repertoire, with a non-ASCII character it carries (`None` for the
/// ASCII subsets).
const REPERTOIRES: &[(Charset, Option<char>)] = &[
    (Charset::UnoA, None),
    (Charset::UnoB, None),
    (Charset::UnoC, Some('ü')),
    (Charset::UnoD, Some('ł')),
    (Charset::UnoE, Some('Ж')),
    (Charset::UnoF, Some('Ω')),
    (Charset::UnoG, Some('Ħ')),
    (Charset::UnoH, Some('ŗ')),
    (Charset::UnoI, Some('ب')),
    (Charset::UnoJ, Some('א')),
    (Charset::UnoK, Some('ğ')),
    (Charset::UnoL, Some('€')),
    (Charset::UnoW, Some('漢')),
    (Charset::UnoY, Some('漢')),
];

fn text(charset: Charset, de0133: &str, value: &str) -> String {
    let encoding = if de0133.is_empty() {
        String::new()
    } else {
        format!("::{de0133}")
    };
    format!(
        "UNB+{}:4{encoding}+S+R+20260101:0900+1'FTX+AAA+++{value}'UNZ+0+1'",
        charset.syntax_identifier()
    )
}

#[test]
fn every_repertoire_and_de_0133_row_encodes_and_decodes_back() {
    for &(charset, sample) in REPERTOIRES {
        let value = sample.map_or_else(|| "PLAIN".to_owned(), |c| format!("X{c}Y"));
        let rows: &[&str] = if matches!(charset, Charset::UnoW | Charset::UnoY) {
            &["", "7"]
        } else {
            &["", "1", "2", "7"]
        };
        for &de0133 in rows {
            let text = text(charset, de0133, &value);
            let bytes = encode_interchange(&text)
                .unwrap_or_else(|e| panic!("{charset} DE 0133 {de0133:?}: {e}"));
            let decoded = decode_interchange(&bytes)
                .unwrap_or_else(|e| panic!("{charset} DE 0133 {de0133:?}: decode: {e}"));
            assert_eq!(&*decoded, text.as_bytes(), "{charset} DE 0133 {de0133:?}");

            let encoding = sniff_encoding(&bytes).unwrap().expect("a UNB");
            assert_eq!(encoding.charset(), charset);
            let utf8 = de0133 == "7" || matches!(charset, Charset::UnoW | Charset::UnoY);
            assert_eq!(encoding.is_utf8(), utf8, "{charset} DE 0133 {de0133:?}");
            if utf8 {
                assert!(
                    matches!(bytes, Cow::Borrowed(_)),
                    "{charset} in UTF-8 is borrowed"
                );
            }
        }
    }
}

#[test]
fn unoc_4_7_is_utf8_and_unoc_3_is_latin1() {
    let utf8 = "UNB+UNOC:4::7+S+R+20260101:0900+1'FTX+AAA+++Prüfung'UNZ+0+1'";
    assert_eq!(&*encode_interchange(utf8).unwrap(), utf8.as_bytes());

    let latin1 = "UNB+UNOC:3+S+R+260101:0900+1'FTX+AAA+++Prüfung'UNZ+0+1'";
    let bytes = encode_interchange(latin1).unwrap();
    assert!(bytes.windows(3).any(|w| w == b"r\xFCf"));
    assert_eq!(&*decode_interchange(&bytes).unwrap(), latin1.as_bytes());
}

#[test]
fn a_character_the_bytes_cannot_carry_is_refused_at_its_offset_in_the_text() {
    let text = "UNB+UNOC:3+S+R+260101:0900+1'FTX+AAA+++5 €'UNZ+0+1'";
    let at = text.find('€').unwrap();
    assert_eq!(
        encode_interchange(text).unwrap_err(),
        EdifactError::CharacterNotInRepertoire {
            charset: "UNOC",
            character: '€',
            offset: at,
        }
    );
}

#[test]
fn encoding_checks_bytes_and_leaves_the_repertoire_to_validation() {
    // Lower case is outside level A, but ASCII bytes carry it: encoding is the
    // inverse of the lenient decode, and validation reports the letter.
    let text = "UNB+UNOA:3+S+R+260101:0900+1'NAD+BY+Acme'UNZ+0+1'";
    assert!(matches!(
        encode_interchange(text).unwrap(),
        Cow::Borrowed(_)
    ));
    // A non-ASCII character has no byte in the ASCII subsets.
    let text = "UNB+UNOA:3+S+R+260101:0900+1'NAD+BY+MÜLLER'UNZ+0+1'";
    assert_eq!(encode_interchange(text).unwrap_err().stable_code(), "E038");
}

#[test]
fn ascii_text_and_text_without_unb_are_borrowed() {
    let ascii = "UNB+UNOC:3+S+R+260101:0900+1'BGM+220'UNZ+0+1'";
    assert!(matches!(
        encode_interchange(ascii).unwrap(),
        Cow::Borrowed(_)
    ));
    let bare = "NAD+BY+Müller'";
    assert!(matches!(encode_interchange(bare).unwrap(), Cow::Borrowed(b) if b == bare.as_bytes()));
}

#[test]
fn the_prologue_is_kept_in_both_directions() {
    let text = "\u{FEFF}\r\nUNB+UNOC:3+S+R+260101:0900+1'NAD+BY+Müller'UNZ+0+1'";
    let bytes = encode_interchange(text).unwrap();
    assert!(bytes.starts_with(b"\xEF\xBB\xBF\r\nUNB"));
    assert_eq!(&*decode_interchange(&bytes).unwrap(), text.as_bytes());

    // Offsets count from the start of the text, prologue included.
    let text = "\u{FEFF}UNB+UNOC:3+S+R+260101:0900+1'NAD+BY+€'UNZ+0+1'";
    let err = encode_interchange(text).unwrap_err();
    assert!(
        matches!(err, EdifactError::CharacterNotInRepertoire { offset, .. } if offset == text.find('€').unwrap())
    );
}

#[test]
fn encode_refuses_what_decode_refuses() {
    for (text, code) in [
        ("UNB+UNOC:4::5+S+R+20260101:0900+1'UNZ+0+1'", "E062"),
        ("UNB+UNOY:4::1+S+R+20260101:0900+1'UNZ+0+1'", "E062"),
        ("UNB+UNOX:4+S+R+20260101:0900+1'UNZ+0+1'", "E039"),
    ] {
        assert_eq!(
            encode_interchange(text).unwrap_err().stable_code(),
            code,
            "{text}"
        );
        assert_eq!(
            decode_interchange(text.as_bytes())
                .unwrap_err()
                .stable_code(),
            code,
            "{text}"
        );
    }
}

fn header(charset: Charset, de0133: Option<&str>) -> InterchangeHeader {
    let header = InterchangeHeader::new(
        charset,
        SyntaxVersion::V4,
        Party::new("S"),
        Party::new("R"),
        PreparationDateTime::new(2026, 1, 1, 9, 0).unwrap(),
        "1",
    );
    match de0133 {
        Some(value) => header.with_character_encoding(value),
        None => header,
    }
}

#[test]
fn raw_bytes_and_the_parsed_header_agree_on_every_row() {
    for &(charset, _) in REPERTOIRES {
        for de0133 in [
            None,
            Some("1"),
            Some("2"),
            Some("5"),
            Some("7"),
            Some("ZZZ"),
        ] {
            let header = header(charset, de0133);
            let from_header = header.encoding();
            let unb = edifact::segments_to_bytes([&header.to_segment().unwrap()]).unwrap();
            let from_bytes = sniff_encoding(&unb).map(|found| found.expect("a UNB"));
            assert_eq!(from_header, from_bytes, "{charset} {de0133:?}");
            assert_eq!(
                from_header,
                Encoding::new(charset, de0133),
                "{charset} {de0133:?}"
            );
            let parsed = InterchangeHeader::parse(&from_bytes_one(&unb)).unwrap();
            assert_eq!(parsed.encoding(), from_header, "{charset} {de0133:?}");
        }
    }
}

fn from_bytes_one(bytes: &[u8]) -> edifact::OwnedSegment {
    from_bytes(bytes).next().unwrap().unwrap().into_owned()
}

#[test]
fn display_names_the_byte_form_only_when_de_0133_changes_it() {
    assert_eq!(Encoding::from(Charset::UnoC).to_string(), "UNOC");
    assert_eq!(
        Encoding::new(Charset::UnoC, Some("7")).unwrap().to_string(),
        "UNOC in UTF-8"
    );
    assert_eq!(
        Encoding::new(Charset::UnoY, Some("7")).unwrap().to_string(),
        "UNOY"
    );
    assert_eq!(
        Encoding::from(Charset::UnoY),
        Encoding::new(Charset::UnoY, Some("7")).unwrap()
    );
}

// ── write paths ────────────────────────────────────────────────────────────────

#[test]
fn the_builder_writes_text_messages_in_the_header_encoding() {
    for (de0133, ue) in [(Some("7"), "ü".as_bytes()), (None, &b"\xFC"[..])] {
        let bytes = InterchangeBuilder::new(header(Charset::UnoC, de0133))
            .message("UNH+1+ORDERS:D:96A:UN'FTX+AAA+++Prüfung'UNT+3+1'")
            .build()
            .unwrap_or_else(|e| panic!("{de0133:?}: {e}"));
        assert!(bytes.windows(ue.len()).any(|w| w == ue), "{de0133:?}");
        let decoded = decode_interchange(&bytes).expect("decodes");
        let segments: Vec<_> = from_bytes(&decoded).collect::<Result<_, _>>().unwrap();
        assert_eq!(segments[2].component_str(3, 0), Some("Prüfung"));
    }
}

#[test]
fn the_builder_writes_segments_in_the_header_encoding() {
    let mut message =
        MessageBuilder::new(MessageIdentifier::new("1", "ORDERS", "D", "96A", "UN")).unwrap();
    message
        .write_composites("FTX", &[&["AAA"][..], &[], &[], &["Prüfung"]])
        .unwrap();
    let bytes = InterchangeBuilder::new(header(Charset::UnoC, Some("7")))
        .message_segments(message.finish().unwrap())
        .build()
        .unwrap();
    assert!(String::from_utf8(bytes).unwrap().contains("Prüfung"));
}

#[test]
fn the_repertoire_rule_is_the_same_in_both_byte_forms() {
    for de0133 in [None, Some("7")] {
        let mut writer = Writer::new(Vec::new());
        writer
            .begin_interchange(&header(Charset::UnoA, de0133))
            .unwrap();
        assert_eq!(
            writer
                .write_composites("NAD", &[&["BY"], &["Acme"]])
                .unwrap_err(),
            EdifactError::CharacterNotInRepertoire {
                charset: "UNOA",
                character: 'c',
                offset: 1,
            },
            "{de0133:?}"
        );
    }
}

#[test]
fn the_builder_refuses_a_text_message_outside_the_repertoire_at_its_offset() {
    let text = "UNH+1+ORDERS:D:96A:UN'NAD+BY+Acme'UNT+3+1'";
    for de0133 in [None, Some("7")] {
        let err = InterchangeBuilder::new(header(Charset::UnoA, de0133))
            .message(text)
            .build()
            .unwrap_err();
        assert_eq!(
            err,
            EdifactError::CharacterNotInRepertoire {
                charset: "UNOA",
                character: 'c',
                offset: text.find("cme").unwrap(),
            },
            "{de0133:?}"
        );
    }
}

#[test]
fn a_writer_bound_to_one_byte_form_refuses_a_header_declaring_the_other() {
    let mut writer = Writer::new(Vec::new()).with_encoding(Charset::UnoC);
    assert_eq!(
        writer
            .begin_interchange(&header(Charset::UnoC, Some("7")))
            .unwrap_err(),
        EdifactError::CharacterRepertoireMismatch {
            declared: "UNOC in UTF-8".to_owned(),
            writer: "UNOC".to_owned(),
        }
    );
    assert!(writer.finish().unwrap().is_empty());

    let utf8 = Encoding::new(Charset::UnoC, Some("7")).unwrap();
    let mut writer = Writer::new(Vec::new()).with_encoding(utf8);
    writer
        .begin_interchange(&header(Charset::UnoC, Some("7")))
        .unwrap();
    assert_eq!(writer.encoding(), Some(utf8));
}

#[cfg(feature = "serde")]
#[test]
fn a_universal_repertoire_never_deserializes_in_single_byte_form() {
    let encoding = Encoding::new(Charset::UnoC, Some("7")).unwrap();
    let json = serde_json::to_string(&encoding).unwrap();
    assert_eq!(serde_json::from_str::<Encoding>(&json).unwrap(), encoding);

    assert!(serde_json::from_str::<Encoding>(r#"{"charset":"UnoY","utf8":false}"#).is_err());
    assert!(serde_json::from_str::<Encoding>(r#"{"charset":"UnoW","utf8":false}"#).is_err());
    assert_eq!(
        serde_json::from_str::<Encoding>(r#"{"charset":"UnoA","utf8":false}"#).unwrap(),
        Encoding::from(Charset::UnoA)
    );
}

#[test]
fn custom_service_characters_in_builder_text_are_syntax_not_values() {
    use edifact::ServiceStringAdvice;
    let ssa = ServiceStringAdvice {
        component_sep: b'|',
        element_sep: b'!',
        decimal_mark: b',',
        release_char: Some(b'#'),
        repetition_sep: None,
        segment_term: b'~',
    };
    for de0133 in [None, Some("7")] {
        let built = InterchangeBuilder::new(header(Charset::UnoA, de0133))
            .with_service_string_advice(ssa)
            .message("UNH!1!ORDERS|D|96A|UN~FTX!AAA!!!A#!B~UNT!3!1~")
            .build()
            .unwrap_or_else(|e| panic!("{de0133:?}: {e}"));
        assert!(
            String::from_utf8(built)
                .unwrap()
                .contains("FTX!AAA!!!A#!B~")
        );
    }
}
