"""Generate the fixed projection and batch TIFFs and hash all R0 inputs."""

import argparse
import hashlib
import json
import random
import shutil
import struct
from pathlib import Path


WIDTH = HEIGHT = 2048
SEED = 20261128
ROOT = Path(__file__).resolve().parents[2]


def write_tiff(path, planes, rng):
    plane_bytes = WIDTH * HEIGHT * 2
    tags = {
        256: (4, WIDTH), 257: (4, HEIGHT), 258: (3, 16),
        259: (3, 1), 262: (3, 1), 273: (4, 0),
        274: (3, 1), 277: (3, 1), 278: (4, HEIGHT),
        279: (4, plane_bytes), 284: (3, 1), 339: (3, 1),
    }
    ifd_bytes = 2 + 12 * len(tags) + 4
    first_strip = 8 + ifd_bytes * planes
    with path.open("wb") as file:
        file.write(struct.pack("<2sHI", b"II", 42, 8))
        for index in range(planes):
            tags[273] = (4, first_strip + index * plane_bytes)
            file.write(struct.pack("<H", len(tags)))
            for tag, (field_type, value) in tags.items():
                file.write(struct.pack("<HHII", tag, field_type, 1, value))
            next_ifd = 8 + (index + 1) * ifd_bytes if index + 1 < planes else 0
            file.write(struct.pack("<I", next_ifd))
        for _ in range(planes):
            file.write(rng.randbytes(plane_bytes))


def sha256(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("samples", type=Path, help="M4 replay sample directory")
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    batch = output / "batch"
    batch.mkdir(exist_ok=True)
    reference = json.loads((ROOT / "testdata/imagej-reference/manifest.json").read_text())
    for key in ("stack", "adapted", "gel"):
        spec = reference[key]
        source = args.samples / spec["name"]
        if sha256(source) != spec["sha256"]:
            raise ValueError(f"Unexpected SHA-256: {source}")
        shutil.copyfile(source, output / source.name)
    shutil.copyfile(
        ROOT / "testdata/calibration-slide-16bit.tif",
        output / "calibration-slide-16bit.tif",
    )
    rng = random.Random(SEED)
    write_tiff(output / "projection-input.tif", 64, rng)
    for index in range(1, 33):
        write_tiff(batch / f"{index:02d}.tif", 1, rng)
    files = {
        p.relative_to(output).as_posix(): {"bytes": p.stat().st_size, "sha256": sha256(p)}
        for p in sorted(output.rglob("*.tif")) + sorted(output.glob("*.gif"))
    }
    (output / "inputs.json").write_text(json.dumps({"seed": SEED, "files": files}, indent=2) + "\n")


if __name__ == "__main__":
    main()
