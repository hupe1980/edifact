//! A `CONTRL` from a `ContrlSubject` and `ContrlLocation`s: built from a scan,
//! by hand for faults another checker found, or later from stored values.

use edifact::contrl::{
    Action, ActionPolicy, Contrl, ContrlIdentifier, ContrlLocation, ContrlOptions, ContrlSubject,
    RejectionScope, ReportingLevel, SyntaxError,
};
use edifact::{
    Charset, EdifactError, GroupIdentity, InterchangeAddress, InterchangeHeader, MessageIdentity,
    Party, SyntaxVersion, from_bytes,
};

const UNB: &str = "UNB+UNOC:3+4012345000023:500+9900357000004:500+261001:0700+IC9'";
const UCI: &str = "UCI+IC9+4012345000023:500+9900357000004:500";
const GOOD_1: &str = "UNH+1+UTILMD:D:11A:UN:S2.1'BGM+E03+X'UNT+3+1'";

fn bdew() -> ContrlOptions {
    ContrlOptions::new()
        .identifier(
            ContrlIdentifier::syntax_3()
                .with_association("2.0b")
                .expect("an..6"),
        )
        .actions(
            ActionPolicy::new()
                .permit(
                    ReportingLevel::Interchange,
                    &[Action::Acknowledged, Action::Rejected],
                )
                .permit(ReportingLevel::Message, &[Action::Rejected]),
        )
        .rejection(RejectionScope::Interchange)
}

fn address() -> InterchangeAddress {
    InterchangeAddress::new(
        Charset::UnoC,
        SyntaxVersion::V3,
        Party::new("4012345000023").with_qualifier("500"),
        Party::new("9900357000004").with_qualifier("500"),
        "IC9",
    )
    .expect("valid address")
}

fn utilmd(reference: &str) -> MessageIdentity {
    MessageIdentity::new(reference, "UTILMD", "D", "11A", "UN")
        .and_then(|id| id.with_association_code("S2.1"))
        .expect("valid identity")
}

fn wire(contrl: Contrl) -> String {
    contrl
        .with_message_reference("ACK1")
        .expect("valid DE 0062")
        .to_edifact_string()
        .expect("renders")
}

fn invalid_input(result: Result<impl std::fmt::Debug, EdifactError>) -> EdifactError {
    match result {
        Err(error @ EdifactError::InvalidContrlInput { .. }) => {
            assert_eq!(error.stable_code(), "E073");
            error
        }
        other => panic!("expected InvalidContrlInput, got {other:?}"),
    }
}

// ── faults found by another checker ─────────────────────────────────────

#[test]
fn hand_built_subject_gives_the_bdew_per_message_report() {
    let subject = ContrlSubject::new(address())
        .with_message(utilmd("2"))
        .expect("ungrouped");
    let faults =
        [ContrlLocation::ucd(0, 2, 1, SyntaxError::InvalidValue).expect("permitted level")];
    let contrl = Contrl::from_locations(&subject, &faults, &bdew()).expect("only 4s");
    assert_eq!(
        wire(contrl),
        format!(
            "UNH+ACK1+CONTRL:D:3:UN:2.0b'{UCI}+4'UCM+2+UTILMD:D:11A:UN:S2.1+4'UCS+2'UCD+12+1'UNT+6+ACK1'"
        )
    );
}

#[test]
fn whole_interchange_scope_names_only_the_rejected_message() {
    let subject = ContrlSubject::new(address())
        .with_message(utilmd("1"))
        .and_then(|s| s.with_message(utilmd("2")))
        .expect("ungrouped");
    let faults =
        [ContrlLocation::ucs(1, 2, SyntaxError::NotSupportedHere).expect("permitted level")];
    let contrl = Contrl::from_locations(&subject, &faults, &bdew()).expect("only 4s");
    assert_eq!(
        wire(contrl),
        format!(
            "UNH+ACK1+CONTRL:D:3:UN:2.0b'{UCI}+4'UCM+2+UTILMD:D:11A:UN:S2.1+4'UCS+2+15'UNT+5+ACK1'"
        )
    );
}

