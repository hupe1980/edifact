+++
title = "EDIFACT parser, validator and writer for Rust and Python"
description = "Parse, validate, write and acknowledge EDIFACT (ISO 9735) in Rust and Python. Zero-copy, strict, and bounded by default against hostile input."
template = "index.html"

# One list feeds the visible FAQ and its FAQPage structured data. `answer` is
# HTML; `link` is a content path.
[[extra.faq]]
question = "What is EDIFACT?"
answer = "EDIFACT (Electronic Data Interchange For Administration, Commerce and Transport) is the UN standard for structured business messages, defined in ISO 9735. An interchange is flat text: segments separated by a terminator, each carrying data elements, optionally split into components. It is used in supply chain, logistics, energy, healthcare and banking."
link = "docs/core-concepts.md"
link_text = "Core Concepts"

[[extra.faq]]
question = "How is this different from a split-on-delimiters parser?"
answer = "The <code>UNA</code> can redefine every delimiter, any delimiter can appear in a value when release-escaped, and syntax version 4 adds a repetition separator. A naive split merges or truncates values in all three cases. <code>edifact</code> handles all three and agrees with a reference decoder written separately from ISO 9735-1."
link = "docs/parsing.md"
link_text = "Parsing"

[[extra.faq]]
question = "How do I parse EDIFACT in Rust?"
answer = "<code>cargo add edifact</code>, then iterate <code>edifact::from_bytes(input)</code>: each item is a segment with its tag, elements and components, release characters resolved. <code>from_reader</code> does the same for files and sockets."
link = "docs/getting-started.md"
link_text = "Getting Started"

[[extra.faq]]
question = "How do I parse EDIFACT in Python?"
answer = "<code>pip install edifact</code>, then <code>edifact.parse(data)</code> (Python 3.11+, wheels for Linux, macOS and Windows). The package runs the same Rust engine with the same limits and error codes, and releases the GIL on large work."
link = "docs/python.md"
link_text = "Python"

[[extra.faq]]
question = "Which syntax versions and character sets are supported?"
answer = "Syntax versions 1 to 4 and <code>X</code> (ISO 9735-11). Repertoires <code>UNOA</code> to <code>UNOL</code>, <code>UNOW</code> and <code>UNOY</code>, decoded and encoded as <code>UNB</code> S001 declares, the DE 0133 encoding included. <code>UNOX</code>, <code>KECA</code> and UCS-2 are refused, never guessed."
link = "docs/character-sets.md"
link_text = "Character Sets"

[[extra.faq]]
question = "How do I convert a UNOC (Latin-1) interchange to UTF-8 and back?"
answer = "<code>decode_interchange</code> reads the repertoire and DE 0133 encoding from the interchange's own <code>UNB</code> and returns UTF-8; <code>encode_interchange</code> turns the text back into the bytes the header declares (ISO 8859-1 for <code>UNOC:3</code>, UTF-8 for <code>UNOC:4::7</code>). Both copy nothing when nothing changes. Python has the same two functions."
link = "docs/character-sets.md"
link_text = "Character Sets"

[[extra.faq]]
question = "Can it stream files larger than memory?"
answer = "Yes. A reader iterator holds one segment (at most 64 KiB) and a read buffer; the sans-I/O <code>FeedParser</code> holds one incomplete segment besides the chunk just fed. A message window holds one <code>UNH</code>…<code>UNT</code> message of at most 16 MiB by default."
link = "docs/streaming.md"
link_text = "Streaming"

[[extra.faq]]
question = "Does it work with async code?"
answer = "Yes, without a runtime dependency. <code>FeedParser</code> does no I/O: read with tokio, asyncio or trio, feed the bytes, and take the segments they complete. Its answer equals the one-shot parse for every split."
link = "docs/async-integration.md"
link_text = "Async Integration"

[[extra.faq]]
question = "Can it generate CONTRL acknowledgements?"
answer = "Yes. A <code>CONTRL</code> (ISO 9735-4) is built from the validation report, from the faults of a broken interchange, or from decisions stored for later, so it cannot disagree with what was found."
link = "docs/contrl.md"
link_text = "CONTRL"

[[extra.faq]]
question = "Can it check a message against an implementation guide (MIG)?"
answer = "Yes. A guide is data: load it as JSON or build it in Rust, and every message is checked for places, order, counts, statuses, representations and codes. The crate ships no guide content."
link = "docs/implementation-guides.md"
link_text = "Implementation Guides"

[[extra.faq]]
question = "Is it safe against hostile input?"
answer = "Every entry point is bounded by default: 64 KiB per segment, 16 MiB per message, 256 MiB per input. A limit is an error, never a quiet end of input. Error text escapes control and bidirectional characters. The crates forbid <code>unsafe</code> and are property- and fuzz-tested; the threat model names the test behind each claim."
link = "docs/performance.md"
link_text = "Performance and limits"

[[extra.faq]]
question = "Can the writer produce a broken interchange?"
answer = "It computes <code>UNT</code> and <code>UNZ</code> from what it wrote and validates the typed <code>UNB</code> header. A message dropped without <code>finish()</code> gets no <code>UNT</code>; after a failed write the writer is poisoned (<code>E072</code>)."
link = "docs/writing.md"
link_text = "Writing"

[[extra.faq]]
question = "Does it ship UN/EDIFACT directories?"
answer = "No. The UNTDID licence forbids distributing modified copies of the Directory without UNECE's permission. The crate ships the validation engine, the table types and the ISO 9735 service segments; supply your directory definitions at compile time or load them at startup."
link = "docs/validation.md"
link_text = "Validation"
+++
