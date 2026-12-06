ImageJRS internal Beta candidate

1. Extract this archive to a writable folder. No installer or administrator access is required.
2. Start imagejrs-viewer.exe on Windows. From the toolbar, use File > Open to open the
   included calibration-slide-16bit.tif.
3. Choose Rectangle and drag from the center of pixel (1,1) to the center of (3,2).
   Use Analyze > Measure or Ctrl+M. The expected count is 6, sum 59577, and mean 9929.5.
4. For the same-machine trial, open t1-head-slice065-u16.tif from the workspace's
   target/fiji-r0/inputs directory. Select a rectangle 32 pixels wide and 16 high
   from (65,91). Apply Image > Adjust > Brightness/Contrast and measure again.
   The second mean is 117.40234375. Check both rows via File > Save As in Results.
5. The main toolbar's File menu also provides Save Session and Open Session for the
   existing session workflow. The Windows evidence and trial steps are recorded in
   docs/fiji-parity-evidence.md in the source checkout.
6. For batch replay, from this directory run:
   Windows: .\imagejrs-cli.exe run .\reference-job.json
   Linux/macOS: ./imagejrs-cli run ./reference-job.json
7. For extension preview, from this directory run:
   Windows: .\imagejrs-extension-host.exe run .\calibration-slide-16bit.tif 1 1 4 3 .\normalized-mean.json
   Linux/macOS: ./imagejrs-extension-host run ./calibration-slide-16bit.tif 1 1 4 3 ./normalized-mean.json

Inspect BUILD-PROVENANCE.json and SOURCE-SHA256SUMS.txt to identify the exact source tree. They do not claim a clean commit. DEPENDENCY-LICENSES.csv records Cargo package license metadata, and licenses/ contains available upstream license/notice text. Workspace application crate entries currently marked UNDECLARED do not grant redistribution rights; do not share outside the authorized internal trial scope until the project owner resolves the application license.

This is an internal, unsigned portable candidate, not an installer or public release. See TIFF-SUPPORT.md for the exact input boundary. The included synthetic TIFF fixture is dedicated under CC0 1.0; no third-party ImageJ sample is included.
