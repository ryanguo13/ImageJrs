"""Generate or independently decode the ImageJRS M0 single-plane TIFF."""

import argparse
import struct
from pathlib import Path


ROWS = (
    (0, 1, 255, 256, 65535),
    (7, 300, 1024, 4096, 60000),
    (42, 5000, 16384, 32773, 50000),
    (65534, 257, 8192, 49152, 12345),
)
DEFAULT_PATH = Path(__file__).with_name("calibration-slide-16bit.tif")


def generate(path):
    width, height = len(ROWS[0]), len(ROWS)
    samples = tuple(sample for row in ROWS for sample in row)
    payload = struct.pack(f"<{len(samples)}H", *samples)

    # The first IFD follows the 8-byte header. The strip follows the IFD.
    ifd_offset = 8
    short, long = 3, 4
    tags = {
        256: (long, width),           # ImageWidth
        257: (long, height),          # ImageLength
        258: (short, 16),             # BitsPerSample
        259: (short, 1),              # Compression (none)
        262: (short, 1),              # PhotometricInterpretation (BlackIsZero)
        273: (long, 0),               # StripOffsets (filled below)
        274: (short, 1),              # Orientation (top-left)
        277: (short, 1),              # SamplesPerPixel
        278: (long, height),          # RowsPerStrip
        279: (long, len(payload)),    # StripByteCounts
        284: (short, 1),              # PlanarConfiguration (chunky)
        339: (short, 1),              # SampleFormat (unsigned integer)
    }
    strip_offset = ifd_offset + 2 + 12 * len(tags) + 4
    tags[273] = (long, strip_offset)

    header = struct.pack("<2sHI", b"II", 42, ifd_offset)
    ifd = struct.pack("<H", len(tags))
    for tag, (field_type, value) in sorted(tags.items()):
        # Each entry has one inline SHORT (zero padding) or LONG value.
        ifd += struct.pack("<HHII", tag, field_type, 1, value)
    ifd += struct.pack("<I", 0)  # End of IFD chain.
    path.write_bytes(header + ifd + payload)
    print(f"Generated {path} ({width} x {height}, {strip_offset + len(payload)} bytes)")


def verify(path):
    from PIL import Image, __version__ as pillow_version

    with path.open("rb") as source:
        if source.read(4) != b"II\x2a\x00":
            raise ValueError("Expected the classic little-endian TIFF signature")

    with Image.open(path) as plane:
        if (plane.format, plane.n_frames, plane.size, plane.mode) != (
            "TIFF", 1, (5, 4), "I;16"
        ):
            raise ValueError("Expected one 5 x 4 unsigned 16-bit TIFF plane")

        expected_tags = {
            258: (16,), 259: 1, 262: 1, 273: (158,), 274: 1,
            277: 1, 278: 4, 279: (40,), 284: 1, 339: (1,),
        }
        tags = {tag: plane.tag_v2.get(tag) for tag in expected_tags}
        if tags != expected_tags:
            raise ValueError(f"Unexpected TIFF layout tags: {tags}")
        if any(tag in plane.tag_v2 for tag in (270, 282, 283, 296)):
            raise ValueError("Expected no ImageDescription or resolution metadata")
        print("PASS TIFF signature, layout tags, one IFD and calibration-tag absence")

        rows = tuple(
            tuple(plane.getpixel((x, y)) for x in range(5))
            for y in range(4)
        )
        if rows != ROWS:
            raise ValueError(f"Unexpected decoded pixels: {rows}")
        print(f"PASS Pillow {pillow_version} decoded all 20 pixels at expected (x, y)")

        bounds = (1, 1, 4, 3)  # left, top, exclusive right and bottom
        roi = plane.crop(bounds)
        samples = tuple(roi.getpixel((x, y)) for y in range(roi.height)
                        for x in range(roi.width))
        count = len(samples)
        total = sum(samples)
        mean = total / count
        if (count, total, mean) != (6, 59577, 9929.5):
            raise ValueError(f"Unexpected ROI count, sum and mean: {count}, {total}, {mean}")
        print(f"PASS ROI {bounds}: values={samples}, count={count}, sum={total}, mean={mean}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("generate", "verify"))
    parser.add_argument("path", nargs="?", type=Path, default=DEFAULT_PATH)
    args = parser.parse_args()

    if args.action == "generate":
        generate(args.path)
    else:
        verify(args.path)
