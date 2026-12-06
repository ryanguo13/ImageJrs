# M5 clean-environment trial checklist

This form is for an independent human tester using a fresh Windows account or clean Windows environment. Do not mark a step passed based on CI, developer automation, or another person's run. Keep the archive and its SHA-256 with this record.

## Candidate identity

- Tester identifier (optional):
- Date and time with time zone:
- Windows version and architecture:
- Expected candidate: `target/release/imagejrs-0.1.0-windows-x86_64-rc3.zip` — `b7c19f7245bbd2872f0cdc93451bc2f01d79933994b6e5f9fab69a3d33019a05` (still record the actual trial file below).
- Archive filename and SHA-256:
- BUILD-PROVENANCE.json Git HEAD:
- Source working-tree status summarized as clean/dirty:
- Fresh account/environment description:

## Trial steps

Record Pass, Fail, or Not run, plus observed text or a problem reference.

| Step | Outcome | Observed result / issue reference |
|---|---|---|
| Extract archive without administrator privileges; launch viewer | | |
| Open bundled calibration-slide-16bit.tif; confirm 5 x 4 u16 and source pixel (3,2) = 32773 | | |
| Select rectangle [1,4) x [1,3); confirm count 6, sum 59577, mean 9929.5 | | |
| Export CSV; open it independently and confirm ROI and measurement fields | | |
| Save session, exit viewer, start a new process, restore session and confirm ROI/measurement | | |
| Run batch command in README.txt; confirm the same measurement for both fixtures | | |
| Run extension preview command; confirm normalized mean and process exit status | | |
| Close and relaunch viewer; confirm archive remains usable and no install/update behavior was implied | | |

## Issues and disposition

- Exact reproduction steps and input files (do not attach private microscopy data):
- Expected behavior:
- Actual behavior and complete error text:
- Severity / whether user data was changed or lost:
- Retest archive SHA-256 and result, if applicable:
- Tester conclusion: completed / incomplete / blocked (not a project acceptance decision):
- Project owner review and date (leave blank until reviewed):
