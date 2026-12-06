# Image formats in the Windows review build

The desktop reader accepts regular TIFF directories with top-left orientation and 8-bit or unsigned 16-bit grayscale, 32-bit floating-point grayscale, or 8-bit RGB samples. The Windows trial covers the original 129-plane T1 stack and a separate ImageJ C/Z/T fixture. ImageJ descriptions supply channel-fastest dimensions, Z spacing and a unit when present. TIFF resolution tags can supply XY spacing. The desktop probes source samples and applies display controls independently.

PNG, JPEG and BMP are also available as desktop inputs. GIF opens its first frame. File > Save As writes the current plane as TIFF or as PNG for supported integer or RGB samples. The Windows round trip checks TIFF pixels and spatial calibration, and PNG pixels. Desktop limits include 32,768 pixels per axis, 16,777,216 pixels per plane, 4,096 TIFF planes and a 768 MiB decoded TIFF budget.

The legacy viewer and batch replay retain the earlier single-plane u16 contract in docs/io-validation.md. OME and vendor formats, additional compression and TIFF layouts, and preservation of ancillary metadata require their own verification. The included 5 x 4 synthetic fixture is CC0 1.0. The T1 and Gel comparison inputs are available in the local review workspace.
