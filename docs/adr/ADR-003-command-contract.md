# ADR-003 — Built-in commands and observable outcomes

**Status** — Accepted for M0-07. M1 and M2 implementation results belong in the corresponding test and desktop acceptance records.

**Date** — 2026-11-26

## Entry points and inputs

The desktop, integration tests and a future batch runner call the same typed operations. Built-in Rust functions suffice for M1 and M2. A future CLI can translate a versioned request into these inputs. A plugin ABI, scripting language, serialized command file and persistent execution log belong to later decisions.

| Operation | Input and constraints | Successful result | Acceptance stage |
|---|---|---|---|
| Open | Local path to a file in the selected single-plane, grayscale, unsigned 16-bit TIFF profile. Enforce the reader's documented limits. | A complete plane with width, height and source samples. The caller can then replace its document. | M1 |
| Probe | Loaded plane and integer source indices `(x, y)` with origin at the top left. X runs right, Y down. | Exact `u16` sample at that point. An out-of-plane probe yields no sample. | M1 |
| Measure rectangular ROI | Loaded plane and four integer indices defining `[x0,x1) × [y0,y1)`. Both extents must be positive and wholly within the plane. | Pixel count and source-intensity mean, with ROI and plane context. Use a checked integer sum and return the fractional mean as `f64`. | M2 |

The viewer converts pointer coordinates into source indices. Zoom, pan and contrast affect display state only. Probe and measurement take their input directly from the same source plane. Missing physical spacing leaves coordinates in pixels. For reproducing a measurement, record the fixture digest or equivalent input identity, build version, plane selection, ROI bounds and operation parameters.

## Completion, progress and cancellation

Opening runs off the UI thread. Keep the previous document usable while an open request is pending. Publish the complete result only while that request is current. A failed open presents an error and preserves the previous document. A later successful open can replace it normally.

M1 can report indeterminate progress while a reader has no reliable completed-unit count. When multiple opens are allowed in flight, associate the completion with its request and discard superseded completions. A viewer that serializes requests can instead disable additional opens until the active request finishes. In either case the window continues processing interactions.

For future cancellable work, check cancellation at bounded units where the algorithm supports it. If the underlying read cannot be interrupted, the caller can discard the late result. After a terminal cancellation, discard every partial or late result from that invocation. If success was already published, cancellation has no retroactive effect. Explicit Cancel controls and determinate progress are deferred until a command needs them.

## Error reporting and logs

| Outcome category | Example and handling |
|---|---|
| IO | Missing file or access denied. Include the failed operation and OS reason. |
| Unrecognized format | Unknown file signature. Tell the user the reader could not identify the input. |
| Corrupt data | Recognizable file with a truncated directory or strip. Identify the failing structure where known. |
| Unsupported feature | Well-formed encoding, sample type, page count or meaningful metadata outside the supported profile. Name the unsupported feature where available. |
| Resource limit | Declared dimensions or decoded bytes exceed the reader budget. Include the quantity and applicable limit when known. |
| Cancelled | Caller cancelled before publication. Return one terminal outcome and retain the previous document. |
| Invalid parameter or numeric failure | M2 example: empty or out-of-bounds ROI, or checked accumulator overflow. Identify the parameter or failing calculation. |

A short user-facing message identifies the operation, input or document, and reason. A diagnostic event for an invocation should carry its operation, input label and terminal outcome; add timing or request identity when collecting performance or concurrency evidence. Avoid dumping source pixels or file contents into routine diagnostics. Automated tests compare structured outcomes or typed values. Exact localized wording and log storage format may evolve.

## Gate examples

- **M1** — Open the 5 × 4 reference TIFF via the normal reader and compare all 20 samples to the fixture table. In the viewer probe `(3,2)`: expect `32773` before and after changing contrast. Recover the same point after zoom/pan. Open a corrupt file, observe the error, then successfully reopen the valid file. Exercise the resource limit with the reader. [Fixture and coordinates](../../testdata/README.md)
- **M2** — Select `[1,4) × [1,3)` on that plane. The six source samples sum to `59577`, giving an exactly representable mean of `9929.5`. Compare the UI and direct operation on the same plane and bounds, including after a contrast change. A one-pixel ROI has that pixel's value as its mean. Empty and out-of-bounds rectangles return an invalid-parameter outcome. M2 admission requires a viable M1 source plane and coordinate contract; this measurement itself is delivered during M2. [Data model and numeric semantics](ADR-002-scientific-image-data-model.md)
