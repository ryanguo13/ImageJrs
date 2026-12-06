# ImageJRS TIFF profile and reader validation

2026-11-27. Evidence for M0-03, M0-04, M1-01, and M3-01 on Windows.

## Input profile v0.2

The viewer's opening contract covers a single, uncalibrated grayscale u16 plane. The M0 spike separately reads two IFDs to establish what a future multipage implementation can use.

| Property | Accepted encoding and interpretation |
|---|---|
| Container | Classic TIFF with magic 42 and signatures `49 49 2A 00` (little-endian `II`) or `4D 4D 00 2A` (big-endian `MM`). One main IFD, no SubIFD, no role inferred for any additional IFD. IFD and out-of-line strip tables are word-aligned. |
| Spatial grid | Nonzero width and height. Ordered X/Y, zero-based pixel indices, top-left origin with X right and Y down. X varies fastest in the returned buffer. The plane has no C/Z/T axis or physical spacing. |
| Samples | BitsPerSample must be 16 and PhotometricInterpretation must be 1 (BlackIsZero). One unsigned sample per pixel. Compression, Orientation, SamplesPerPixel, PlanarConfiguration and SampleFormat are 1 when present and default to 1 when omitted. All sample layout fields use scalar SHORT values. |
| Storage | Uncompressed strips, logical order from the strip tables. Width, height, strip offsets and strip byte counts are required. They and the optional RowsPerStrip use SHORT or LONG. RowsPerStrip defaults to `u32::MAX` and must be nonzero. Scalar SHORT and pairs of SHORT table entries occupy the leading bytes of the four-byte entry field. Larger tables use a file offset. Table lengths must match the strip count. Each strip carries exactly two bytes per pixel for its actual rows. The header, directory, external tables and strip spans are disjoint and within the file. |
| Metadata | The allowed tags are 256, 257, 258, 259, 262, 273, 274, 277, 278, 279, 284 and 339. Missing physical spacing is valid and reported as unknown. Calibration, ImageDescription (including ImageJ/OME), subfile metadata and all other tags are rejected. Unknown-tag payloads are left unread. Invalid types or counts on allowed fields, duplicate/out-of-order entries and structural conflicts are corrupt. |
| Resource bounds | A regular file of at most 64 MiB, at most 32,768 pixels per axis, a 16,777,216-pixel plane budget (32 MiB of source samples), and at most 256 first-IFD entries. Path and handle are checked for regular-file status. Dimensions and strip tables are checked before the fallible pixel allocation. Concurrent modification during import is outside the supported workflow. |
| Deferred | BigTIFF in either byte order, tiled, compressed, color, multipage viewing, float32, PNG, OME, physical calibration imports, write/export and cross-restart persistence. The versioned profile makes no OME dimension or series-mapping claim. |

An out-of-profile TIFF tag or recognized TIFF encoding such as WhiteIsZero returns `Unsupported`. Malformed in-profile structures return `Corrupt`. A recognized additional IFD gets an explicit multipage rejection after a bounded check of its declared range. File access failures return `Io`, unknown signatures such as PNG return `UnrecognizedFormat`, and limits return `ResourceLimit`.

