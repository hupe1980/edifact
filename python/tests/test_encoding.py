"""Wire encoding: text to the bytes its own UNB declares, and back."""

from __future__ import annotations

import pytest

import edifact

LATIN1 = "UNB+UNOC:3+S+R+260101:0900+1'FTX+AAA+++Prüfung'UNZ+0+1'"
UTF8 = "UNB+UNOC:4::7+S+R+20260101:0900+1'FTX+AAA+++Prüfung'UNZ+0+1'"


def test_unoc_3_is_latin1_and_decodes_back() -> None:
    data = edifact.encode_interchange(LATIN1)
    assert b"Pr\xfcfung" in data
    assert edifact.decode_interchange(data) == LATIN1


def test_de_0133_7_is_utf8() -> None:
    data = edifact.encode_interchange(UTF8)
    assert data == UTF8.encode()
    assert edifact.decode_interchange(data) == UTF8


def test_text_without_unb_is_unchanged() -> None:
    assert edifact.encode_interchange("NAD+BY+Müller'") == "NAD+BY+Müller'".encode()


def test_a_character_the_bytes_cannot_carry_is_a_write_error() -> None:
    text = LATIN1.replace("Prüfung", "5 €")
    with pytest.raises(edifact.WriteError) as caught:
        edifact.encode_interchange(text)
    assert caught.value.code == "E038"
    assert caught.value.offset == text.index("€")


def test_an_encoding_the_crate_does_not_decode_is_a_parse_error() -> None:
    text = UTF8.replace("::7", "::5")
    with pytest.raises(edifact.ParseError) as caught:
        edifact.encode_interchange(text)
    assert caught.value.code == "E062"
    with pytest.raises(edifact.ParseError):
        edifact.decode_interchange(text.encode())


def test_encoded_bytes_parse_like_the_text() -> None:
    data = edifact.encode_interchange(LATIN1)
    for interchange in (edifact.parse(data, decode=True), edifact.parse(LATIN1)):
        element = interchange[1].element(3)
        assert element is not None
        assert element.components[0] == "Prüfung"
