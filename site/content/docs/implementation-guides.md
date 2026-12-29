+++
title = "Implementation Guides"
description = "Load an EDIFACT implementation guide (MIG) as JSON and check structure, cardinality, representations and codes against it."
weight = 78

[extra]
seo_title = "Check EDIFACT against an implementation guide (MIG)"
+++

A message implementation guide (MIG) narrows a UN/EDIFACT message: it splits a
directory group into places told apart by codes (`SG2` buyer, `SG2` supplier),
gives each place a status and a maximum, and restricts every data element.
`edifact::guide` takes that as data and checks messages against it. The crate
ships no guide content.

## A guide as JSON

With the `serde` feature a `Guide` loads from JSON. A file that loads is a
guide that compiled: a repeated place id, a wrong tag or an unknown field is
refused with its place.

```rust
use edifact::guide::Guide;

let guide: Guide = serde_json::from_str(r#"{
  "format": "edifact-guide",
  "format_version": 1,
  "title": "Example ORDERS guide",
  "message": { "type": "ORDERS", "version": "D", "release": "96A" },
  "structure": [
    { "place": "0010", "segment": "BGM", "status": "M", "max": 1 },
    { "group": "SG2", "status": "R", "max": 1, "name": "Buyer", "children": [
      { "place": "0020", "segment": "NAD", "status": "M", "max": 1, "elements": [
        { "id": "3035", "status": "M", "codes": ["BY"] },
        { "id": "C082", "status": "R", "components": [
          { "id": "3039", "status": "M", "repr": "n13" }
        ] }
      ] }
    ] },
    { "group": "SG2", "status": "R", "max": 1, "name": "Supplier", "children": [
      { "place": "0030", "segment": "NAD", "status": "M", "max": 1, "elements": [
        { "id": "3035", "status": "M", "codes": ["SU"] }
      ] }
    ] }
  ]
}"#)?;

let message: Vec<_> = edifact::from_bytes(
    b"UNH+1+ORDERS:D:96A:UN'BGM+220'NAD+BY+4012'UNT+4+1'",
)
.collect::<Result<_, _>>()?;

let rules: Vec<_> = guide
    .check(&message)
    .iter()
    .map(|issue| issue.rule_id().unwrap_or_default().to_owned())
    .collect();
assert_eq!(
    rules,
    ["GUIDE-0020-NAD-3039-FORMAT", "GUIDE-SG2-0030-REQUIRED"]
);
# Ok::<(), Box<dyn std::error::Error>>(())
```

| Field | On | Meaning |
|---|---|---|
| `place` | segment | Its id, unique in the guide; a group is identified by its trigger's |
| `status` | all | `M` `R` must be present; `N` must be absent; `C` `A` `D` `O` are optional |
| `max` | all | Maximum occurrences in one instance of the parent; 1 for an element without it |
| `name` | all | Free text, repeated in a finding's context |
| `repr` | element | Representation such as `an..35` |
| `codes` | element | The only values admitted; with `"open": true`, examples |
| `components` | element | The components of a composite, in wire order |
| `children` | group | The trigger segment first, then the rest in message order |

`UNH` and `UNT` may be left out. The same model is built in Rust with
`GuideDef`, `GuideSegment`, `GuideGroup` and `GuideElement`.

## In a validation context

`with_guide` adds the guide to a `ValidationContext`. It checks every message
whose `UNH` matches the guide's `message` and leaves the others alone:

```rust
use edifact::guide::{Guide, GuideDef, GuideSegment};
use edifact::{Status, ValidationContext};

let guide = Guide::new(
    GuideDef::new("ORDERS")
        .segment(GuideSegment::new("0010", "BGM", Status::Mandatory, 1)),
)?;
let context = ValidationContext::builder().with_guide(guide).build();

let segments: Vec<_> = edifact::from_bytes(b"UNH+1+ORDERS:D:96A:UN'DTM+137'UNT+3+1'")
    .collect::<Result<_, _>>()?;
let report = context.validate(&segments);
assert_eq!(report.errors().len(), 2);
# Ok::<(), Box<dyn std::error::Error>>(())
```

Every finding carries the layer `profile`, a [stable code](@/docs/error-reference.md),
the segment position, the group path, and the place id in its context.

## Conditions

A guide states many conditions in prose ("required when the order is a
change"). `check_with` asks a closure for the requirement of every place, group
and data element; `Requirement::AsGuide` keeps the guide's own status:

```rust
use edifact::Status;
use edifact::guide::{Guide, GuideDef, GuideSegment, Requirement};

let guide = Guide::new(
    GuideDef::new("ORDERS")
        .segment(GuideSegment::new("0010", "BGM", Status::Mandatory, 1))
        .segment(GuideSegment::new("0020", "RFF", Status::Dependent, 1)),
)?;
let segments: Vec<_> = edifact::from_bytes(b"UNH+1+ORDERS:D:96A:UN'BGM+230'UNT+3+1'")
    .collect::<Result<_, _>>()?;

let is_change = segments[1].element_str(0) == Some("230");
let issues = guide.check_with(&segments, |slot| match slot.place {
    "0020" if is_change => Requirement::Required,
    _ => Requirement::AsGuide,
});
assert_eq!(issues[0].rule_id(), Some("GUIDE-0020-RFF-REQUIRED"));
# Ok::<(), Box<dyn std::error::Error>>(())
```

`Slot::instance` is the range of segments of the group instance a slot belongs
to, for conditions that look at neighbouring segments.

## Telling places apart

Places with the same tag are told apart by their layouts: the first wire
position where two places' code lists have nothing in common decides. In the
example above, `NAD+SU` can only be the supplier. A code neither place lists is
a code finding at the place the segment reaches, not a structure error.

The rule ids and the full placement rule are in the
[`guide` module](https://docs.rs/edifact/latest/edifact/guide/).

## Next steps

- [Segment Groups](@/docs/segment-groups.md) — the group tree and `GroupSchema`
- [Profile Packs](@/docs/profile-packs.md) — rules in code
- [Validation](@/docs/validation.md) — layers and reports
