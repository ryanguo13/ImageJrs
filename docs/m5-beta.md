# M5 internal Beta execution record

Status: execution candidate only. This document does not grant M5 acceptance or authorize public distribution. Human trial results remain pending until a trial participant completes m5-trial-checklist.md independently.

## Candidate and traceability

The candidate is version 0.1.0, built from a portable source tree rather than asserted to be a clean commit. Each archive contains BUILD-PROVENANCE.json, a SHA-256 manifest of source files, Cargo dependency license metadata, and available license/notice text. The provenance records the source Git HEAD and full git status --short --branch --untracked-files=all snapshot. .git, .aris, target, dist, and the two evidence-only M5 documents are excluded from file hashing; generated package files and binaries are therefore not misrepresented as source. The evidence documents are excluded to prevent circular package-hash provenance. Compare the packaged source hashes against the exact checkout used to build.

Only portable ZIP (Windows) and TAR.GZ (Linux/macOS) archives are produced. No installer, code signature, automatic update, or public release is included. The archive bundles the synthetic CC0 TIFF and versioned batch/extension examples. It does not bundle third-party ImageJ images.

## Reproduction

Python 3.12+ is required by the packager and safe TAR extraction verifier. The Windows run recorded below used Rust 1.100.0 GNU and the pre-existing local binutils directory containing dlltool.exe; for that host the exact verification commands were:

    $env:PATH = "$env:TEMP\imagejrs-gui-m0-20261126\ucrt64\bin;$env:PATH"
    cargo +stable-x86_64-pc-windows-gnu fmt --all -- --check
    cargo +stable-x86_64-pc-windows-gnu clippy --workspace --all-targets --locked -- -D warnings
    cargo +stable-x86_64-pc-windows-gnu test --workspace --locked
    cargo +stable-x86_64-pc-windows-gnu build --workspace --release --locked
    python scripts/release/package.py package --toolchain stable-x86_64-pc-windows-gnu --platform windows --arch x86_64 --output target/release/imagejrs-0.1.0-windows-x86_64-rc3.zip
    python scripts/release/package.py verify --run-cli target/release/imagejrs-0.1.0-windows-x86_64-rc3.zip

The packager refuses an existing archive or checksum path; use a new output filename for repeat runs. The manually dispatched .github/workflows/release.yml pins Rust 1.100.0 with the versioned dtolnay action ref, Python 3.13.14 and runner families Windows 2025 / Ubuntu 24.04 / macOS 26. It builds locked dependencies, packages ZIP on Windows and TAR.GZ on Linux/macOS, verifies CLI/extension replay, then uploads the archive and checksum sidecar. It does not create a GitHub Release or tag. This workflow was configured but not remotely dispatched during this task.

## Evidence and limits

Execution on 2026-11-27 (Asia/Shanghai), Windows x86_64. The default MSVC attempt could not link: PATH's link.exe was Git's Unix link utility and the installed Visual Studio 2022 instance had no MSVC C++ tool directory. The installed stable GNU toolchain initially could not find dlltool.exe; adding the local binutils directory to PATH resolved that environment issue. With rustc 1.100.0 / cargo 1.100.0, host target x86_64-pc-windows-gnu, all locked gates then passed: rustfmt, Clippy with -D warnings, 39 workspace tests, and full workspace release build.

Candidate archive: target/release/imagejrs-0.1.0-windows-x86_64-rc3.zip. SHA-256: b7c19f7245bbd2872f0cdc93451bc2f01d79933994b6e5f9fab69a3d33019a05. Sidecar: same path plus .sha256. Source manifest: 78 repository source/asset files; SHA-256 9424cca5e022a1c3a2f9677953fb92ff7cadeddeb99d53f4ade094266e388919. The prior RC2 package was reproducible across two invocations. RC3 was rebuilt after the planning/admission evidence changed; its current source-manifest SHA-256 is recorded above. Provenance Git HEAD bdfaddf0fdfe029324ec33cad1392fface73d38d; the captured working tree was dirty/untracked (the initial status already contained PROJECT_PLAN.md and README.md edits and substantial untracked project files). The package explicitly records that source status; it makes no clean-checkout claim. All five workspace crates report version 0.1.0.

The final RC3 archive passed safe temporary extraction, binary/inventory checks, full source-manifest comparison, archive-sidecar check, CLI replay for both endian fixtures, and extension preview. The packaged release viewer also passed the Windows M3 GUI automation from target/package-rc3-smoke; its window harness remained the pre-existing debug example.  It measured 6 / 59577 / 9929.5, independently read the CSV back, restored the saved ROI in a new viewer process, exercised error/recovery cases and verified the fixture hash remained fd134a39ca58d4fd2554ab90c19032b6cc16e2d40e5d0764db22ce4669b6dc69. This was automated testing on the developer workstation, not the independent clean-environment human trial.

The project has no application preference/config directory or settings store in the inspected code; configuration migration is not applicable. Sessions are explicit user-selected JSON documents with their own schema version. PE import inspection found Windows system libraries (including OpenGL/MSVCRT) and no bundled third-party runtime DLL; the packaged release viewer launched on this host, but a fresh-machine dependency check is still part of the human trial.

The existing CI check workflow and new manual package workflow target Windows, Linux and macOS. No remote run was initiated. Linux x86_64 and macOS arm64 archives, startup, GUI paths and system dependencies remain unverified here. TIFF profile and reader limits are in packaged TIFF-SUPPORT.md and docs/io-validation.md.

Application-level persistent configuration: **none identified; configuration migration is not applicable**. Sessions are explicit user-selected JSON documents, not hidden application preferences. The session format has its own version and validation behavior, recorded in docs/m3-document-format.md.

| Platform | Build/archive | Launch/workflow | Installer/upgrade/signing |
|---|---|---|---|
| Windows x86_64 GNU | Locked release build + portable ZIP passed locally | Packaged GUI/CLI/extension automation passed on this host | Not offered / not tested |
| Linux x86_64 | Workflow configured; not run | Not tested | Not offered / not tested |
| macOS arm64 | Workflow configured; not run | Not tested | Not offered / not tested |

Dependency-license metadata includes 376 Cargo packages and 577 available license/notice text files. Five workspace application crates have no declared license in their manifests; this is unresolved. Do not redistribute outside the authorized internal evaluation scope until the project owner selects and records the application license and reviews all dependency notices. This inventory is not legal advice or proof of redistribution approval.

## Recovery and human trial

This is a portable archive, so recovery means stop the candidate process, retain any user-created CSV/session files, and return to the previously retained archive. The candidate does not migrate an installation or overwrite a prior archive. Do not delete trial output while diagnosing a failure.

The clean-environment trial checklist is a separate, unsigned human record. Automated results must not be copied into its participant outcome fields.
