"""Generate original TIFF fixtures for the ImageJRS reader."""

import argparse
import struct
from pathlib import Path

from u16_tiff_fixture import ROWS


SECOND_PAGE = (
    (101, 102, 103, 104, 105),
    (206, 207, 208, 209, 210),
    (311, 312, 313, 314, 315),
    (416, 417, 418, 419, 420),
)
MULTISTRIP_ROWS = ROWS + ((19, 21, 23, 25, 27),)


def append_directory(data, rows, rows_per_strip, reverse_strips, use_defaults, byte_order):
    height, width = len(rows), len(rows[0])
    strips = [rows[start:start + rows_per_strip] for start in range(0, height, rows_per_strip)]
    strip_offsets, strip_sizes = {}, {}
    indices = range(len(strips))
    for index in reversed(indices) if reverse_strips else indices:
        samples = tuple(sample for row in strips[index] for sample in row)
        payload = struct.pack(f"{byte_order}{len(samples)}H", *samples)
        strip_offsets[index], strip_sizes[index] = len(data), len(payload)
        data.extend(payload)

    short, long = 3, 4
    fields = {
        256: (long, (width,)),
        257: (long, (height,)),
        258: (short, (16,)),
        262: (short, (1,)),
        273: (long, tuple(strip_offsets[index] for index in indices)),
        278: (long, (rows_per_strip,)),
        279: (long, tuple(strip_sizes[index] for index in indices)),
    }
    if not use_defaults:
        for tag in (259, 274, 277, 284, 339):
            fields[tag] = (short, (1,))
    else:
        del fields[278]  # TIFF default is one strip of up to 2**32 - 1 rows.

    entries = bytearray()
    for tag, (field_type, values) in sorted(fields.items()):
        code = "H" if field_type == short else "I"
        encoded = struct.pack(f"{byte_order}{len(values)}{code}", *values)
        if len(encoded) > 4:
            field = struct.pack(f"{byte_order}I", len(data))
            data.extend(encoded)
        else:
            field = encoded.ljust(4, b"\0")
        entries.extend(struct.pack(f"{byte_order}HHI", tag, field_type, len(values)) + field)

    directory = len(data)
    data.extend(struct.pack(f"{byte_order}H", len(fields)) + entries + b"\0" * 4)
    return directory, len(data) - 4


def write_tiff(path, pages, rows_per_strip, *, reverse_strips=False, use_defaults=False, byte_order="<"):
    marker = {"<": b"II", ">": b"MM"}[byte_order]
    data = bytearray(struct.pack(f"{byte_order}2sHI", marker, 42, 0))
    next_ifd_field = 4
    for page in pages:
        directory, next_field = append_directory(
            data, page, rows_per_strip, reverse_strips, use_defaults, byte_order
        )
        struct.pack_into(f"{byte_order}I", data, next_ifd_field, directory)
        next_ifd_field = next_field
    path.write_bytes(data)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--benchmark", action="store_true")
    args = parser.parse_args()
    args.directory.mkdir(parents=True, exist_ok=True)
    write_tiff(args.directory / "u16-multipage.tif", (ROWS, SECOND_PAGE), 4)
    # With three strips, both LONG arrays are out of line. Strip data is reversed
    # physically, including the shorter final strip, while logical rows are unchanged.
    write_tiff(args.directory / "u16-multistrip.tif", (MULTISTRIP_ROWS,), 2, reverse_strips=True)
    write_tiff(args.directory / "u16-defaults.tif", (ROWS,), 4, use_defaults=True)
    write_tiff(args.directory / "u16-be.tif", (ROWS,), 4, byte_order=">")
    write_tiff(
        args.directory / "u16-be-multistrip.tif", (MULTISTRIP_ROWS,), 2,
        reverse_strips=True, byte_order=">",
    )
    if args.benchmark:
        row = tuple((x * 29) % 65536 for x in range(2048))
        write_tiff(args.directory / "u16-benchmark.tif", ((row,) * 2048,), 64)


if __name__ == "__main__":
    main()
