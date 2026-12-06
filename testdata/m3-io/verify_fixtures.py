"""Compare TIFF metadata and pixels using Pillow and tifffile."""

import struct
from pathlib import Path

import numpy as np
import tifffile
from PIL import Image, __version__ as pillow_version


DATA = Path(__file__).resolve().parents[1]
FIRST = [
    [0, 1, 255, 256, 65535],
    [7, 300, 1024, 4096, 60000],
    [42, 5000, 16384, 32773, 50000],
    [65534, 257, 8192, 49152, 12345],
]
MULTI = FIRST + [[19, 21, 23, 25, 27]]
METADATA_TAGS = {270, 282, 283, 296}


def verify(name, gold, order, offsets, counts):
    path = DATA / name
    width, height = 5, len(gold)
    marker = b"MM" if order == ">" else b"II"
    encoded = path.read_bytes()
    assert encoded[:4] == struct.pack(f"{order}2sH", marker, 42)
    if len(offsets) > 1:
        directory, = struct.unpack_from(f"{order}I", encoded, 4)
        field_count, = struct.unpack_from(f"{order}H", encoded, directory)
        entries = {
            tag: (kind, count, value)
            for tag, kind, count, value in struct.iter_unpack(
                f"{order}HHII", encoded[directory + 2:directory + 2 + 12 * field_count]
            )
        }
        assert entries[273] == (4, 3, 58)
        assert entries[279] == (4, 3, 70)

    with Image.open(path) as image:
        assert (image.format, image.n_frames, image.size) == ("TIFF", 1, (width, height))
        assert image.mode == ("I;16B" if order == ">" else "I;16")
        assert image.tag_v2[273] == offsets and image.tag_v2[279] == counts
        assert METADATA_TAGS.isdisjoint(image.tag_v2)
        pillow_pixels = np.array(image)

    with tifffile.TiffFile(path) as source:
        assert source.byteorder == order and not source.is_bigtiff
        assert len(source.pages) == 1
        page = source.pages[0]
        assert page.shape == (height, width)
        assert page.bitspersample == 16 and page.samplesperpixel == 1
        assert page.compression == 1 and page.photometric == 1
        assert page.dataoffsets == offsets and page.databytecounts == counts
        assert all(tag not in page.tags for tag in METADATA_TAGS)
        tiff_pixels = page.asarray()

    for pixels in (pillow_pixels, tiff_pixels):
        assert pixels.dtype.kind == "u" and pixels.itemsize == 2
        assert pixels.tolist() == gold
        roi = pixels[1:3, 1:4]
        assert (roi.size, int(roi.sum()), float(roi.mean())) == (6, 59577, 9929.5)
    print(f"PASS {name}: {width}x{height}, all pixels, strips {offsets}/{counts}, ROI 6/59577/9929.5")


if __name__ == "__main__":
    print(f"Pillow {pillow_version}, tifffile {tifffile.__version__}, NumPy {np.__version__}")
    verify("calibration-slide-16bit.tif", FIRST, "<", (158,), (40,))
    verify("u16-be.tif", FIRST, ">", (8,), (40,))
    verify("u16-multistrip.tif", MULTI, "<", (38, 18, 8), (20, 20, 10))
    verify("u16-be-multistrip.tif", MULTI, ">", (38, 18, 8), (20, 20, 10))
