# ImageJRS M0 First-Phase Backlog

**Scope:** M0 project definition and technical validation, planned for 1-2 weeks. This is a sequenced backlog, not a delivery-date commitment. Spike outcomes may change dependencies and phase boundaries. The project plan says ImageJRS starts from an empty directory; initial repository setup is included, but technology selection is kept open until evidence from spikes is recorded.

## Execution map

```mermaid
flowchart LR
  A[ M0-01 Scope and assumptions ] --> B[ M0-02 Data model ADR ]
  A --> C[ M0-03 Sample and licensing plan ]
  B --> D[ M0-04 ndarray and TIFF spike ]
  C --> D
  A --> E[ M0-05 GUI spike: egui vs Slint ]
  D --> F[ M0-06 Consolidate support matrix and CI proposal ]
  E --> F
  B --> G[ M0-07 Command, errors, logging, cancellation contract ]
  F --> H[ M0-08 Repo bootstrap decision and first setup ]
  G --> H
```

*Caption: Proposed dependencies among M0 tickets, derived from the project plan's M0 deliverables and its stated rule to establish the workspace/CI after technical spikes.*

Tickets M0-02 and M0-03 can run in parallel after M0-01. M0-04 and M0-05 can then run in parallel; M0-06 and M0-07 can overlap after their inputs are available. M0-08 is intentionally last so bootstrap dependencies reflect spike evidence.

## Tickets

### M0-01 — Confirm product scope and M0 decision questions
- **Goal:** Turn the draft vision, MVP success conditions, and non-goals into a reviewable scope baseline.
- **Dependencies:** None.
- **Deliverables:** ADR-001 covering target users, one representative scientific workflow, MVP boundaries, explicit non-goals, Windows-first development priority, compatibility language, and M0 decision questions; a short decision log separating confirmed constraints from assumptions.
- **Acceptance criteria:** Choose one end-to-end workflow with named input, operation sequence, and expected output; choose strict MVP Must-have and Deferred lists; each capability and non-goal is captured without expanding promises; no claim of full ImageJ1 macro/plugin compatibility; open choices and assumptions are labeled; reviewers can identify what M0 must prove before M1 starts.
- **Estimated effort:** 0.5-1 person-day.
- **Risks:** Draft planning language may be mistaken for a binding product commitment. Record unresolved scope decisions instead of silently resolving them.

### M0-02 — Draft scientific image data contract (ADR-002)
- **Goal:** Define the minimum model that can preserve scientific pixel values and axis/calibration meaning across GUI and non-GUI use.
- **Dependencies:** M0-01.
- **Deliverables:** ADR-002 sketch for `ImageDocument`, ordered named axes (at minimum X/Y and optional Z/C/T plus unknown axes), explicit pixel types, color model/sample layout, physical calibration, metadata, ROI/annotation and provenance; initial storage and error-model options.
- **Acceptance criteria:** The document explicitly distinguishes channels from RGB samples; does not imply display LUT/contrast changes source pixels; records the need for memory-contiguous and lazy plane/tile access; lists unresolved model decisions for spike validation; core is specified as independent of GUI, format implementations, and global state.
- **Estimated effort:** 1-2 person-days.
- **Risks:** Prematurely designing a universal N-dimensional or storage API can impede learning; keep this an ADR with a minimal contract and explicit alternatives.

### M0-03 — Establish fixture provenance and format test plan
- **Goal:** Make the IO spike testable without relying on unlicensed or untraceable data.
- **Dependencies:** M0-01.
- **Deliverables:** Test-data inventory/plan for small self-generated PNG and TIFF fixtures; generation instructions; provenance/license fields (source, license, version, checksum where applicable); versioned TIFF/OME-TIFF support profile covering sample layout, bit depth/signedness, endianness, strip/tile, compression, IFD/series interpretation, required calibration/metadata, and unsupported/conflicting metadata policy; test matrix with a fixture per MVP Must-have.
- **Acceptance criteria:** Any fixture proposed for repository inclusion is self-generated or has documented permission/license and provenance; tests verify pixel values separately from axis/metadata mapping; OME mapping rules cover `DimensionOrder`/`TiffData` when OME is in scope, plus absent/malformed/conflicting metadata behavior; no external sample is assumed redistributable without evidence; unresolved fixture gaps are recorded.
- **Estimated effort:** 0.5-1 person-day.
- **Risks:** A tiny synthetic fixture may not reveal real-world TIFF variation; M0 establishes a baseline, not broad format compatibility.