#[test]
fn a_service_segment_fault_names_the_segment_and_its_element() {
    let subject = ContrlSubject::new(address())
        .with_message(utilmd("2"))
        .expect("ungrouped");
    let fault = ContrlLocation::ucm(0, SyntaxError::ControlCountMismatch)
        .and_then(|l| l.with_service_segment("UNT"))
        .and_then(|l| l.with_element(2))
        .expect("UNT on UCM");
    let contrl = Contrl::from_locations(&subject, &[fault], &bdew()).expect("only 4s");
    assert_eq!(
        wire(contrl),
        format!(
            "UNH+ACK1+CONTRL:D:3:UN:2.0b'{UCI}+4'UCM+2+UTILMD:D:11A:UN:S2.1+4+29+UNT+2'UNT+4+ACK1'"
        )
    );
}

#[test]
fn echoed_values_are_released_and_unt_counts_segments() {
    // separators in the partner's own values cannot add segments.
    let address = InterchangeAddress::new(
        Charset::UnoC,
        SyntaxVersion::V3,
        Party::new("O'BRIEN"),
        Party::new("R+1"),
        "IC:9",
    )
    .expect("valid");
    let subject = ContrlSubject::new(address)
        .with_message(MessageIdentity::new("A'B", "ORDERS", "D", "96A", "UN").expect("valid"))
        .expect("ungrouped");
    let faults = [ContrlLocation::ucs(0, 2, SyntaxError::InvalidValue).expect("permitted level")];
    let text =
        wire(Contrl::from_locations(&subject, &faults, &ContrlOptions::default()).expect("ok"));
    assert!(text.contains("UCI+IC?:9+O?'BRIEN+R?+1+7'"), "{text}");
    assert!(text.contains("UCM+A?'B+ORDERS:D:96A:UN+4'"), "{text}");

    let segments: Vec<_> = from_bytes(text.as_bytes())
        .collect::<Result<_, _>>()
        .expect("reparses");
    assert_eq!(segments.len(), 5);
    assert_eq!(segments[4].tag, "UNT");
    assert_eq!(segments[4].component_str(0, 0), Some("5"));
}

#[test]
fn no_locations_is_the_acknowledgement() {
    let subject = ContrlSubject::new(address());
    let contrl = Contrl::from_locations(&subject, &[], &ContrlOptions::default()).expect("ok");
    assert_eq!(
        wire(contrl),
        format!("UNH+ACK1+CONTRL:D:3:UN'{UCI}+7'UNT+3+ACK1'")
    );
}

#[test]
fn a_grouped_subject_reports_through_ucf() {
    let group = GroupIdentity::new(
        "G1",
        Party::new("APP-S").with_qualifier("14"),
        Party::new("APP-R"),
    )
    .expect("valid group");
    let subject = ContrlSubject::new(address())
        .with_group(group, [utilmd("1"), utilmd("2")])
        .expect("grouped");
    let faults = [ContrlLocation::ucs(1, 2, SyntaxError::InvalidValue).expect("permitted level")];
    let contrl = Contrl::from_locations(&subject, &faults, &ContrlOptions::default()).expect("ok");
    assert_eq!(
        wire(contrl),
        format!(
            "UNH+ACK1+CONTRL:D:3:UN'{UCI}+7'UCF+G1+APP-S:14+APP-R+7'\
             UCM+2+UTILMD:D:11A:UN:S2.1+4'UCS+2+12'UNT+6+ACK1'"
        )
    );
}

// ── receipt from the address ─────────────────────────────────────────────

#[test]
fn a_receipt_needs_only_the_header() {
    let raw = format!("{UNB}{GOOD_1}UNZ+1+IC9'");
    let header = InterchangeHeader::read(raw.as_bytes()).expect("UNB");
    assert_eq!(header.address(), address());
    assert_eq!(
        wire(Contrl::receipt(&header.address())),
        format!("UNH+ACK1+CONTRL:D:3:UN'{UCI}+8'UNT+3+ACK1'")
    );
}

// ── wrong input fails at construction ───────────────────────────────────

