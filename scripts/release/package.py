#!/usr/bin/env python3
"""Build provenance-rich portable ImageJRS archives."""
import argparse
import csv
import gzip
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import platform
import shutil
import subprocess
import tarfile
import tempfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[2]
BINARIES = ("imagejrs-viewer", "imagejrs-cli", "imagejrs-extension-host")
EXCLUDES = {".git", ".aris", "target", "dist", "__pycache__"}
EVIDENCE_ONLY = {"docs/m5-beta.md", "docs/m5-trial-checklist.md", "docs/fiji-parity-evidence.md"}


def run(*args, toolchain=None):
    command = ["cargo"] + (["+" + toolchain] if toolchain else []) + list(args)
    return subprocess.check_output(command, cwd=ROOT, text=True).strip()


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def version():
    path = ROOT / "crates/imagejrs-viewer/Cargo.toml"
    return tomllib.loads(path.read_text(encoding="utf-8"))["package"]["version"]


def provenance(stage, build_profile, target, toolchain):
    try:
        head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
        status = subprocess.check_output(["git", "status", "--short", "--branch", "--untracked-files=all"],
                                         cwd=ROOT, text=True).strip()
    except (subprocess.CalledProcessError, FileNotFoundError):
        head, status = "unavailable", "unavailable"
    files = sorted(p for p in ROOT.rglob("*") if p.is_file()
                   and not any(part in EXCLUDES for part in p.relative_to(ROOT).parts)
                   and p.relative_to(ROOT).as_posix() not in EVIDENCE_ONLY
                   and p.suffix != ".pyc")
    rows = [f"{digest(p)}  {p.relative_to(ROOT).as_posix()}" for p in files]
    (stage / "SOURCE-SHA256SUMS.txt").write_text("\n".join(rows) + "\n", encoding="utf-8")
    metadata = json.loads(run("metadata", "--locked", "--format-version", "1", toolchain=toolchain))
    workspace_versions = sorted({p["version"] for p in metadata["packages"]
                                  if Path(p["manifest_path"]).is_relative_to(ROOT)})
    if workspace_versions != [version()]:
        raise SystemExit(f"workspace version mismatch: expected only {version()}, found {workspace_versions}")
    rustc = subprocess.check_output(["rustc", "+" + toolchain, "-Vv"], cwd=ROOT, text=True).strip()
    rust_host = next(line.partition(":")[2].strip() for line in rustc.splitlines() if line.startswith("host:"))
    info = {"application_version": version(), "workspace_package_versions": workspace_versions,
            "rustc": rustc,
            "cargo": run("-V", toolchain=toolchain), "git_head": head, "git_status": status,
            "source_manifest": "SOURCE-SHA256SUMS.txt", "source_file_count": len(rows),
            "build_host": platform.platform(), "python": platform.python_version(),
            "build_profile": build_profile, "rust_target": target or rust_host,
            "release_type": "internal-beta-candidate; not for public distribution"}
    (stage / "BUILD-PROVENANCE.json").write_text(json.dumps(info, indent=2) + "\n", encoding="utf-8")


def licenses(stage, toolchain):
    workspace = json.loads(run("metadata", "--locked", "--format-version", "1", "--no-deps", toolchain=toolchain))
    metadata = json.loads(run("metadata", "--locked", "--format-version", "1", toolchain=toolchain))
    workspace_ids = {p["id"] for p in workspace["packages"]}
    direct = {dep["pkg"] for node in metadata["resolve"]["nodes"]
              if node["id"] in workspace_ids for dep in node["deps"]}
    with (stage / "DEPENDENCY-LICENSES.csv").open("w", newline="", encoding="utf-8") as stream:
        writer = csv.writer(stream)
        writer.writerow(("name", "version", "license", "direct-dependency-of-workspace-package", "license-file-metadata"))
        for p in sorted(metadata["packages"], key=lambda x: (x["name"].casefold(), x["version"])):
            writer.writerow((p["name"], p["version"], p.get("license") or "UNDECLARED",
                             p["id"] in direct, Path(p["license_file"]).name if p.get("license_file") else ""))
    notice_dir = stage / "licenses"
    notice_dir.mkdir()
    for p in metadata["packages"]:
        package_root = Path(p["manifest_path"]).parent
        notices = [notice for notice in package_root.iterdir()
                   if notice.is_file() and notice.name.casefold().startswith(("license", "licence", "copying", "notice", "patents"))]
        if p.get("license_file"):
            declared = package_root / p["license_file"]
            if declared.is_file():
                notices.append(declared)
        for notice in set(notices):
            destination = notice_dir / (p["name"] + "-" + p["version"] + "-" + notice.name)
            shutil.copy2(notice, destination)


