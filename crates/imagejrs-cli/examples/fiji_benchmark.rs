//! Process-level benchmark driver for the pinned Fiji comparison inputs.
use imagejrs_core::{measure_rect, open_tiff, project_u16_tiff, RectRoi};
use imagejrs_document::save_plane_tiff;
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let scenario = args.next().ok_or("missing benchmark scenario")?;
    let inputs = PathBuf::from(args.next().ok_or("missing input directory")?);
    let output = PathBuf::from(args.next().ok_or("missing output file")?);
    if args.next().is_some() {
        return Err("unexpected argument".into());
    }
    match scenario.to_str() {
        Some("projection") => {
            let source = inputs.join("projection-input.tif");
            let started = std::time::Instant::now();
            let maximum = project_u16_tiff(&source)?;
            save_plane_tiff(&output, Some(&source), &maximum, None)?;
            println!("{:.6}", started.elapsed().as_secs_f64() * 1000.0);
        }
        Some("batch") => batch(&inputs, &output)?,
        _ => return Err("expected projection or batch".into()),
    }
    Ok(())
}

fn batch(inputs: &Path, output: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut writer = BufWriter::new(File::create_new(output)?);
    writeln!(writer, "file,x,y,width,height,count,sum,mean")?;
    for index in 1..=32 {
        let name = format!("{index:02}.tif");
        let plane = open_tiff(&inputs.join("batch").join(&name))?;
        for (x, y, width, height) in [(65, 91, 32, 16), (960, 960, 128, 96)] {
            let roi = RectRoi {
                x0: x,
                y0: y,
                x1: x + width,
                y1: y + height,
            };
            let result = measure_rect(&plane, roi)?;
            writeln!(
                writer,
                "{name},{x},{y},{width},{height},{},{},{}",
                result.count, result.sum, result.mean
            )?;
        }
    }
    writer.flush()?;
    Ok(())
}
