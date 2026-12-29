+++
title = "Character Sets"
description = "Decode and encode EDIFACT character sets UNOA to UNOL, UNOW and UNOY as UNB declares them, and check a payload against its repertoire."
weight = 25

[extra]
seo_title = "EDIFACT character sets: UNOA, UNOB, UNOC, UNOY"
+++

`UNB` S001 component 1, the **syntax identifier**, names the interchange's
repertoire. Service characters, tags and the identifier are ASCII in every
repertoire, so the header is readable before the encoding is known.

## Why decode

**UTF-8 is not a superset of `UNOC`.** In ISO 8859-1, `ü` is the single byte
`0xFC`, which is invalid UTF-8. A conformant `UNOC` interchange carrying
`Müller` fails the UTF-8 parser:

```rust
use edifact::from_bytes;

let mut raw = b"UNB+UNOC:3+S+R+260101:0900+IC1'NAD+BY+M".to_vec();
raw.push(0xFC);                              // `ü` in ISO 8859-1
raw.extend_from_slice(b"ller'UNZ+0+IC1'");

// Straight through the parser: E003, invalid text.
assert!(from_bytes(&raw).collect::<Result<Vec<_>, _>>().is_err());
```

The same holds for `UNOD`…`UNOL`. `edifact` is UTF-8 throughout: decode at
the boundary, and encode on the way out.

## Repertoire and encoding

`UNB` S001 says two things. DE 0001 names the **repertoire**, the characters
that may appear (`Charset`). DE 0133 names the **encoding**, how they become
bytes. `Encoding` holds both, and every byte operation goes through it:

| DE 0133 | `UNOA`–`UNOL` | `UNOW`, `UNOY` |
|---|---|---|
| absent | single-byte | UTF-8 |
| `1`, `2` | single-byte | refused |
| `7` | UTF-8 | UTF-8 |
| other (UCS-2, UTF-16, `ZZZ`, …) | refused | refused |