#[test]
fn locations_refuse_what_breaks_their_invariants() {
    let error = invalid_input(ContrlLocation::ucd(0, 2, 1, SyntaxError::UnknownSender));
    assert!(error.to_string().contains("ISO 9735-10"), "{error}");
    invalid_input(ContrlLocation::ucs(0, 0, SyntaxError::InvalidValue));
    invalid_input(ContrlLocation::ucd(0, 2, 0, SyntaxError::InvalidValue));
    invalid_input(ContrlLocation::uci(SyntaxError::TooManyGroupRepetitions));
    invalid_input(
        ContrlLocation::ucs(0, 2, SyntaxError::InvalidValue).and_then(|l| l.with_component(1)),
    );
    invalid_input(
        ContrlLocation::uci(SyntaxError::InvalidValue).and_then(|l| l.with_service_segment("UNH")),
    );
    invalid_input(
        ContrlLocation::ucm(0, SyntaxError::InvalidValue)
            .and_then(|l| l.with_service_segment("BGM")),
    );
    invalid_input(
        ContrlLocation::ucm(0, SyntaxError::InvalidValue).and_then(|l| l.with_element(2)),
    );
    invalid_input(
        ContrlLocation::ucs(0, 2, SyntaxError::InvalidValue)
            .and_then(|l| l.with_service_segment("UNH")),
    );
    // The refinements that fit are accepted.
    ContrlLocation::ucd(0, 2, 3, SyntaxError::InvalidValue)
        .and_then(|l| l.with_component(2))
        .expect("component of a UCD element");
    ContrlLocation::uci(SyntaxError::InvalidValue)
        .and_then(|l| l.with_service_segment("UNB"))
        .and_then(|l| l.with_element(3))
        .and_then(|l| l.with_component(1))
        .expect("S011 of UNB");
}

#[test]
fn values_are_checked_against_their_representation() {
    let long_ref = invalid_input(InterchangeAddress::new(
        Charset::UnoC,
        SyntaxVersion::V3,
        Party::new("S"),
        Party::new("R"),
        "123456789012345",
    ));
    assert!(matches!(
        long_ref,
        EdifactError::InvalidContrlInput {
            data_element: "0020",
            ..
        }
    ));
    invalid_input(InterchangeAddress::new(
        Charset::UnoC,
        SyntaxVersion::V3,
        Party::new("S").with_qualifier("12345"),
        Party::new("R"),
        "IC9",
    ));
    invalid_input(MessageIdentity::new("1", "", "D", "96A", "UN"));
    invalid_input(MessageIdentity::new("1", "ORDERS", "D", "96AB", "UN"));
    invalid_input(
        MessageIdentity::new("1", "ORDERS", "D", "96A", "UN")
            .and_then(|m| m.with_association_code("")),
    );
    invalid_input(GroupIdentity::new("", Party::new("S"), Party::new("R")));
}

#[test]
fn the_error_text_stays_one_line() {
    let error = invalid_input(InterchangeAddress::new(
        Charset::UnoC,
        SyntaxVersion::V3,
        Party::new("S"),
        Party::new("R"),
        "IC\n\u{202e}FAKE LOG LINE",
    ));
    let text = error.to_string();
    assert!(!text.contains('\n') && !text.contains('\u{202e}'), "{text}");
}

#[test]
fn from_locations_refuses_a_message_the_subject_does_not_list() {
    let subject = ContrlSubject::new(address())
        .with_message(utilmd("1"))
        .and_then(|s| s.with_message(utilmd("2")))
        .expect("ungrouped");
    let beyond = ContrlLocation::ucs(3, 2, SyntaxError::InvalidValue).expect("permitted level");
    invalid_input(Contrl::from_locations(
        &subject,
        &[beyond],
        &ContrlOptions::default(),
    ));
    let group = ContrlLocation::ucf(0, SyntaxError::InvalidValue).expect("permitted level");
    invalid_input(Contrl::from_locations(
        &subject,
        &[group],
        &ContrlOptions::default(),
    ));
}

#[test]
fn a_subject_is_grouped_or_ungrouped_never_both() {
    let group = || GroupIdentity::new("G1", Party::new("S"), Party::new("R")).expect("valid");
    invalid_input(
        ContrlSubject::new(address())
            .with_message(utilmd("1"))
            .and_then(|s| s.with_group(group(), [utilmd("2")])),
    );
    invalid_input(
        ContrlSubject::new(address())
            .with_group(group(), [utilmd("1")])
            .and_then(|s| s.with_message(utilmd("2"))),
    );
}

