# ImageJRS TIFF fixture inventory

| File | Fixture revision | Source | Redistribution | Size and SHA-256 |
|---|---|---|---|---|
| [calibration-slide-16bit.tif](calibration-slide-16bit.tif) | 1 | Original synthetic integer grid constructed for the ADR-001 experiment. The generator writes the TIFF directly. | Fixture data dedicated under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/). This dedication applies to the synthetic TIFF asset. | 198 bytes. `fd134a39ca58d4fd2554ab90c19032b6cc16e2d40e5d0764db22ce4669b6dc69` |
| [u16-defaults.tif](u16-defaults.tif) | 1 | Original grid, omitting tags with applicable TIFF defaults. | CC0 1.0 | 126 bytes. `9717fa6434273701a756b0b3a14ca0bc19d1a241f4cee80c15ab37025483d50c` |
| [u16-multistrip.tif](u16-multistrip.tif) | 1 | Original grid plus row `19, 21, 23, 25, 27`. Three strips are stored in reverse physical order. The last logical strip has one row. | CC0 1.0 | 232 bytes. `8933e9e99859f488acdbe6b2feb1676836a1fef5aae6f8ff34d0335e27b92c85` |
| [u16-multipage.tif](u16-multipage.tif) | 1 | Two 5 × 4 pages with distinct synthetic values in file IFD order. The first page has the original grid. The second page is specified below. | CC0 1.0 | 388 bytes. `e47dc9935a985404a60c24a259e733640e45fa5415cf2821ab24b964e5f0bfb4` |
| [u16-be.tif](u16-be.tif) | 1 | Original 5 × 4 synthetic grid as classic big-endian TIFF. One uncompressed u16 strip. | CC0 1.0 | 198 bytes. `68a1bd36002a94762da0cbba4326f841432fe32ddf9a583fa839b90e3ca18a52` |
| [u16-be-multistrip.tif](u16-be-multistrip.tif) | 1 | Big-endian encoding of the same 5 × 5 grid as `u16-multistrip.tif` with two external LONG strip tables and reverse physical strip order. | CC0 1.0 | 232 bytes. `f262ecd85cd8e4282c7f1aa7201a75674cdab1f839a3a3eab8968e44c94b34ef` |

The name comes from the ADR-001 scenario. The pixel values are hand selected and have no microscopy or third-party source. The desktop viewer opens the original, defaults and multistrip samples. The multipage sample is used for the M0 reader experiment and the formal reader's multipage rejection test.

## Encoded layout

This table describes the original sample. See the [versioned reader profile and fixture matrix](../docs/io-validation.md) for the remaining samples and acceptance results.

| Property | Fixture value |
|---|---|
| Container | Little-endian classic TIFF (`II`, magic 42), one IFD and one plane |
| Size and axes | 5 columns × 4 rows. Zero-based X increases right, Y increases down. Raster order is X-fastest and top-left orientation is explicit. |
| Samples | 16-bit unsigned integer, one grayscale sample per pixel, BlackIsZero, contiguous sample layout |
| Storage | One uncompressed strip with four rows and 40 sample bytes. Strip offset is 158. |
| Calibration and metadata | Physical resolution and ImageDescription are absent. The expected interpretation is a pixel grid with unknown physical spacing and no Z, C, or T axis. |

