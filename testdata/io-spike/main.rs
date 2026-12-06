use ndarray::{s, ArrayView2};
use std::{
    env,
    fs::File,
    hint::black_box,
    io::{BufReader, Cursor},
    time::Instant,
};
use tiff::{
    decoder::{Decoder, DecodingResult},
    tags::Tag,
    ColorType,
};

const FIRST: [u16; 20] = [
    0, 1, 255, 256, 65535, 7, 300, 1024, 4096, 60000, 42, 5000, 16384, 32773, 50000, 65534, 257,
    8192, 49152, 12345,
];
const MULTI: [u16; 25] = [
    0, 1, 255, 256, 65535, 7, 300, 1024, 4096, 60000, 42, 5000, 16384, 32773, 50000, 65534, 257,
    8192, 49152, 12345, 19, 21, 23, 25, 27,
];
const SECOND: [u16; 20] = [
    101, 102, 103, 104, 105, 206, 207, 208, 209, 210, 311, 312, 313, 314, 315, 416, 417, 418, 419,
    420,
];

fn samples(result: DecodingResult) -> Vec<u16> {
    match result {
        DecodingResult::U16(samples) => samples,
        other => panic!("expected U16, got {other:?}"),
    }
}

fn verify(path: &str, pages: &[&[u16]], strips: u32) {
    let mut decoder = Decoder::new(BufReader::new(File::open(path).unwrap())).unwrap();
    for (i, expected) in pages.iter().enumerate() {
        let height = expected.len() / 5;
        assert_eq!(decoder.dimensions().unwrap(), (5, height as u32));
        assert_eq!(decoder.colortype().unwrap(), ColorType::Gray(16));
        for tag in [
            Tag::ImageDescription,
            Tag::XResolution,
            Tag::YResolution,
            Tag::ResolutionUnit,
        ] {
            assert!(decoder.find_tag(tag).unwrap().is_none());
        }
        let pixels = samples(decoder.read_image().unwrap());
        let plane = ArrayView2::from_shape((height, 5), &pixels).unwrap();
        for y in 0..height {
            for x in 0..5 {
                assert_eq!(plane[(y, x)], expected[y * 5 + x]);
            }
        }
        assert_eq!(decoder.strip_count().unwrap(), strips);
        let mut chunks = Vec::new();
        for index in 0..strips {
            chunks.extend(samples(decoder.read_chunk(index).unwrap()));
        }
        assert_eq!(&chunks, expected);
        if i == 0 {
            let roi = plane.slice(s![1..3, 1..4]);
            let sum = roi.iter().copied().map(u32::from).sum::<u32>();
            assert_eq!(
                (roi.len(), sum, f64::from(sum) / roi.len() as f64),
                (6, 59577, 9929.5)
            );
        }
        let has_next = i + 1 < pages.len();
        assert_eq!(decoder.more_images(), has_next);
        if has_next {
            decoder.next_image().unwrap();
        }
        println!(
            "PASS {path}, IFD {i}, 5x{height} Gray(16), {} values, {strips} strip(s)",
            expected.len()
        );
    }
}

fn time(label: &str, repeats: u32, mut operation: impl FnMut()) {
    let mut runs = Vec::new();
    operation();
    for _ in 0..5 {
        let start = Instant::now();
        for _ in 0..repeats {
            operation();
        }
        runs.push(start.elapsed().as_secs_f64() * 1e6 / f64::from(repeats));
    }
    runs.sort_by(f64::total_cmp);
    println!(
        "{label}: median {:.3} us/op (five batches of {repeats})",
        runs[2]
    );
}

fn main() {
    let args: Vec<_> = env::args().skip(1).collect();
    verify(&args[0], &[&FIRST], 1);
    verify(&args[1], &[&FIRST, &SECOND], 1);
    verify(&args[2], &[&MULTI], 3);
    verify(&args[3], &[&FIRST], 1);
    let file = std::fs::read(&args[4]).unwrap();
    let mut decoder = Decoder::new(Cursor::new(&file)).unwrap();
    assert_eq!(decoder.dimensions().unwrap(), (2048, 2048));
    assert_eq!(decoder.strip_count().unwrap(), 32);
    let pixels = samples(decoder.read_image().unwrap());
    let view = ArrayView2::from_shape((2048, 2048), &pixels).unwrap();
    assert_eq!(samples(decoder.read_chunk(0).unwrap()), pixels[..2048 * 64]);
    time("decoder construction + full decode", 40, || {
        let mut decoder = Decoder::new(Cursor::new(black_box(&file))).unwrap();
        black_box(samples(decoder.read_image().unwrap()));
    });
    time("decoder construction + first strip", 200, || {
        let mut decoder = Decoder::new(Cursor::new(black_box(&file))).unwrap();
        black_box(samples(decoder.read_chunk(0).unwrap()));
    });
    time("Vec linear scan", 60, || {
        black_box(
            black_box(&pixels)
                .iter()
                .copied()
                .map(u64::from)
                .sum::<u64>(),
        );
    });
    time("ndarray borrowed view linear scan", 60, || {
        black_box(black_box(&view).iter().copied().map(u64::from).sum::<u64>());
    });
}