// ── linear assembly ──────────────────────────────────────────────────

#[test]
fn assembly_is_linear_in_messages_and_locations() {
    fn build(n: usize) -> std::time::Duration {
        let mut subject = ContrlSubject::new(address());
        for i in 0..n {
            subject = subject
                .with_message(utilmd(&i.to_string()))
                .expect("ungrouped");
        }
        let faults: Vec<_> = (0..n)
            .map(|m| ContrlLocation::ucs(m, 2, SyntaxError::InvalidValue).expect("permitted level"))
            .collect();
        let start = std::time::Instant::now();
        let contrl =
            Contrl::from_locations(&subject, &faults, &ContrlOptions::default()).expect("builds");
        assert_eq!(contrl.segments().len(), 2 * n + 3);
        start.elapsed()
    }
    // The same number of messages in 32 small replies and in one large one, so
    // a busy machine slows both alike. Linear: about 1; quadratic: about 32.
    let small: std::time::Duration = (0..32).map(|_| build(2_000)).sum();
    let large = build(64_000);
    assert!(
        large < small * 8,
        "64k took {large:?}, 32 x 2k took {small:?}: not linear"
    );
}

// ── stored, then rendered after a restart ─────────────────────

// ── syntax 3 codes, dependency notes, the reply's own reference ────────

fn bdew_report(fault: ContrlLocation) -> String {
    let subject = ContrlSubject::new(address())
        .with_message(utilmd("2"))
        .expect("ungrouped");
    wire(Contrl::from_locations(&subject, &[fault], &bdew()).expect("only 4s"))
}

#[test]
fn decimal_and_dependency_codes_render_on_the_data_element() {
    for (error, code) in [
        (SyntaxError::InvalidDecimalNotation, "19"),
        (SyntaxError::MissingDigitBeforeDecimalMark, "38"),
        (SyntaxError::DependencyConditionViolated, "48"),
    ] {
        let fault = ContrlLocation::ucd(0, 2, 1, error).expect("UCD code");
        assert!(
            bdew_report(fault).contains(&format!("'UCS+2'UCD+{code}+1'")),
            "{code}"
        );
    }
}

#[test]
fn decimal_codes_belong_to_a_data_element_only() {
    for error in [
        SyntaxError::InvalidDecimalNotation,
        SyntaxError::MissingDigitBeforeDecimalMark,
    ] {
        invalid_input(ContrlLocation::ucs(0, 2, error));
        invalid_input(ContrlLocation::ucm(0, error));
        invalid_input(ContrlLocation::ucf(0, error));
        invalid_input(ContrlLocation::uci(error));
    }
    let segment = ContrlLocation::ucs(0, 2, SyntaxError::DependencyConditionViolated)
        .expect("dependency note between data elements");
    assert!(bdew_report(segment).contains("'UCS+2+48'"));
    ContrlLocation::ucm(0, SyntaxError::DependencyConditionViolated)
        .expect("dependency note between segments");
    invalid_input(ContrlLocation::uci(
        SyntaxError::DependencyConditionViolated,
    ));
    invalid_input(ContrlLocation::ucf(
        0,
        SyntaxError::DependencyConditionViolated,
    ));
}

#[test]
fn the_reply_reference_is_an_14() {
    let ack = || Contrl::receipt(&address());
    for bad in ["", "ABCDEFGHIJKLMNO"] {
        let error = invalid_input(ack().with_message_reference(bad));
        assert!(error.to_string().contains("0062"), "{error}");
    }
    let wire = ack()
        .with_message_reference("ABCDEFGHIJKLMN")
        .expect("14 characters")
        .to_edifact_string()
        .expect("renders");
    assert!(wire.starts_with("UNH+ABCDEFGHIJKLMN+"), "{wire}");
    assert!(wire.ends_with("UNT+3+ABCDEFGHIJKLMN'"), "{wire}");
}