The generator uses classic TIFF directory and strip encoding. [LibTIFF specification index](https://libtiff.gitlab.io/libtiff/specification/index.html)

## Known pixels and ROI

| Y \\ X | 0 | 1 | 2 | 3 | 4 |
|---:|---:|---:|---:|---:|---:|
| 0 | 0 | 1 | 255 | 256 | 65535 |
| 1 | 7 | 300 | 1024 | 4096 | 60000 |
| 2 | 42 | 5000 | 16384 | 32773 | 50000 |
| 3 | 65534 | 257 | 8192 | 49152 | 12345 |

The rectangle is `[1, 4) × [1, 3)` in source pixel indices. It includes columns 1–3 of rows 1–2. The exclusive right and bottom edges are X=4 and Y=3. By hand, `(300 + 1024 + 4096 + 5000 + 16384 + 32773) / 6 = 59577 / 6 = 9929.5` in source intensity units. The expected mean is exact for this case.

The second IFD of the multipage sample has these rows in X-fastest order.

| Y | Pixels |
|---:|---|
| 0 | 101, 102, 103, 104, 105 |
| 1 | 206, 207, 208, 209, 210 |
| 2 | 311, 312, 313, 314, 315 |
| 3 | 416, 417, 418, 419, 420 |

## Reproduce from the repository root

The [generator](u16_tiff_fixture.py) uses the Python standard library. The verification command uses Pillow 12.2.0 through an isolated uv environment. Both ran with Python 3.13 on Windows. The rebuild below writes to a temporary file and checks both copies against the documented digest.

```powershell
$regeneratedFixture = New-TemporaryFile
try {
    python testdata/u16_tiff_fixture.py generate $regeneratedFixture.FullName
    if ($LASTEXITCODE -ne 0) { throw 'Fixture generation failed' }
    $expectedHash = 'fd134a39ca58d4fd2554ab90c19032b6cc16e2d40e5d0764db22ce4669b6dc69'
    $fixtureHash = (Get-FileHash testdata/calibration-slide-16bit.tif -Algorithm SHA256).Hash
    $regeneratedHash = (Get-FileHash $regeneratedFixture.FullName -Algorithm SHA256).Hash
    if ($fixtureHash -ne $expectedHash -or $regeneratedHash -ne $expectedHash) {
        throw 'Fixture hash mismatch'
    }
    Write-Output "PASS regenerated SHA-256 $fixtureHash"
} finally {
    Remove-Item -LiteralPath $regeneratedFixture.FullName
}

uv run --no-project --python 3.13 --with Pillow==12.2.0 python testdata/u16_tiff_fixture.py verify
```

The verifier checks the encoded layout and calibration-tag absence, decodes the full pixel grid at the expected coordinates, and computes count, sum, and mean from the decoded ROI.

Rebuild the five variants in a scratch directory and compare each regenerated file and checked-in copy against the recorded SHA-256. Add `--benchmark` to the generation command for the generated-only 2048 × 2048 fixture. Its samples are `(x × 29) mod 65536` at every Y. The benchmark data carries the same CC0 1.0 dedication.

```powershell
$fixtureScratch = Join-Path ([System.IO.Path]::GetTempPath()) ('imagejrs-fixtures-' + [guid]::NewGuid().ToString('N'))
python -B testdata/generate_tiff_variants.py $fixtureScratch
if ($LASTEXITCODE -ne 0) { throw 'Fixture generation failed' }
$expectedHashes = @{
    'u16-be.tif'        = '68a1bd36002a94762da0cbba4326f841432fe32ddf9a583fa839b90e3ca18a52'
    'u16-be-multistrip.tif' = 'f262ecd85cd8e4282c7f1aa7201a75674cdab1f839a3a3eab8968e44c94b34ef'
    'u16-defaults.tif'   = '9717fa6434273701a756b0b3a14ca0bc19d1a241f4cee80c15ab37025483d50c'
    'u16-multipage.tif'  = 'e47dc9935a985404a60c24a259e733640e45fa5415cf2821ab24b964e5f0bfb4'
    'u16-multistrip.tif' = '8933e9e99859f488acdbe6b2feb1676836a1fef5aae6f8ff34d0335e27b92c85'
}
foreach ($name in ($expectedHashes.Keys | Sort-Object)) {
    $originalHash = (Get-FileHash (Join-Path testdata $name) -Algorithm SHA256 -ErrorAction Stop).Hash
    $rebuiltHash = (Get-FileHash (Join-Path $fixtureScratch $name) -Algorithm SHA256 -ErrorAction Stop).Hash
    if ($originalHash -ne $expectedHashes[$name] -or $rebuiltHash -ne $expectedHashes[$name]) {
        throw "Fixture hash mismatch for $name"
    }
    Write-Output "PASS $name SHA-256 $rebuiltHash"
}
```

M3 decoder interoperability, external Rust validation and large-file reproduction commands are in the [M3 IO evidence](../docs/m3-io-evidence.md).

The Rust integration tests create and delete their rejected-input variants at runtime. The PNG fixture is deferred with PNG input. A later PNG proposal should provide a self-generated grayscale grid with known source pixels and declared bit depth, a generator, a revision, a digest, license terms and positive/negative reader tests.
