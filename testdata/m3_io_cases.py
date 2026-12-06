"""Generate temporary large-plane inputs and small rejection controls."""

import argparse
import struct
from pathlib import Path

from generate_tiff_variants import write_tiff


DATA = Path(__file__).resolve().parent


def entries(data):
    directory, = struct.unpack_from(">I", data, 4)
    count, = struct.unpack_from(">H", data, directory)
    return {
        struct.unpack_from(">H", data, start)[0]: start
        for start in range(directory + 2, directory + 2 + 12 * count, 12)
    }


def change_entry(data, tag, field_offset, encoding, value):
    modified = bytearray(data)
    struct.pack_into(encoding, modified, entries(data)[tag] + field_offset, value)
    return modified


def add_entry(data, tag, kind, count, value, payload=b""):
    fields = {
        field_tag: data[start:start + 12] for field_tag, start in entries(data).items()
    }
    fields[tag] = struct.pack(">HHI", tag, kind, count) + value
    directory = len(data) + len(payload)
    return (
        data[:4] + struct.pack(">I", directory) + data[8:] + payload
        + struct.pack(">H", len(fields))
        + b"".join(fields[field_tag] for field_tag in sorted(fields)) + bytes(4)
    )


def generate(directory):
    directory.mkdir(parents=True, exist_ok=True)
    # Every column and adjacent row differ, so decoding in the wrong order is visible.
    rows = tuple(tuple((29 * x + 123 * (y % 2)) % 65536 for x in range(4096)) for y in range(2))
    plane = rows * 2048
    for suffix, order in (("le", "<"), ("be", ">")):
        write_tiff(
            directory / f"limit-{suffix}.tif", (plane,), 127,
            reverse_strips=True, byte_order=order,
        )
    write_tiff(
        directory / "over-pixels.tif", (plane + rows[:1],), 127,
        reverse_strips=True, byte_order=">",
    )
    axis_row = tuple((29 * x) % 65536 for x in range(32769))
    write_tiff(directory / "axis-limit.tif", ((axis_row[:-1],),), 1, byte_order=">")
    write_tiff(directory / "over-axis.tif", ((axis_row,),), 1, byte_order=">")

    single = (DATA / "u16-be.tif").read_bytes()
    multi = (DATA / "u16-be-multistrip.tif").read_bytes()
    for name, length in (("file-limit", 64 * 1024 * 1024), ("over-file", 64 * 1024 * 1024 + 1)):
        with (directory / f"{name}.tif").open("wb") as output:
            output.write(single)
            output.truncate(length)

    # Pillow supplies a genuinely compressed TIFF for the profile rejection test.
    from PIL import Image

    with Image.open(DATA / "u16-be.tif") as image:
        image.save(directory / "compression.tif", compression="tiff_lzw")

    for name, data in {
        "description": add_entry(single, 270, 2, 4, b"abc\0"),
        "calibration": add_entry(
            single, 282, 5, 1, struct.pack(">I", len(single)), struct.pack(">II", 72, 1),
        ),
        "bad-orientation-count": change_entry(single, 274, 4, ">I", 2),
        "overlapping-tables": change_entry(multi, 279, 8, ">I", 58),
        "external-table-out-of-file": change_entry(multi, 273, 8, ">I", len(multi)),
        "short-ifd": multi[:-1],
    }.items():
        (directory / f"{name}.tif").write_bytes(data)

    # BigTIFF headers in both byte orders (magic 43, eight-byte offsets).
    for marker, order in ((b"II", "<"), (b"MM", ">")):
        header = struct.pack(f"{order}2sHHHQ", marker, 43, 8, 0, 16)
        (directory / f"bigtiff-{marker.decode()}.tif").write_bytes(header + bytes(16))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    generate(parser.parse_args().directory)