A refusal is [`E062`](@/docs/error-reference.md#e062-unsupportedcharacterencoding).
`UNOC:4::7` is the Latin-1 repertoire written as UTF-8:

```rust
use edifact::{Charset, Encoding, sniff_encoding};

let raw = "UNB+UNOC:4::7+S+R+20260101:0900+1'UNZ+0+1'";
let encoding = sniff_encoding(raw.as_bytes())?.expect("a UNB");
assert_eq!(encoding, Encoding::new(Charset::UnoC, Some("7"))?);
assert_eq!(encoding.charset(), Charset::UnoC);
assert!(encoding.is_utf8());

// The same text in the two forms.
assert_eq!(&*encoding.encode("Prüfung")?, "Prüfung".as_bytes());
assert_eq!(&*Encoding::from(Charset::UnoC).encode("Prüfung")?, b"Pr\xFCfung");
# Ok::<(), edifact::EdifactError>(())
```

`sniff_encoding` reads raw bytes; `InterchangeHeader::encoding` gives the same
value for a parsed or built header. A bare `Charset` converts to its encoding
with DE 0133 absent.

## Decoding a whole interchange

`decode_interchange` reads the repertoire from the interchange's own `UNB` and
converts the payload to UTF-8:

```rust
use edifact::{decode_interchange, from_bytes};

let mut raw = b"UNB+UNOC:3+S+R+260101:0900+IC1'NAD+BY+M".to_vec();
raw.push(0xFC);
raw.extend_from_slice(b"ller'UNZ+0+IC1'");

let utf8 = decode_interchange(&raw)?;
let segments: Vec<_> = from_bytes(&utf8).collect::<Result<Vec<_>, _>>()?;

assert_eq!(segments[1].element_str(1), Some("Müller"));
# Ok::<(), edifact::EdifactError>(())
```

Call it unconditionally: an ASCII payload, a `UNOY` payload and input without
`UNB` come back **borrowed**, nothing copied:

```rust
use edifact::decode_interchange;
use std::borrow::Cow;

let ascii = b"UNB+UNOC:3+S+R+260101:0900+IC1'BGM+220'UNZ+0+IC1'";
assert!(matches!(decode_interchange(ascii)?, Cow::Borrowed(_)));
# Ok::<(), edifact::EdifactError>(())
```

**Spans index the decoded buffer.** Transcoding turns `0xFC` into two bytes, so
every downstream `Span` points into the buffer `decode_interchange` returned.

## Encoding text for the wire

`encode_interchange` is the inverse: it reads the text's own `UNB` and returns
the bytes it declares. Use it for an editor buffer, a template or a fixture
that must be sent, stored or passed to a byte-level entry point:

```rust
use edifact::{decode_interchange, encode_interchange};

let text = "UNB+UNOC:3+S+R+260101:0900+1'FTX+AAA+++Prüfung'UNZ+0+1'";
let bytes = encode_interchange(text)?;
assert!(bytes.windows(3).any(|w| w == b"r\xFCf"));      // ISO 8859-1
assert_eq!(&*decode_interchange(&bytes)?, text.as_bytes());

let text = "UNB+UNOC:4::7+S+R+20260101:0900+1'FTX+AAA+++Prüfung'UNZ+0+1'";
assert_eq!(&*encode_interchange(text)?, text.as_bytes()); // UTF-8, borrowed
# Ok::<(), edifact::EdifactError>(())
```

ASCII text, the UTF-8 forms and text without `UNB` come back borrowed; the
prologue is kept. A character the bytes cannot carry is
[`E038`](@/docs/error-reference.md#e038-characternotinrepertoire) at its byte
offset in the text:

```rust
use edifact::{EdifactError, encode_interchange};

let text = "UNB+UNOC:3+S+R+260101:0900+1'FTX+AAA+++5 €'UNZ+0+1'";
let err = encode_interchange(text).unwrap_err();
assert!(matches!(
    err,
    EdifactError::CharacterNotInRepertoire { character: '€', offset: 41, .. }
));
```

Encoding checks bytes, not the repertoire: `UNOA` text with a lower-case
letter encodes, and charset validation reports the letter. The writer refuses
it.

## Byte order mark and leading whitespace

The repertoire is read after the prologue the parser skips — a UTF-8 byte order
mark and whitespace — which is kept verbatim:

```rust
use edifact::{Charset, from_bytes_decoded, sniff_encoding};

let mut raw = b"\xEF\xBB\xBF\r\nUNB+UNOC:3+S+R+260101:0900+IC1'NAD+BY+M".to_vec();
raw.push(0xFC);
raw.extend_from_slice(b"ller'UNZ+0+IC1'");

assert_eq!(sniff_encoding(&raw)?.map(|e| e.charset()), Some(Charset::UnoC));
assert_eq!(from_bytes_decoded(&raw)?[1].element_str(1), Some("Müller"));
# Ok::<(), edifact::EdifactError>(())
```

The **sniff window** is fixed: at most 4 KiB of prologue, then the `UNB` syntax
identifier within the next 4 KiB (a `UNA` and whitespace may precede it). A
header outside the window is
[`E036`](@/docs/error-reference.md#e036-limitexceeded) with
`limit: "sniff_window"` on every decoding entry point, never passed through
undecoded. Input that is only prologue passes through. When `max_input_bytes`
ends inside the prologue, the `*_decoded_with_config` functions report that
limit instead.

`Encoding::decode` and `Encoding::decoding_reader` decode every byte they are
given, a leading byte order mark included.

## Decoding a stream

`decode_reader` reads at most 8 KiB (the sniff window) to find the `UNB`, then
streams the rest through one 8 KiB buffer. It applies no limit of its own;
`from_reader_with_config` limits count decoded bytes:

```rust
use edifact::{decode_reader, from_reader};

let mut raw = b"UNB+UNOC:3+S+R+260101:0900+IC1'NAD+BY+M".to_vec();
raw.push(0xFC);
raw.extend_from_slice(b"ller'UNZ+0+IC1'");

let segments: Vec<_> = from_reader(decode_reader(std::io::Cursor::new(raw))?)
    .collect::<Result<_, _>>()?;

assert_eq!(segments[1].element_str(1), Some("Müller"));
# Ok::<(), edifact::EdifactError>(())
```

UTF-8 streams and streams without `UNB` pass through unchanged. When the
encoding is known in advance, `Encoding::decoding_reader` skips the sniff:

```rust
use edifact::{Charset, Encoding, from_reader};

# let mut raw = b"UNB+UNOC:3+S+R+260101:0900+IC1'NAD+BY+M".to_vec();
# raw.push(0xFC);
# raw.extend_from_slice(b"ller'UNZ+0+IC1'");
let reader = Encoding::from(Charset::UnoC).decoding_reader(std::io::Cursor::new(raw));
let segments: Vec<_> = from_reader(reader).collect::<Result<_, _>>()?;
# assert_eq!(segments[1].element_str(1), Some("Müller"));
# Ok::<(), edifact::EdifactError>(())
```

## Writing

A `UNOC` header over a UTF-8 body arrives as mojibake. Bind the writer to the
encoding (a `Charset` or an `Encoding`):

```rust
use edifact::{Charset, Writer};

let mut writer = Writer::new(Vec::new()).with_encoding(Charset::UnoC);
writer.write_composites("NAD", &[&["BY"], &["Müller"]])?;

// `ü` goes out as the single Latin-1 byte 0xFC.
assert_eq!(writer.finish()?, b"NAD+BY+M\xFCller'".to_vec());
# Ok::<(), edifact::EdifactError>(())
```

A character outside the repertoire is refused
([`E038`](@/docs/error-reference.md#e038-characternotinrepertoire)), by the
same rule in the single-byte form and in UTF-8:

```rust
use edifact::{Charset, EdifactError, Writer};

let mut writer = Writer::new(Vec::new()).with_encoding(Charset::UnoA);
// Level A is upper-case only.
let err = writer.write_composites("NAD", &[&["BY"], &["Acme"]]).unwrap_err();
assert!(matches!(
    err,
    EdifactError::CharacterNotInRepertoire { character: 'c', offset: 1, .. }
));
```

`begin_interchange` binds an unbound writer to its header's encoding; a
header declaring another one, `UNOC:4::7` for a writer bound to `UNOC`, is
[`E041`](@/docs/error-reference.md#e041-characterrepertoiremismatch).
`InterchangeBuilder` writes segments and message text by the same rule.

## Validating the payload against the header

Partners reject a `UNOA` interchange carrying a lower-case letter.
`CharsetValidator` finds it before you send:

```rust
use edifact::{ValidationContext, from_bytes};

// UNOA is upper-case only, but the party name is mixed case.
let segments: Vec<_> =
    from_bytes(b"UNB+UNOA:3+S+R+260101:0900+IC1'NAD+BY+Acme Ltd'UNZ+0+IC1'")
        .collect::<Result<_, _>>()?;

let report = ValidationContext::builder()
    .with_charset_validation()   // reads the repertoire from UNB S001
    .build()
    .validate(&segments);

let issue = report.errors().iter().find(|i| i.error_code() == Some("E038")).unwrap();
assert_eq!(issue.segment_tag.as_deref(), Some("NAD"));
# Ok::<(), edifact::EdifactError>(())
```

`with_charset_validation_for(Charset::UnoA)` pins a repertoire — for slices
without `UNB`, or a partner stricter than its header.

**Decoding is permissive; validation is strict.** `decode_interchange` treats
`UNOA` and `UNOB` as ASCII, so one stray character does not hide every other
finding behind a parse error. The repertoire check is a separate, suppressible
issue.

## The repertoires

| Identifier | Encoding | Notes |
|---|---|---|
| `UNOA` | ISO 9735 level A | `A`–`Z`, `0`–`9`, space, `.,-()/='+:?!"%&*;<>` |
| `UNOB` | ISO 9735 level B | Level A plus `a`–`z` |
| `UNOC` | ISO 8859-1 | Latin-1 |
| `UNOD` | ISO 8859-2 | Latin-2, Central European |
| `UNOE` | ISO 8859-5 | Latin/Cyrillic |
| `UNOF` | ISO 8859-7 | Latin/Greek |
| `UNOG` | ISO 8859-3 | Latin-3, South European |
| `UNOH` | ISO 8859-4 | Latin-4, North European |
| `UNOI` | ISO 8859-6 | Latin/Arabic |
| `UNOJ` | ISO 8859-8 | Latin/Hebrew |
| `UNOK` | ISO 8859-9 | Latin-5, Turkish |
| `UNOL` | ISO 8859-15 | Latin-9: Latin-1 with `€`, `Š`, `Ž`, `Œ`, `Ÿ` |
| `UNOW` | ISO/IEC 10646 | UTF-8, syntax 4 and `X` |
| `UNOY` | ISO/IEC 10646 | UTF-8 |

`UNOX` (ISO/IEC 2022) and `KECA` are **not** supported: their stateful or
multi-byte encodings break byte-level delimiter scanning. They report
[`E039`](@/docs/error-reference.md#e039-unsupportedcharset).

## Syntax versions

`UNB` S001 DE 0002 is `1`–`4` or `X`; any other value is
[`E059`](@/docs/error-reference.md#e059-unsupportedsyntaxversion). `X` is the
version 3 compatible profile of version 4 (ISO 9735-11): version 3 lengths for
DE 0008, 0014, 0051, 0074 and 0135, the 8-digit date, and no repetition
separator unless a `UNA` declares one. These follow the JWG1 code and data
element tables for syntax 3X; the ISO 9735-11 text itself is not public.

A repertoire the version does not define (`UNOY:3`, `UNOC:1`) is a
[`E063`](@/docs/error-reference.md#e063-repertoirenotinsyntaxversion) warning
from charset validation; the data still decodes.

A byte the repertoire leaves undefined (ISO 8859-6 has 45) is an error, never a
replacement character. Every decoding entry point
(`Encoding::decode`, `decoding_reader`, `decode_reader`, `from_bytes_decoded`,
`from_reader_decoded`) reports [`E003`](@/docs/error-reference.md#e003-invalidtext)
at the byte's offset in the raw input; the streaming paths yield the segments
before it first.

```rust
use edifact::{Charset, EdifactError, Encoding};
use std::io::Read;

// 0xA1 is undefined in ISO 8859-6.
let arabic = Encoding::from(Charset::UnoI);
let err = arabic.decode(b"AB\xA1CD").unwrap_err();
assert!(matches!(err, EdifactError::InvalidText { offset: 2 }));

let mut out = Vec::new();
let err = arabic
    .decoding_reader(&b"AB\xA1CD"[..])
    .read_to_end(&mut out)
    .unwrap_err();
assert!(matches!(EdifactError::from(err), EdifactError::InvalidText { offset: 2 }));
```

## Checking a value before you build a message

`Charset::permits` and `Charset::first_violation` check without writing — for
when the fix is to transliterate:

```rust
use edifact::Charset;

assert!(Charset::UnoA.permits('A'));
assert!(!Charset::UnoA.permits('a'));

// Byte offset of the first character that would be rejected.
assert_eq!(Charset::UnoA.first_violation("ORDER"), None);
assert_eq!(Charset::UnoA.first_violation("ORDer"), Some((3, 'e')));
```

## Further reading

- [Core Concepts](@/docs/core-concepts.md) — the wire format and the UNA service string
- [Writing](@/docs/writing.md) — the `Writer` and delimiter escaping
- [Validation](@/docs/validation.md) — the layered validation pipeline
- [Error Reference](@/docs/error-reference.md) — `E038`, `E039`, `E041`

