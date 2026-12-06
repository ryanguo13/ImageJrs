use std::{env, fs, path::Path};

use imagejrs_core::{measure_rect, open_tiff, ImageError, RectRoi};
use imagejrs_document::{load_session, save_session};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [adapted, stack, gel, raw, session, x0, y0, x1, y1] = &args[..] else {
        return Err(
            "expected TIFF, original stack, Gel, raw plane, session, and ROI bounds".into(),
        );
    };
    let coordinate = |value: &std::ffi::OsStr| value.to_string_lossy().parse::<u32>();
    let roi = RectRoi {
        x0: coordinate(x0)?,
        y0: coordinate(y0)?,
        x1: coordinate(x1)?,
        y1: coordinate(y1)?,
    };

    let path = Path::new(adapted);
    let plane = open_tiff(path)?;
    let raw = fs::read(raw)?;
    assert_eq!(raw.len(), plane.pixels().len() * 2);
    assert!(plane
        .pixels()
        .iter()
        .zip(raw.chunks_exact(2))
        .all(|(&value, sample)| value.to_le_bytes() == sample));
    assert_eq!(plane.physical_spacing(), None);
    let stats = measure_rect(&plane, roi)?;
    println!(
        "source,{},{},{},{},{}",
        plane.width(),
        plane.height(),
        stats.count,
        stats.sum,
        stats.mean
    );

    let session = Path::new(session);
    for (black, white) in [(3, 521), (100, 350)] {
        save_session(session, path, &plane, Some(roi), black, white)?;
        let restored = load_session(session)?;
        assert_eq!((restored.black, restored.white), (black, white));
        assert_eq!(restored.plane, plane);
        assert_eq!(restored.measurement, Some(stats));
        println!("display,{black},{white}");
    }

    let error = open_tiff(Path::new(stack)).expect_err("original stack");
    assert!(matches!(&error, ImageError::Unsupported(reason) if reason.contains("additional IFD")));
    println!("stack,{error}");
    let error = open_tiff(Path::new(gel)).expect_err("original Gel");
    assert!(matches!(error, ImageError::UnrecognizedFormat));
    println!("gel,{error}");
    Ok(())
}