def package(args):
    suffix = ".zip" if args.platform == "windows" else ".tar.gz"
    output = args.output.resolve() if args.output else ROOT / "target/release" / f"imagejrs-{version()}-{args.platform}-{args.arch}{suffix}"
    output.parent.mkdir(parents=True, exist_ok=True)
    binary_dir = args.binary_dir.resolve() if args.binary_dir else (ROOT / "target" / args.target / "release" if args.target else ROOT / "target/release")
    ext = ".exe" if args.platform == "windows" else ""
    with tempfile.TemporaryDirectory(prefix="imagejrs-package-") as temp:
        stage = Path(temp) / f"ImageJRS-{version()}"
        stage.mkdir()
        for name in BINARIES:
            source = binary_dir / f"{name}{ext}"
            if not source.is_file():
                raise SystemExit(f"missing release binary: {source}")
            shutil.copy2(source, stage / source.name)
        for relative in ("LICENSE", "packaging/README.txt", "packaging/TIFF-SUPPORT.md",
                         "testdata/calibration-slide-16bit.tif", "testdata/u16-be.tif",
                         "testdata/README.md",
                         "crates/imagejrs-extensions/examples/normalized-mean.json",
                         "docs/m4-batch.md", "docs/m4-extensions.md"):
            shutil.copy2(ROOT / relative, stage / Path(relative).name)
        job = json.loads((ROOT / "crates/imagejrs-cli/examples/reference-job.json").read_text(encoding="utf-8"))
        job["inputs"] = [{"path": "calibration-slide-16bit.tif"}, {"path": "u16-be.tif"}]
        (stage / "reference-job.json").write_text(json.dumps(job, indent=2) + "\n", encoding="utf-8")
        provenance(stage, "release" if not args.binary_dir else "explicit-test-input", args.target, args.toolchain)
        licenses(stage, args.toolchain)
        checksum_path = output.with_suffix(output.suffix + ".sha256")
        if output.exists() or checksum_path.exists():
            raise SystemExit(f"refusing to overwrite existing archive or checksum: {output}")
        if suffix == ".zip":
            with zipfile.ZipFile(output, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as bundle:
                for p in sorted(stage.rglob("*")):
                    if p.is_file():
                        name = (Path(stage.name) / p.relative_to(stage)).as_posix()
                        info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
                        info.compress_type = zipfile.ZIP_DEFLATED
                        info.external_attr = 0o100644 << 16
                        bundle.writestr(info, p.read_bytes(), compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
        else:
            with output.open("wb") as raw:
                with gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as compressed:
                    with tarfile.open(fileobj=compressed, mode="w", format=tarfile.PAX_FORMAT) as bundle:
                        for p in sorted(stage.rglob("*")):
                            if p.is_file():
                                info = bundle.gettarinfo(str(p), arcname=(Path(stage.name) / p.relative_to(stage)).as_posix())
                                info.uid = info.gid = 0
                                info.uname = info.gname = ""
                                info.mtime = 0
                                info.mode = 0o755 if p.name in BINARIES else 0o644
                                with p.open("rb") as stream:
                                    bundle.addfile(info, stream)
        manifest_hash = hashlib.sha256((stage / "SOURCE-SHA256SUMS.txt").read_bytes()).hexdigest()
    archive_hash = digest(output)
    checksum_path.write_text(f"{archive_hash}  {output.name}\n", encoding="ascii")
    print(f"PACKAGE={output}\nSHA256={archive_hash}\nSOURCE_MANIFEST_SHA256={manifest_hash}\nCHECKSUM={checksum_path}")


def verify(args):
    scratch = Path(tempfile.mkdtemp(prefix="imagejrs-unpack-"))
    try:
        if zipfile.is_zipfile(args.archive):
            with zipfile.ZipFile(args.archive) as bundle:
                for member in bundle.infolist():
                    rel = PurePosixPath(member.filename)
                    mode = member.external_attr >> 16
                    if rel.is_absolute() or ".." in rel.parts or "\\" in member.filename or (mode & 0o170000) == 0o120000:
                        raise SystemExit(f"unsafe ZIP entry: {member.filename}")
                    destination = scratch.joinpath(*rel.parts)
                    if member.is_dir():
                        destination.mkdir(parents=True, exist_ok=True)
                    else:
                        destination.parent.mkdir(parents=True, exist_ok=True)
                        with bundle.open(member) as source, destination.open("wb") as target:
                            shutil.copyfileobj(source, target)
        else:
            with tarfile.open(args.archive, "r:gz") as bundle:
                bundle.extractall(scratch, filter="data")
        roots = list(scratch.iterdir())
        if len(roots) != 1 or not roots[0].is_dir():
            raise SystemExit("archive must contain exactly one top-level directory")
        root = roots[0]
        manifest = root / "SOURCE-SHA256SUMS.txt"
        manifest_entries = {}
        for line in manifest.read_text(encoding="utf-8").splitlines():
            expected_hash, relative = line.split("  ", 1)
            if relative in manifest_entries:
                raise SystemExit(f"duplicate source manifest path: {relative}")
            manifest_entries[relative] = expected_hash
            source = (ROOT / relative).resolve()
            if not source.is_relative_to(ROOT.resolve()):
                raise SystemExit(f"source manifest path escapes checkout: {relative}")
            if not source.is_file() or digest(source) != expected_hash:
                raise SystemExit(f"source manifest mismatch: {relative}")
        actual_sources = {p.relative_to(ROOT).as_posix() for p in ROOT.rglob("*") if p.is_file()
                          and not any(part in EXCLUDES for part in p.relative_to(ROOT).parts)
                          and p.relative_to(ROOT).as_posix() not in EVIDENCE_ONLY
                          and p.suffix != ".pyc"}
        if set(manifest_entries) != actual_sources:
            raise SystemExit("source manifest does not enumerate the full source tree")
        if not manifest_entries:
            raise SystemExit("empty source manifest")
        found = {p.stem for p in root.iterdir() if p.is_file()}
        if not set(BINARIES) <= found:
            raise SystemExit(f"missing binaries: {sorted(set(BINARIES) - found)}")
        for name in ("LICENSE", "BUILD-PROVENANCE.json", "SOURCE-SHA256SUMS.txt", "DEPENDENCY-LICENSES.csv", "README.txt", "TIFF-SUPPORT.md"):
            if not (root / name).is_file():
                raise SystemExit(f"missing required file: {name}")
        if not (root / "licenses").is_dir() or not any((root / "licenses").iterdir()):
            raise SystemExit("dependency license texts were not bundled")
        checksum = args.archive.with_suffix(args.archive.suffix + ".sha256")
        if checksum.is_file():
            recorded_hash, _ = checksum.read_text(encoding="ascii").split(None, 1)
            if digest(args.archive) != recorded_hash:
                raise SystemExit("archive SHA-256 does not match its sidecar")
        print(f"PASS extracted package inventory: {root}")
        if args.run_cli:
            binary = root / ("imagejrs-cli.exe" if os.name == "nt" else "imagejrs-cli")
            job = root / "reference-job.json"
            result = subprocess.run([str(binary), "run", str(job)], capture_output=True, text=True)
            if result.returncode != 0 or result.stdout.count("9929.5") != 2:
                raise SystemExit(f"packaged CLI replay failed: {result.stdout}{result.stderr}")
            extension = root / ("imagejrs-extension-host.exe" if os.name == "nt" else "imagejrs-extension-host")
            preview = subprocess.run([str(extension), "run", str(root / "calibration-slide-16bit.tif"),
                                      "1", "1", "4", "3", str(root / "normalized-mean.json")],
                                     capture_output=True, text=True)
            if preview.returncode != 0 or "0.1515144579232471" not in preview.stdout:
                raise SystemExit(f"packaged extension preview failed: {preview.stdout}{preview.stderr}")
            print("PASS packaged batch replay and extension preview")
    finally:
        shutil.rmtree(scratch)


def main():
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="command", required=True)
    build = sub.add_parser("package")
    build.add_argument("--platform", choices=("windows", "linux", "macos"), required=True)
    build.add_argument("--arch", required=True)
    build.add_argument("--target")
    build.add_argument("--toolchain", default="stable", help="rustup toolchain used for build/metadata (default: stable)")
    build.add_argument("--binary-dir", type=Path, help="override binary directory for packaging-script tests")
    build.add_argument("--output", type=Path)
    build.set_defaults(action=package)
    check = sub.add_parser("verify")
    check.add_argument("archive", type=Path)
    check.add_argument("--run-cli", action="store_true")
    check.set_defaults(action=verify)
    args = parser.parse_args()
    if hasattr(args, "archive"):
        args.archive = args.archive.resolve()
    args.action(args)


if __name__ == "__main__":
    main()
