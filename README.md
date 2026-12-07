# ImageJRS

ImageJRS aims to deliver the familiar Fiji/ImageJ desktop and its core image-analysis workflows in Rust, with performance measured against Fiji. The Windows review build opens grayscale and RGB images in independent windows, supports Z/C/T navigation, and provides ROI measurements, processing commands and Results export. Display contrast, zoom and pan operate on the view. The pixel probe reports the original sample. [Windows trial, supported workflows and measurement evidence](docs/fiji-parity-evidence.md)

## Run the viewer

With Rust 1.95 or newer and a working native linker, run this command from the project root.

```text
cargo run --locked -p imagejrs-viewer -- testdata/calibration-slide-16bit.tif
```

On the tested Windows machine, builds used `cargo +stable-x86_64-pc-windows-gnu` and MinGW-w64 binutils on the build process's PATH. After building, launch the viewer directly from PowerShell with `.\target\debug\imagejrs-viewer.exe testdata/calibration-slide-16bit.tif`.

The reference image has 5 columns and 4 rows. Source position (3, 2), indexed from zero, has intensity **32773**. Use that point to check the probe before and after adjusting the display. The [input profile](docs/io-validation.md) lists accepted encodings, metadata policy and size limits. The [sample inventory](testdata/README.md) includes the full pixel grid and regeneration instructions.

To reproduce the rectangular measurement, select the **Rectangle** tool and drag from the center of pixel (1, 1) to the center of (3, 2). Choose **Analyze › Measure** or press **Ctrl+M**. The Results row reports area **6** and mean **9929.500**. The saved table also includes the exact mean **9929.5** and sum **59577**. A click selects one pixel. Rectangles use the current image's source coordinates across zoom, pan and contrast changes.

## Export a measurement and reopen a session

Choose **File › Save As** in the **Results** window to save the accumulated measurement rows. To write the original single-ROI CSV schema, choose **File › Export ROI CSV** from the main toolbar. [Original single-plane input profile](docs/io-validation.md)

Use **File › Save Session** in the main toolbar and reopen the JSON with **File › Open Session**. ImageJRS verifies the source image, restores the black and white display levels, fits the image to the window and restores the selected rectangle. The session references the TIFF by its absolute path. Keep the source TIFF available at that location. Use `imagejrs-viewer.exe --legacy` to reproduce the earlier M5 interface and its regression steps. [File formats](docs/m3-document-format.md)

## Develop and verify

Run the versioned batch example from the project root. Both TIFFs return a count of 6, sum of 59577 and mean of 9929.5. The standalone extension preview computes the mean as a fraction of the u16 maximum. [Batch jobs](docs/m4-batch.md) · [Extension manifests](docs/m4-extensions.md)

```text
cargo run --locked -p imagejrs-cli -- run crates/imagejrs-cli/examples/reference-job.json
cargo run --locked -p imagejrs-extensions --bin imagejrs-extension-host -- run testdata/calibration-slide-16bit.tif 1 1 4 3 crates/imagejrs-extensions/examples/normalized-mean.json
```

To test real data, download the official ImageJ T1 Head stack and Gel example with the reference replay. It writes a single-page u16 TIFF from T1 slice 65 that opens directly in the viewer. [ImageJ reference data and replay](docs/m4-imagej-reference.md) · [M5 admission record](docs/m5-admission.md)

The Cargo workspace contains `imagejrs-core` for source pixels, TIFF reading and measurement, `imagejrs-document` for export and session persistence, and `imagejrs-viewer` for desktop interaction. The libraries can be used without the UI. From a checkout with Rust, rustfmt and Clippy installed, run:

```text
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --workspace --locked
```

The CI configuration targets Windows, Linux and macOS. The [M1 viewer review](docs/m2-admission.md), [M2 measurement review](docs/m3-admission.md) and [M3 file and session review](docs/m4-admission.md) record the environments and workflows tested. Review the resolved dependency versions, enabled features, licenses and platform requirements when changing Cargo manifests. Regenerate the lockfile alongside any dependency change.

## Project plan

The roadmap starts with a two-image desktop trial, then covers core command parity and benchmarks against the same Fiji installation. [Project roadmap](PROJECT_PLAN.md#5-里程碑与验收) · [Desktop, command and performance acceptance plan](docs/fiji-parity-plan.md) · [Product scope and 0.1.0 history](docs/adr/ADR-001-product-scope.md)

## License

Licensed under the [Apache License, Version 2.0](LICENSE).