Format reference for IFDs, fields, strip layout and sample type. [Adobe TIFF 6.0 specification](https://download.osgeo.org/libtiff/doc/TIFF6.pdf)

## Fixtures and acceptance matrix

The [fixture inventory](../testdata/README.md) records generators, expected pixels, SHA-256 and CC0 1.0 for each checked-in TIFF. Reader rejection cases are derived at test time from those fixtures and use temporary files.

| Capability | Input and assertion | Evidence |
|---|---|---|
| M1 exact source values and coordinate probe | `calibration-slide-16bit.tif`. 5 × 4, every coordinate compared separately with the golden values, `(3,2) = 32773`, and out-of-bounds probes return `None`. | M0 candidate and M1 formal open passed. |
| M3-01 big-endian source values and measurement | `u16-be.tif` and `u16-be-multistrip.tif`. Compare every source sample to the golden values on the 5 × 4 and 5 × 5 grids, check unknown spacing, and verify ROI `[1,4) × [1,3)` returns 6 samples, total 59577, and mean 9929.5. | `opens_big_endian_golden_planes_and_measures_source_values` |
| Axis and metadata interpretation | Original and multistrip samples retain X-fastest row order. Check calibration and ImageDescription tag absence in the spike separately from the pixel values, and `physical_spacing() == None` in M1. | Passed. |
| Optional tags and strip storage | `u16-defaults.tif` with six omitted tags, `u16-multistrip.tif` with three reverse-positioned strips and a partial final strip, plus generated small strip tables. Big-endian tests cover one and two inline SHORT values and out-of-line SHORT and LONG tables. | M1 fixtures and inline test. M3-01 golden and generated SHORT-table tests. |
| Multipage experiment | `u16-multipage.tif`. Verify 20 exact values per page in IFD 0 then IFD 1, and end of chain. | M0 candidate passed. The M1 opening interface explicitly rejects multipage. |
| Clear error on unsupported encoding or metadata | BigTIFF in either byte order. Out-of-profile inputs include multipage, bit depth, signed and float sample formats, compression, WhiteIsZero, RGB/model variants, orientation, tiles, SubIFD, ImageDescription, calibration and private tags. | M1 rejection tests. M3-01 exercises big-endian BigTIFF, multipage, bit depth, compression, WhiteIsZero, and the same tile, SubIFD, ImageDescription, calibration and private-tag rejections. |
| Clear error on corruption and limits | Truncated signature/header/directory/payload, zero dimensions/RowsPerStrip, overlap between strip data and the IFD or between the two strip tables, truncated next IFD, wrong strip size or field count, duplicate tags, and encoded-file, axis, pixel and IFD-entry limits. | M1 rejection tests and M3-01 big-endian truncation, invalid IFD and strip table range, count, alignment, overlap, axis, plane and IFD-entry limit tests. |
| Clear error on file or signature | Missing and nonregular paths produce `Io`. An unrecognized signature produces `UnrecognizedFormat`. | M1 rejection tests passed. |
| Non-destructive display | Original sample. GUI probe must retain 32773 when contrast changes. | Core exposes immutable source pixels. See the [M2 admission record](m2-admission.md) for viewer evidence. |
| M2 reference measurement | Original sample, half-open ROI `[1,4) × [1,3)`, 6 samples, total 59577, mean 9929.5. | M0 Rust candidate and Pillow reference checked. Product measurement belongs to M2. |

## M3-01 technical decision

Classic big-endian input extends the existing single-plane u16 workflow with a second byte order. The signature selects how `open_tiff` decodes IFD counts, tags, entries, pointers, strip tables and samples. Both byte orders use the same validation of the directory, strip spans, metadata and resource budgets before producing the same row-major `Plane`. The change requires no new runtime dependency or measurement API.

On Windows GNU, all 17 core integration tests, formatting and Clippy passed offline. The independent read-only review exercised 78 separately generated inputs across both byte orders. The pinned `tiff` 0.11.3 candidate independently decoded all 20 and 25 samples in the big-endian goldens. The multistrip sample stores strip offsets `[38, 18, 8]` in logical order with byte counts `[20, 20, 10]`.

The workspace build and tests passed on Windows. The existing little-endian window smoke passed file opening, corrupt-file recovery, the wide plane, and ROI after zoom, pan and contrast changes. A separate native window check opened each big-endian fixture in the production executable and used `window_smoke` with the viewer's canvas code to exercise its probe and rectangle tool. Both fixtures reported `(3,2) = 32773`, unknown physical spacing, and ROI `[1,4) × [1,3)` with 6 samples, sum 59577 and mean 9929.5.

```powershell
cargo +stable-x86_64-pc-windows-gnu build --workspace --all-targets --locked --offline
cargo +stable-x86_64-pc-windows-gnu test --workspace --locked --offline
cargo +stable-x86_64-pc-windows-gnu fmt -p imagejrs-core --check
cargo +stable-x86_64-pc-windows-gnu clippy -p imagejrs-core --all-targets --locked --offline -- -D warnings
pwsh -NoProfile -File crates/imagejrs-viewer/tests/windows-smoke.ps1
```

## M0 candidate experiment

The original experiment used a standalone Cargo project under the Windows temporary directory. The [source](../testdata/io-spike/main.rs), manifest and lock templates are preserved for reproduction. `tiff` decoded unsigned grayscale pixels with `read_image`, accessed individual strips with `read_chunk`, and traversed the multipage chain via `more_images` and `next_image`. The experiment compared all expected X/Y coordinates and checked metadata separately. No physical Z, channel or time semantics were inferred from IFD order.

From the repository root in PowerShell:

```powershell
$ioSpike = Join-Path ([System.IO.Path]::GetTempPath()) ('imagejrs-io-spike-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path (Join-Path $ioSpike src) | Out-Null
Copy-Item testdata/io-spike/Cargo.toml.in (Join-Path $ioSpike Cargo.toml)
Copy-Item testdata/io-spike/Cargo.lock.in (Join-Path $ioSpike Cargo.lock)
Copy-Item testdata/io-spike/main.rs (Join-Path $ioSpike src/main.rs)
python -B testdata/generate_tiff_variants.py (Join-Path $ioSpike samples) --benchmark
if ($LASTEXITCODE -ne 0) { throw 'Benchmark fixture generation failed' }
cargo +stable-x86_64-pc-windows-gnu run --release --locked --manifest-path (Join-Path $ioSpike Cargo.toml) -- testdata/calibration-slide-16bit.tif (Join-Path $ioSpike samples/u16-multipage.tif) (Join-Path $ioSpike samples/u16-multistrip.tif) (Join-Path $ioSpike samples/u16-defaults.tif) (Join-Path $ioSpike samples/u16-benchmark.tif)
if ($LASTEXITCODE -ne 0) { throw 'Reader spike failed' }
cargo +stable-x86_64-pc-windows-gnu tree --locked --manifest-path (Join-Path $ioSpike Cargo.toml) --edges normal,build
```

Add `--offline` to each Cargo command when the locked dependencies are already cached.

### Performance and representation

Windows 11 Pro build 26300, Intel i5-12600KF (10 cores, 16 logical processors), 31.84 GiB visible RAM, rustc 1.100.0 x86_64-pc-windows-gnu. Single thread, release mode, warm in-memory encoded input, 2048 × 2048 u16, 32 uncompressed strips of 64 rows. Times are medians of five batches after a warm-up. File open and filesystem cache effects are outside these measurements.

| Operation | Median | Buffer materialized |
|---|---:|---:|
| Decoder construction + full-plane decode | 1841.517 µs/op (40 iterations per batch) | 8 MiB of source samples |
| Decoder construction + first-strip decode | 10.961 µs/op (200 per batch) | 256 KiB of source samples |
| Linear scan of the decoded `Vec<u16>` | 578.737 µs/op (60 per batch) | Existing allocation |
| Linear scan through a borrowed `ndarray::ArrayView2` | 517.868 µs/op (60 per batch) | Existing allocation, view built before timing |

The candidate's incremental unit is a strip for this fixture. Each harness execution excludes RSS, cold I/O and GUI performance. A read-only subagent independently regenerated all three fixture hashes, decoded the same five IFDs, and measured 2006.812, 10.527, 545.857 and 525.707 µs/op in the table's order. The scan results support treating the two contiguous views as comparable for this workload. The strip result establishes bounded output for the exercised layout. Tiled, compressed and large-stack behavior remain unverified.

### Selection and dependency evidence

- `tiff 0.11.3` declares MIT and Rust 1.85.0. The experiment disabled default compression features. Its active dependencies included `half` and `quick-error`, with `zerocopy`, `cfg-if` and macro tooling below them. [Pinned tiff package](https://crates.io/crates/tiff/0.11.3)
- `ndarray 0.17.2` declares MIT OR Apache-2.0 and Rust 1.64. Default `std` was used. Its active tree includes `matrixmultiply` (declares Rust 1.75), `rawpointer` and `num-*`. [Pinned ndarray package](https://crates.io/crates/ndarray/0.17.2)
- Cargo's resolved Windows GNU metadata reports permissive license expressions for the active spike graph (MIT/Apache-2.0 alternatives, BSD-2-Clause alternatives and the Unicode-3.0 component of `unicode-ident`). The pinned candidates built and ran on Windows GNU without Java or external codecs. Their declared MSRVs were read from Cargo metadata. Linux/macOS and the declared minimum toolchains were not executed for the spike.
- The M1 reader uses a profile-specific safe Rust parser with zero registry dependencies. It validates allowed tags, byte ranges, resources and the profile before expanding source pixels into one row-major `Vec<u16>`. A broad decoder still needs the same preflight decisions to avoid rendering unknown metadata as a plain plane. The borrowed ndarray view worked without a pixel copy, but M1 requires only contiguous X/Y access and an immutable slice. A future lazy plane/tile contract can use the candidate strip evidence when multi-IFD navigation or large data enters scope.

## M1 formal verification and handoff

The root README uses the machine's configured stable toolchain and native linker. On the Windows host with the GNU toolchain, use the explicit toolchain selector for the same viewer invocation and core checks.

```powershell
cargo +stable-x86_64-pc-windows-gnu run --locked -p imagejrs-viewer -- testdata/calibration-slide-16bit.tif
```

```powershell
cargo +stable-x86_64-pc-windows-gnu build --locked -p imagejrs-core
cargo +stable-x86_64-pc-windows-gnu test --locked -p imagejrs-core
cargo +stable-x86_64-pc-windows-gnu clippy --locked -p imagejrs-core --all-targets -- -D warnings
```

The Windows workspace build, all 8 integration tests and Clippy passed. The first isolated run exposed a test-only 48/60 assertion about the spacing between tag records. Locating both fields by tag ID suffices. The corrected corruption test, including overlapping strip tables, passed.

The read-only subagent also ran 8 repository tests and four additional isolated checks of its own, including a separately constructed TIFF with two inline SHORT strip-table entries and an IFD after the strip data. The review prompted the extra regular-file check before opening paths and the bounded next-IFD range check. Native Linux/macOS behavior and concurrent path replacement were outside the Windows review.

The SuperARIS board read succeeded and showed no recorded roles or tasks and no launch binding. The current chat read the `engineer/0002` packet, navigation, scope, recovery and project-agent resources. Evidence of reading is present, while native owner binding remains under the planning chat's coordination.
