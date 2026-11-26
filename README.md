# ImageJRS

A Rust-based scientific image analysis desktop application inspired by ImageJ1 and ImageJ2.

The project is at the planning stage. The current scope, proposed architecture, phased milestones, acceptance criteria, risks, and source references are in [PROJECT_PLAN.md](PROJECT_PLAN.md). The detailed first-phase ticket backlog is in [M0_BACKLOG.md](M0_BACKLOG.md).

## Current Direction

- Preserve scientific pixel types, named N-D axes, calibration, and metadata.
- Keep the image/data and processing core independent of the desktop UI.
- Build commands usable from both the GUI and headless workflows.
- Treat ImageJ1 macro/plugin compatibility as a separately measured goal; Java `.jar` compatibility is not an MVP promise.
- Validate Rust crate candidates and file-format coverage with small spikes before committing dependencies.

## Planning Status

No application code or Rust dependencies have been added yet. M0 is the next planned phase: choose a representative target-user workflow and strict MVP subset, define a fixture-backed TIFF/OME-TIFF profile and numeric semantics, validate the data model and GUI/IO candidates, resolve persistence expectations, and establish licensed test fixtures. M0 backlog tickets are proposals; product scope questions remain open.