#[test]
fn an_overlong_control_reference_is_echoed_but_not_reused() {
    use edifact::{RecoveredInterchange, RecoveryConfig};
    let long = "ABCDEFGHIJKLMNOPQRST";
    let raw = format!(
        "UNB+UNOC:3+4012345000023:500+9900357000004:500+261001:0700+{long}'{GOOD_1}UNZ+1+{long}'"
    );
    let recovered = RecoveredInterchange::scan(raw.as_bytes(), &RecoveryConfig::default());
    let subject = ContrlSubject::recovered(&recovered).expect("addressed");
    let contrl = Contrl::from_locations(
        &subject,
        &recovered.fault_locations(),
        &ContrlOptions::default(),
    )
    .expect("builds");
    assert_eq!(contrl.message_reference(), "1");
    let wire = contrl.to_edifact_string().expect("renders");
    assert!(wire.starts_with("UNH+1+CONTRL:"), "{wire}");
    assert!(wire.contains(&format!("UCI+{long}+")), "{wire}");
    assert!(wire.ends_with("+1'"), "{wire}");
}

#[cfg(feature = "serde")]
mod stored {
    use super::*;
    use edifact::{RecoveredInterchange, RecoveryConfig};

    const BROKEN_2: &str = "UNH+2+UTILMD:D:11A:UN:S2.1'BGME03+X'UNT+3+2'";

    /// Live CONTRL bytes and the bytes after a JSON round-trip of subject and
    /// locations.
    fn live_and_deferred(raw: &str, options: &ContrlOptions) -> (String, String) {
        let recovered = RecoveredInterchange::scan(raw.as_bytes(), &RecoveryConfig::default());
        let subject = ContrlSubject::recovered(&recovered).expect("addressed");
        let locations = recovered.fault_locations();
        let live = wire(Contrl::from_locations(&subject, &locations, options).expect("live"));

        let stored = serde_json::to_string(&(&subject, &locations)).expect("serialises");
        let (subject, locations): (ContrlSubject, Vec<ContrlLocation>) =
            serde_json::from_str(&stored).expect("decodes");
        let deferred =
            wire(Contrl::from_locations(&subject, &locations, options).expect("deferred"));
        (live, deferred)
    }

    #[test]
    fn deferred_bytes_equal_live_bytes() {
        let fixtures = [
            format!("{UNB}{GOOD_1}{BROKEN_2}UNZ+2+IC9'"),
            format!("{UNB}{GOOD_1}UNZ+1+IC9'"),
            // Unreadable UNH identity: the fault rejects the UCI.
            format!("{UNB}UNH'BGM+E03'UNT+3+1'UNZ+1+IC9'"),
            // Truncated: the scan is incomplete, the UCI carries 4.
            format!("{UNB}{GOOD_1}UNH+2+UTILMD:D:11A:UN:S2.1'BGM+E03"),
            // Grouped.
            format!(
                "{UNB}UNG+UTILMD+APP-S:14+APP-R+261001:0700+G1+UN+D:11A'{BROKEN_2}UNE+1+G1'UNZ+1+IC9'"
            ),
        ];
        for raw in &fixtures {
            for options in [
                ContrlOptions::default(),
                ContrlOptions::new().rejection(RejectionScope::Interchange),
            ] {
                let (live, deferred) = live_and_deferred(raw, &options);
                assert_eq!(live, deferred, "{raw}");
            }
        }
        let (live, _) = live_and_deferred(&fixtures[3], &ContrlOptions::default());
        assert!(
            live.contains(&format!("{UCI}+4")),
            "incomplete subject: {live}"
        );
        let (live, deferred) = live_and_deferred(&fixtures[0], &bdew());
        assert_eq!(live, deferred);
        assert_eq!(
            deferred,
            format!(
                "UNH+ACK1+CONTRL:D:3:UN:2.0b'{UCI}+4'UCM+2+UTILMD:D:11A:UN:S2.1+4'UCS+2'UCD+12+1'UNT+6+ACK1'"
            )
        );
    }