### M0-04 — Spike ndarray/lazy source and TIFF read path
- **Goal:** Determine whether candidate data representations and TIFF readers can meet the M0 read-path requirements, based on executable evidence.
- **Dependencies:** M0-02 and M0-03.
- **Deliverables:** Minimal isolated prototype and report comparing `ndarray` with a narrowly scoped `ImageSource`/view approach as needed; measured TIFF reader coverage for selected fixture(s), including multipage and the agreed numeric path(s); recorded compression, bit-depth, metadata, incremental-read limitations and observed performance baseline; dependency/license/MSRV/platform checks for candidates.
- **Acceptance criteria:** Every TIFF profile Must-have has a fixture-backed path exercised; ADR-001 explicitly says whether both 16-bit and float32 are required; pixel values and IFD-to-axis interpretation are checked against known expectations, including plane reorder/missing metadata cases when OME is in scope; unsupported features are explicit; report distinguishes observations from crate claims and full decode from lazy/incremental access; no dependency is declared selected absent the recorded checks.
- **Estimated effort:** 2-3 person-days.
- **Risks:** Reader coverage may be narrower than required; a small spike cannot establish broad TIFF/OME compatibility or large-file safety. Do not generalize beyond tested variants.

### M0-05 — Compare minimal image-canvas GUI spikes
- **Goal:** Check whether candidate desktop UI approaches can show one scientific image plane and remain responsive during background work.
- **Dependencies:** M0-01; M0-02 supplies the plane/display contract.
- **Deliverables:** Minimal equivalent egui/eframe and Slint spike, or a documented reason one candidate could not be fairly prototyped; comparison covering single-plane display, basic zoom/pan interaction, background task responsiveness, high-DPI behavior, menu/shortcut and accessibility constraints, GPU upload, cross-platform packaging and deployment size where measurable.
- **Acceptance criteria:** A spike displays the same known fixture plane; a representative background task is run while interaction is observed and freeze behavior recorded; each comparison item is marked observed, not tested, or unresolved; recommendation is provisional and does not leak UI dependencies into core.
- **Estimated effort:** 2-3 person-days.
- **Risks:** Minimal spikes cannot establish full accessibility, performance, or packaging quality. Findings may depend on target platform and hardware; record environment and do not claim cross-platform proof from one machine.

### M0-06 — Consolidate support matrix, gaps, and M0 evidence
- **Goal:** Translate IO and UI spike findings into an honest initial support matrix and M0 acceptance record.
- **Dependencies:** M0-04 and M0-05; M0-03 fixture inventory.
- **Deliverables:** Draft format/support matrix; technical decision log with evidence and alternatives; unsupported-capability list; measured spike environment and performance baseline; M0 exit review recording whether requirements passed, failed, or remain unverified.
- **Acceptance criteria:** Each support statement points to a tested fixture/procedure or is labeled planned/unverified; every TIFF profile Must-have and agreed 16-bit/float32 path has an outcome; GUI plane display and background responsiveness have outcomes; measured baseline includes machine, data shape, operation and relevant cache/thread conditions where available; no absent result is represented as success.
- **Estimated effort:** 0.5-1 person-day.
- **Risks:** An initial matrix can be misread as a compatibility guarantee. Label it draft, scope claims to tested cases, and record known gaps.

### M0-07 — Define shared command execution and observability contract
- **Goal:** Resolve the minimum command schema and execution semantics needed for both future UI and batch entry points.
- **Dependencies:** M0-01 and M0-02; coordinate with M0-04/05 findings where relevant.
- **Deliverables:** Short ADR or contract note for command inputs/outputs/parameters, units and axis constraints, reproducibility, source mutation semantics, progress, cancellation, logging, and contextual error categories; explicit boundary between built-in static commands and any later plugin/script mechanism.
- **Acceptance criteria:** Contract supports a common future API for UI and headless/batch invocation; cancellation/progress/logging behavior is specified as a decision or clearly marked open; errors distinguish at least format/corruption/unsupported/resource exhaustion/cancellation/algorithm parameter categories as proposed in the plan; no dynamic plugin ABI or scripting runtime is selected in M0 without separate evidence and security review.
- **Estimated effort:** 1-2 person-days.
- **Risks:** Locking a large command framework before any command exists. Keep only the stable cross-entry-point requirements and defer implementation detail.

