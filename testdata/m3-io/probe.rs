use imagejrs_core::{measure_rect, open_tiff, ImageError, Plane, RectRoi};
use std::{
    env,
    io::{self, Write},
    path::Path,
    time::Instant,
};

const FIRST: [u16; 20] = [
    0, 1, 255, 256, 65535, 7, 300, 1024, 4096, 60000, 42, 5000, 16384, 32773, 50000, 65534, 257,
    8192, 49152, 12345,
];
const LAST_ROW: [u16; 5] = [19, 21, 23, 25, 27];

fn verify_small(plane: &Plane, height: u32) {
    assert_eq!((plane.width(), plane.height()), (5, height));
    let expected = if height == 5 {
        [&FIRST[..], &LAST_ROW[..]].concat()
    } else {
        FIRST.to_vec()
    };
    assert_eq!(plane.pixels(), expected);
    assert_eq!(plane.pixel(3, 2), Some(32773));
    assert_eq!(plane.pixel(5, 2), None);
    let roi = RectRoi {
        x0: 1,
        y0: 1,
        x1: 4,
        y1: 3,
    };
    let result = measure_rect(plane, roi).unwrap();
    assert_eq!(result.roi, roi);
    assert_eq!((result.count, result.sum, result.mean), (6, 59577, 9929.5));
    assert_eq!(plane.pixels(), expected);
}

fn verify_large(plane: &Plane, width: u32, height: u32) {
    assert_eq!((plane.width(), plane.height()), (width, height));
    let count = u64::from(width) * u64::from(height);
    assert_eq!(plane.pixels().len() as u64, count);
    let mut sum = 0;
    for (y, row) in plane.pixels().chunks_exact(width as usize).enumerate() {
        for (x, &actual) in row.iter().enumerate() {
            let expected = (29 * x + 123 * (y % 2)) as u16;
            assert_eq!(actual, expected, "pixel ({x},{y})");
            sum += u64::from(expected);
        }
    }
    let roi = RectRoi {
        x0: 0,
        y0: 0,
        x1: width,
        y1: height,
    };
    let result = measure_rect(plane, roi).unwrap();
    assert_eq!(result.roi, roi);
    assert_eq!(
        (result.count, result.sum, result.mean),
        (count, sum, sum as f64 / count as f64)
    );
    println!("Full ROI: {count}/{}/{}", result.sum, result.mean);
}

fn sync(line: &str) {
    println!("{line}");
    io::stdout().flush().unwrap();
    let mut signal = String::new();
    assert_ne!(io::stdin().read_line(&mut signal).unwrap(), 0);
}

fn main() {
    let args: Vec<_> = env::args_os().collect();
    let path = Path::new(&args[1]);
    let expected = args[2].to_str().unwrap();
    let reason = args.get(3).and_then(|text| text.to_str()).unwrap_or("");

    sync("ready");
    let start = Instant::now();
    let result = open_tiff(path);
    let wall_us = start.elapsed().as_secs_f64() * 1e6;
    // Retain the decoded plane until the parent samples working set and CPU time.
    sync(&format!("{wall_us:.3}"));

    match (expected, result) {
        ("small" | "multistrip" | "large" | "axis", Ok(plane)) => {
            assert_eq!(plane.physical_spacing(), None);
            match expected {
                "small" => verify_small(&plane, 4),
                "multistrip" => verify_small(&plane, 5),
                "large" => verify_large(&plane, 4096, 4096),
                "axis" => verify_large(&plane, 32768, 1),
                _ => unreachable!(),
            }
        }
        ("unsupported", Err(ImageError::Unsupported(message)))
        | ("corrupt", Err(ImageError::Corrupt(message)))
        | ("limit", Err(ImageError::ResourceLimit(message))) => {
            assert!(
                message.contains(reason),
                "expected diagnostic containing {reason:?}, got {message:?}"
            );
            println!("{expected}: {message}");
        }
        (_, Ok(_)) => panic!("expected {expected}, opened successfully"),
        (_, Err(error)) => panic!("expected {expected}, got {error}"),
    }
}
