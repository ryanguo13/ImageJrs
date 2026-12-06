# ADR-002 — Scientific image data model

- **Status** Accepted for the M1 source-plane and M2 rectangular measurement contracts. Additional pixel types and storage backends remain future design options.
- **Date** 2026-11-26
- **Scope** M0-02 data contract for the approved workflow in [ADR-001](ADR-001-product-scope.md). The initial implementation uses an uncalibrated X/Y grayscale plane with explicit unsigned 16-bit samples.

## Document and dataset

`ImageDocument` groups the current image dataset, display settings, ROIs and annotations, and provenance. A dataset describes typed samples, ordered axes, physical calibration, and image metadata and exposes pixel access through its storage backend. UI view state holds pan, zoom, and screen coordinates. The core data and measurement contracts have no dependency on GUI types, format implementations, or process-global state. Readers populate a dataset and translate format metadata at the IO boundary. GUI and non-GUI callers can address the same dataset and apply the same measurement semantics.

## Axes and samples

- Each dataset has ordered, named axes with a role, length, and stable identifier. X and Y are required and unique. Z, C, and T are optional. Other axes retain their identifiers, lengths, and source names when available. Coordinates use zero-based integer indices within each axis.
- The first fixture has logical axes `[X, Y]` of lengths `[5, 4]`, with X increasing right and Y increasing down. Its contiguous plane is row-major, with X varying fastest. Logical axis order, memory strides, and file plane order are separate properties. A plane request specifies an index for every non-spatial axis present. The single-plane fixture has no Z, C, or T axes.
- C is a dataset axis for separately addressable scientific channels. RGB components are samples within a pixel. A dataset can describe both concepts independently. The pixel descriptor records the scalar type, color model, number and order of samples, and whether multi-sample storage is interleaved or planar. The fixture uses unsigned `u16`, one grayscale sample per pixel, and no C axis.
- The model has explicit scalar types such as `u8`, `i8`, `u16`, `i16`, `u32`, `i32`, `f32`, and `f64`. Support for individual types and encodings requires evidence from the applicable reader and operations. Decoding preserves source sample values and signedness. Quantization and intensity conversion are explicit operations.

## Calibration, metadata, and provenance

- Keep the index grid and physical calibration distinct. An axis can carry an optional finite origin, positive spacing, and a unit. For a linearly calibrated axis, sample index `i` maps to `origin + i × spacing` in that unit, with the origin at the center of sample zero. Missing values stay unknown. For the fixture, spatial positions use pixel coordinates and the mean uses source intensity units.
- Keep normalized axis and calibration fields available to core operations. Retain source metadata where the import policy permits, including format and tag names so a warning can identify a conflicting or malformed value. The IO adapter reports the reason when the selected profile cannot establish a valid interpretation.
- Provenance can identify the source input, imported image or series when available, and reader/software version. For a derived dataset or recorded measurement, capture the input identity, operation and parameters, ROI and plane selection where applicable, and relevant calibration. The persistence and export policy is a product decision.

## Display and rectangular ROI measurement

- Contrast limits and LUTs map source samples to display values. These settings leave the dataset untouched. Measuring or probing uses the source samples. The UI converts view coordinates to dataset coordinates before creating an ROI.
- A rectangular ROI on a selected plane uses integer pixel indices and half-open bounds `[x0, x1) × [y0, y1)`. With width `W` and height `H`, the measurement requires `0 ≤ x0 < x1 ≤ W` and `0 ≤ y0 < y1 ≤ H`. A rectangle outside these bounds or with no pixels yields an invalid-parameter error. An annotation carries geometry in dataset coordinates and plane selection when applicable, with optional descriptive data.
- For the candidate `u16` ROI mean, sum source samples with a checked `u64` accumulator and divide by the number of selected pixels as `f64`. Accumulator overflow yields a measurement error. The candidate result carries the mean, count, and ROI and plane context. There is no integer rounding of the mean. The [fixture reference](../../testdata/README.md#known-pixels-and-roi) selects `[1, 4) × [1, 3)` and gives an exactly representable mean of `9929.5`.

## Storage and errors

- Start with typed contiguous memory for a decoded plane or a small dataset. Evaluate `ndarray` and a narrow typed buffer/view with explicit shape and stride semantics. Pixel access must also accommodate a lazy source that materializes a selected plane or tile on request. The ability of a specific reader to service a tile without decoding a whole plane is measured in M0-04.
- Storage and IO return contextual errors. Candidate categories cover unrecognized format, corrupt data, unsupported encoding or layout, conflicting or unusable metadata, resource limits, cancellation, and invalid operation parameters. Error context can identify the input, plane, structural element, or parameter. M0-07 owns the shared command error and cancellation contract.

## Decisions to validate

| Proposed contract or open choice | Evidence needed |
|---|---|
| Logical axes, source IFD/series mapping, and physical strides | In M0-04, verify coordinates against known pixels and exercise multi-IFD interpretation. Resolve missing and conflicting metadata per the TIFF profile. |
| Owned buffer or `ndarray`, plane views and lazy source | In M0-04, compare typed access, relevant copy/allocation costs, and the minimum interface for plane/tile reads and limits. |
| ROI plane binding and contrast independence | Use the fixture with the selected reader and measure the same source ROI before and after contrast changes when GUI/measurement integration is available. Verify pixel-boundary behavior through the UI. |
| Numeric contract outside the first `u16` case | Confirm included types, large-ROI precision, overflow and error behavior, float NaN/Inf handling, and tolerances for in-scope operations. |
| Calibration and metadata import, provenance and persistence | Review which fields the selected profile must preserve, fallback behavior, and which document state must persist. |

The fixture self-check supplies reference bytes, a decoded plane, and a numeric reference for review. M0-04 must exercise the candidate Rust reader, and later integration evidence must exercise the display and measurement contracts.
