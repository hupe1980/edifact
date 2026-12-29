"""Parse, validate, acknowledge and build UN/EDIFACT interchanges.

The engine is the Rust crate ``edifact``: every limit, check and position rule
is its own. Start with :func:`parse`, :class:`FeedParser` (bytes as they arrive),
:func:`acknowledge` or :class:`InterchangeBuilder`.
"""

from edifact._native import (
    ComponentDef,
    Directory,
    EdifactError,
    Element,
    ElementDef,
    EnvelopeError,
    FaultLocation,
    FeedParser,
    Guide,
    Header,
    Interchange,
    InterchangeBuilder,
    Issue,
    LimitError,
    Limits,
    Message,
    MessageBuilder,
    ParseError,
    Recovered,
    Report,
    Segment,
    UsageError,
    ValidationError,
    WriteError,
    __version__,
    acknowledge,
    decode_interchange,
    encode_interchange,
    iter_messages,
    iter_segments,
    parse,
    recover,
)

__all__ = [
    "ComponentDef",
    "Directory",
    "EdifactError",
    "Element",
    "ElementDef",
    "EnvelopeError",
    "FaultLocation",
    "FeedParser",
    "Guide",
    "Header",
    "Interchange",
    "InterchangeBuilder",
    "Issue",
    "LimitError",
    "Limits",
    "Message",
    "MessageBuilder",
    "ParseError",
    "Recovered",
    "Report",
    "Segment",
    "UsageError",
    "ValidationError",
    "WriteError",
    "__version__",
    "acknowledge",
    "decode_interchange",
    "encode_interchange",
    "iter_messages",
    "iter_segments",
    "parse",
    "recover",
]

from collections.abc import Sequence as _Sequence

for _cls in (Interchange, Message, Report):
    _Sequence.register(_cls)
del _cls, _Sequence