### M0-08 — Bootstrap the empty repository from M0 decisions
- **Goal:** Create the smallest maintainable repository foundation after spike results have informed dependencies and boundaries.
- **Dependencies:** M0-06 and M0-07; ADR-001/002 decisions recorded.
- **Deliverables:** Root project/developer overview; Cargo workspace skeleton with only justified initial crates; CI skeleton for Windows, Linux, and macOS build checks where feasible, prioritizing Windows developer experience; formatting/lint/test conventions and dependency/license review checklist; initial ADR and fixture directory structure. No product feature implementation is required by this ticket.
- **Acceptance criteria:** Workspace builds from a clean checkout; CI configuration and its platform coverage are documented and runnable or explicitly marked pending runner setup; no spike-only dependency is promoted without a decision; core/UI/IO dependency direction is documented; no fixture enters the repo without provenance; README describes setup and current limitations.
- **Estimated effort:** 1-2 person-days.
- **Risks:** Bootstrapping too early can freeze unvalidated dependencies and crate boundaries; keep crate count small and allow restructuring before public APIs stabilize.

## Assumptions and sequencing notes

- **Assumption:** “Empty repo” means no existing product code or application interface suitable for recording/replay. Confirm the repository state before bootstrap; the plan explicitly says there is no existing Rust/Java application API for `rust-anything` to record.
- **Assumption:** M0's 1-2 week estimate is elapsed phase guidance, not a promise; tickets are person-day estimates and may overlap.
- **Assumption:** M0's “16-bit/float data reading path” is ambiguous between one of 16-bit or float32 and both. ADR-001 must resolve this before M0 can pass; neither interpretation proves other pixel types or TIFF variants.
- **Assumption:** The first spike should prioritize ordinary TIFF and the smallest representative fixtures. OME-TIFF, BigTIFF, vendor formats, broad compression coverage, and OME-Zarr support are not automatically M0 commitments.
- **Assumption:** CI skeleton means build-oriented checks initially; full release, packaging, and three-platform smoke-test coverage belong to later milestones unless M0 exposes a blocker.
- **Assumption:** License and maintenance checks apply to any candidate before adoption; no candidate crate is selected by this backlog.

## rust-anything: role and ambiguity

The plan is explicit that `rust-anything` is a behavior-recording and differential-replay tool for incremental migration, not an automatic translator, image-processing library, GUI framework, or ImageJ plugin runtime. Since ImageJRS starts from an empty directory and has no existing application interface to record, it is not a project-initialization dependency and should not block M0. Correct role: consider only later as an optional differential-testing aid if a clearly defined legacy behavior adapter exists, with isolated test data and no production credentials. Passing recorded cases demonstrates agreement on those cases only; it does not establish scientific correctness. M0 quality evidence should come from repository fixtures, properties, format checks, and independent algorithm validation. The plan provides a source link for rust-anything, but this backlog does not independently verify its current status or capabilities beyond the supplied plan.

## Open questions

- Which target user and single scientific workflow define MVP, and which features are Deferred?
- Which TIFF/OME-TIFF variants, compression, sample layouts, axes and metadata are required for the versioned support profile?
- Does M0 require both 16-bit and float32, or one? Resolve before marking M0 complete.
- What numeric semantics (rounding/overflow, NaN/Inf, histogram bins, threshold comparisons, ROI boundary convention) apply to each MVP operation, and what fixtures establish expected values?
- What target machine(s) and representative data dimensions define UI/IO baseline measurements?
- What persists across restarts: metadata, ROI, derived data, and/or operation provenance/history?
- Is any `ndbioimage` version/feature/licensing acceptable, including a no-Java build, or should it remain comparison-only?
- Which decisions can be made from spikes alone and which require product-owner review before M1?