    #[test]
    fn decimal_and_dependency_codes_survive_storage() {
        for error in [
            SyntaxError::InvalidDecimalNotation,
            SyntaxError::MissingDigitBeforeDecimalMark,
            SyntaxError::DependencyConditionViolated,
        ] {
            let fault = ContrlLocation::ucd(0, 2, 1, error).expect("UCD code");
            let json = serde_json::to_string(&fault).expect("serialises");
            let back: ContrlLocation = serde_json::from_str(&json).expect("decodes");
            assert_eq!(back, fault);
            assert_eq!(bdew_report(back), bdew_report(fault));
        }
        // A tampered level: 38 on a segment.
        let json = r#"{"level":"Segment","group":null,"message":0,"segment_position":2,
            "service_segment":null,"element_position":null,"component_position":null,
            "error":"MissingDigitBeforeDecimalMark","exact":true}"#;
        let error = serde_json::from_str::<ContrlLocation>(json).expect_err("refused");
        assert!(error.to_string().contains("ISO 9735-10"), "{error}");
    }

    #[test]
    fn a_forged_location_is_refused_not_rendered() {
        // a UCD without its element used to reach the renderer and panic.
        let json = r#"{"level":"DataElement","group":null,"message":0,"segment_position":2,
            "service_segment":null,"element_position":null,"component_position":null,
            "error":"InvalidValue","exact":true}"#;
        let error = serde_json::from_str::<ContrlLocation>(json).expect_err("refused");
        assert!(error.to_string().contains("CONTRL input"), "{error}");

        let forbidden = r#"{"level":"DataElement","group":null,"message":0,"segment_position":2,
            "service_segment":null,"element_position":1,"component_position":null,
            "error":"UnknownSender","exact":true}"#;
        let decoded = serde_json::from_str::<ContrlLocation>(forbidden).expect_err("refused");
        let built = ContrlLocation::ucd(0, 2, 1, SyntaxError::UnknownSender).expect_err("refused");
        assert!(
            decoded.to_string().contains(&built.to_string()),
            "{decoded} vs {built}"
        );
    }

    #[test]
    fn a_stored_location_naming_another_group_is_refused() {
        let group =
            |r: &str| GroupIdentity::new(r, Party::new("S"), Party::new("R")).expect("valid");
        let subject = ContrlSubject::new(address())
            .with_group(group("G1"), [utilmd("1")])
            .and_then(|s| s.with_group(group("G2"), [utilmd("2")]))
            .expect("grouped");
        let json = r#"{"level":"Segment","group":1,"message":0,"segment_position":2,
            "service_segment":null,"element_position":null,"component_position":null,
            "error":"InvalidValue","exact":true}"#;
        let location: ContrlLocation = serde_json::from_str(json).expect("valid on its own");
        invalid_input(Contrl::from_locations(
            &subject,
            &[location],
            &ContrlOptions::default(),
        ));
    }

    #[test]
    fn stored_values_are_checked_again() {
        let stored = r#"{"syntax_identifier":"UNOC","syntax_version":"3","sender_id":"",
            "sender_qualifier":"","recipient_id":"R","recipient_qualifier":"","control_ref":"IC9"}"#;
        assert!(serde_json::from_str::<InterchangeAddress>(stored).is_err());
        let identity = r#"{"message_ref":"1","message_type":"","version":"","release":"",
            "controlling_agency":"","association_code":""}"#;
        assert!(serde_json::from_str::<MessageIdentity>(identity).is_err());

        let subject = ContrlSubject::new(address())
            .with_message(utilmd("1"))
            .expect("ungrouped");
        let mut json: serde_json::Value = serde_json::to_value(&subject).expect("serialises");
        json["messages"][0]["group"] = 4.into();
        assert!(serde_json::from_value::<ContrlSubject>(json).is_err());
    }

    #[test]
    fn a_subject_stores_only_what_a_contrl_names() {
        // no S005 password, no application reference.
        let raw = "UNB+UNOC:3+S+R+261001:0700+IC9+SECRET:PW+APPREF'\
                   UNH+1+ORDERS:D:96A:UN'BGM+220'UNT+3+1'UNZ+1+IC9'";
        let recovered = RecoveredInterchange::scan(raw.as_bytes(), &RecoveryConfig::default());
        let subject = ContrlSubject::recovered(&recovered).expect("addressed");
        let json = serde_json::to_string(&subject).expect("serialises");
        assert!(
            !json.contains("SECRET") && !json.contains("PW") && !json.contains("APPREF"),
            "{json}"
        );

        let header = InterchangeHeader::read(raw.as_bytes()).expect("UNB");
        let json =
            serde_json::to_string(&ContrlSubject::new(header.address())).expect("serialises");
        assert!(
            !json.contains("SECRET") && !json.contains("APPREF"),
            "{json}"
        );
    }
}
