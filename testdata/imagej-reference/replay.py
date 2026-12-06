"""Replay the M4-03 reference on Windows with Python 3 and Rust Windows GNU."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
from tempfile import TemporaryDirectory
from zipfile import ZipFile


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
MANIFEST = json.loads((HERE / "manifest.json").read_text(encoding="utf-8"))
TOOLCHAIN = "+stable-x86_64-pc-windows-gnu"


def check(actual, expected, label):
    if actual != expected:
        raise ValueError(f"{label}: expected {expected!r}, got {actual!r}")


def verify(path, spec):
    check(path.stat().st_size, spec["bytes"], f"{path.name} bytes")
    check(hashlib.sha256(path.read_bytes()).hexdigest(), spec["sha256"], path.name)
    return path


def publish(path, spec, produce):
    if not path.exists():
        with TemporaryDirectory(prefix=".imagejrs-m4-", dir=path.parent) as temp:
            staged = Path(temp) / path.name
            produce(staged)
            verify(staged, spec)
            try:
                staged.rename(path)  # Windows rename preserves existing targets.
            except FileExistsError:
                pass
    return verify(path, spec)


def download(directory, spec, proxy):
    def fetch(path):
        route = ["--proxy", proxy] if proxy else []
        subprocess.run(
            ["curl.exe", *route, "--fail", "--location", "--silent", "--show-error",
             "--connect-timeout", "10", "--max-time", "90", "--retry", "2",
             "--retry-max-time", "120", "--output", path, spec["url"]],
            check=True,
        )

    return publish(directory / spec["name"], spec, fetch)


def make_tiff(raw, width, height):
    check(len(raw), width * height * 2, "raw plane length")
    # Classic TIFF, one IFD, one strip, BlackIsZero, default unsigned samples.
    short, long = 3, 4
    fields = [
        (256, long, width), (257, long, height), (258, short, 16),
        (259, short, 1), (262, short, 1), (273, long, 0),
        (277, short, 1), (278, long, height), (279, long, len(raw)),
    ]
    strip_offset = 8 + 2 + len(fields) * 12 + 4
    fields[5] = (273, long, strip_offset)
    entries = b"".join(struct.pack("<HHII", tag, kind, 1, value)
                       for tag, kind, value in fields)
    return b"II" + struct.pack("<HIH", 42, 8, len(fields)) + entries + bytes(4) + raw


def reference(imagej, image, spec, slice_number, raw_path, roi):
    x0, y0, x1, y1 = (roi[axis] for axis in ("x0", "y0", "x1", "y1"))
    rectangle = f"{x0},{y0},{x1 - x0},{y1 - y0}"
    output = subprocess.check_output(
        [imagej / "jre/bin/jjs.exe", "-Djava.awt.headless=true", "-cp", imagej / "ij.jar",
         HERE / "reference.js", "--", HERE / "roi.ijm", image, str(slice_number),
         raw_path, rectangle],
        text=True, timeout=60,
    )
    print(output, end="", flush=True)
    header, *rows = output.splitlines()
    metadata = json.loads(header)
    check(metadata["version"], MANIFEST["runtime"]["version"], "ImageJ1 full version")
    check([metadata[key] for key in ("width", "height", "slices", "bitDepth")],
          spec["shape"], image.name)
    check(metadata["densityCalibrated"], False, f"{image.name} original intensity calibration")
    return metadata, {row[0]: [float(value) for value in row[1:]]
                      for row in (line.split(",") for line in rows)}


def probe(scratch, adapted, stack, gel, raw, roi):
    project = scratch / "probe"
    project.mkdir()
    shutil.copyfile(HERE / "probe.rs", project / "probe.rs")
    shutil.copyfile(ROOT / "Cargo.lock", project / "Cargo.lock")
    manifest = project / "Cargo.toml"
    dependencies = "\n".join(
        f"imagejrs-{name} = {{ path = {json.dumps((ROOT / 'crates' / f'imagejrs-{name}').as_posix())} }}"
        for name in ("core", "document")
    )
    manifest.write_text(
        '[package]\nname = "m4-imagej-probe"\nversion = "0.1.0"\nedition = "2021"\n'
        '[[bin]]\nname = "m4-imagej-probe"\npath = "probe.rs"\n'
        f"[dependencies]\n{dependencies}\n[workspace]\n",
        encoding="utf-8",
    )
    env = os.environ.copy()
    ucrt = Path(env["TEMP"]) / "imagejrs-gui-m0-20261126/ucrt64/bin"
    if ucrt.is_dir():
        env["PATH"] = str(ucrt) + os.pathsep + env["PATH"]
    output = subprocess.check_output(
        ["cargo", TOOLCHAIN, "run", "--quiet", "--offline", "--manifest-path", manifest,
         "--target-dir", project / "target", "--", adapted, stack, gel, raw,
         scratch / "session.json", *(str(roi[key]) for key in ("x0", "y0", "x1", "y1"))],
        env=env, text=True, timeout=180,
    )
    print(output, end="", flush=True)
    return output.splitlines()


def replay_cli(cli, scratch, adapted, stack, gel, roi, stats, shape):
    job = scratch / "job.json"
    inputs = [stack, gel, adapted]
    job.write_text(json.dumps({
        "version": 1,
        "command": {"type": "measure_rect", "roi": roi},
        "inputs": [{"path": str(path)} for path in inputs],
    }), encoding="utf-8")
    run = subprocess.run([cli, "run", job], capture_output=True, encoding="utf-8", timeout=60)
    print(run.stdout, end="", flush=True)
    check(run.returncode, 1, "mixed CLI exit status")
    check(run.stderr, "", "mixed CLI stderr")
    report = json.loads(run.stdout)
    check(report["version"], 1, "CLI report version")
    results = report["results"]
    check([(row["index"], row["path"], row["status"]) for row in results],
          [(0, str(stack), "error"), (1, str(gel), "error"), (2, str(adapted), "ok")],
          "ordered CLI results")
    check([row["diagnostic"]["code"] for row in results[:2]],
          ["unsupported_tiff", "unrecognized_format"], "CLI diagnostic codes")
    check(["additional IFD" in results[0]["diagnostic"]["message"],
           "Unrecognized TIFF signature" in results[1]["diagnostic"]["message"]],
          [True, True], "CLI rejection diagnostics")
    check(results[2]["measurement"],
          dict(roi=roi, width=shape[0], height=shape[1],
               count=stats[0], sum=stats[1], mean=stats[2]),
          "CLI measurement")


def replay(args, scratch):
    runtime = MANIFEST["runtime"]
    archive = args.runtime_zip.resolve() if args.runtime_zip else download(scratch, runtime, args.proxy)
    verify(archive, runtime)
    with ZipFile(archive) as package:
        package.extractall(scratch)
    imagej = scratch / "ImageJ"
    check(hashlib.sha256((imagej / "ij.jar").read_bytes()).hexdigest(),
          runtime["jar_sha256"], "ij.jar SHA-256")

    directory = args.samples.resolve()
    directory.mkdir(parents=True, exist_ok=True)
    stack_zip = download(directory, MANIFEST["stack_zip"], args.proxy)
    stack_spec = MANIFEST["stack"]
    with ZipFile(stack_zip) as package:
        stack = publish(directory / stack_spec["name"], stack_spec,
                        lambda staged: staged.write_bytes(package.read(stack_spec["name"])))
    gel_spec = MANIFEST["gel"]
    gel = download(directory, gel_spec, args.proxy)
    raw_path = scratch / "slice.u16le"
    roi = MANIFEST["roi"]
    metadata, t1_rows = reference(imagej, stack, stack_spec, stack_spec["slice"], raw_path, roi)
    check(metadata["spatialUnit"], "mm", "T1 spatial unit")
    check(metadata["pixelDepth"], 1.5, "T1 spacing across slices")
    stats = MANIFEST["t1_stats"]
    check(t1_rows, {
        "source": [*stats, stats[2], 3, 521],
        "display": [*stats, stats[2], 100, 350],
        "calibrated": [*stats, MANIFEST["t1_intensity_control_mean"], 300, 800],
    }, "ImageJ1 T1 statistics")
    _, gel_rows = reference(imagej, gel, gel_spec, 1, "-", roi)
    gel_stats = MANIFEST["gel_stats"]
    check(gel_rows, {"source": [*gel_stats, gel_stats[2], 0, 255]}, "ImageJ1 Gel statistics")

    raw = raw_path.read_bytes()
    adapted_spec = MANIFEST["adapted"]
    check(hashlib.sha256(raw).hexdigest(), adapted_spec["raw_u16le_sha256"], "T1 raw plane hash")
    width, height = stack_spec["shape"][:2]
    encoded = make_tiff(raw, width, height)
    adapted = publish(directory / adapted_spec["name"], adapted_spec,
                      lambda staged: staged.write_bytes(encoded))
    rows = probe(scratch, adapted, stack, gel, raw_path, roi)
    check(rows, [
        f"source,{width},{height},{stats[0]},{stats[1]},{stats[2]}",
        "display,3,521",
        "display,100,350",
        "stack,Unsupported TIFF: multipage TIFF (additional IFD)",
        "gel,Unrecognized TIFF signature",
    ], "ImageJRS API replay")

    if args.cli:
        replay_cli(args.cli.resolve(), scratch, adapted, stack, gel, roi, stats, (width, height))
    print(f"Verified M4-03 samples in {directory}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--samples", type=Path, required=True, help="persistent sample directory")
    parser.add_argument("--proxy", help="optional download proxy URL")
    parser.add_argument("--runtime-zip", type=Path, help="reuse the verified official ZIP")
    parser.add_argument("--cli", type=Path, help="also replay the job with this ImageJRS CLI")
    args = parser.parse_args()
    with TemporaryDirectory(prefix="imagejrs-m4-replay-") as temp:
        replay(args, Path(temp))


if __name__ == "__main__":
    main()
