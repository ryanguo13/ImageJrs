use imagejrs_core::filters_ext::{
    add_gaussian_noise, anisotropic_diffusion, apply_math_macro, apply_math_unary,
    bilateral_filter, clahe, convolve, despeckle, distance_map_edt, dog_filter, enhance_contrast,
    find_edges_sobel, find_maxima, image_calculator, kuwahara, log_filter, max_filter, mean_filter,
    min_filter, remove_nans, remove_outliers, salt_and_pepper, shadow_filter, sharpen_3x3,
    skeletonize, smooth_3x3, subtract_background, top_hat, ultimate_points, unsharp_mask,
    variance_filter, voronoi, watershed, CalcOp, FindMaximaOptions, MathUnary, ShadowDirection,
};
use imagejrs_core::{Plane, Point, RectRoi, Samples, Selection};

fn gray8(w: u32, h: u32, data: Vec<u8>) -> Plane {
    Plane::from_samples(w, h, Samples::Gray8(data)).unwrap()
}

fn gray16(w: u32, h: u32, data: Vec<u16>) -> Plane {
    Plane::from_samples(w, h, Samples::Gray16(data)).unwrap()
}

fn gray32(w: u32, h: u32, data: Vec<f32>) -> Plane {
    Plane::from_samples(w, h, Samples::Gray32(data)).unwrap()
}

fn rgba8(w: u32, h: u32, data: Vec<u8>) -> Plane {
    Plane::from_samples(w, h, Samples::Rgba8(data)).unwrap()
}

fn rgba16(w: u32, h: u32, data: Vec<u16>) -> Plane {
    Plane::from_samples(w, h, Samples::Rgba16(data)).unwrap()
}

fn as_gray8(plane: &Plane) -> &[u8] {
    match plane.samples() {
        Samples::Gray8(v) => v,
        other => panic!("expected Gray8, got {:?}", other.pixel_type()),
    }
}

fn as_gray16(plane: &Plane) -> &[u16] {
    match plane.samples() {
        Samples::Gray16(v) => v,
        other => panic!("expected Gray16, got {:?}", other.pixel_type()),
    }
}

fn as_gray32(plane: &Plane) -> &[f32] {
    match plane.samples() {
        Samples::Gray32(v) => v,
        other => panic!("expected Gray32, got {:?}", other.pixel_type()),
    }
}

fn assert_alphas_u8(orig: &[u8], out: &[u8]) {
    assert_eq!(orig.len(), out.len());
    for (i, (a, b)) in orig.chunks_exact(4).zip(out.chunks_exact(4)).enumerate() {
        assert_eq!(a[3], b[3], "alpha changed at pixel {i}");
    }
}

fn assert_alphas_u16(orig: &[u16], out: &[u16]) {
    assert_eq!(orig.len(), out.len());
    for (i, (a, b)) in orig.chunks_exact(4).zip(out.chunks_exact(4)).enumerate() {
        assert_eq!(a[3], b[3], "alpha changed at pixel {i}");
    }
}

fn draw_disk(buf: &mut [u8], w: usize, h: usize, cx: isize, cy: isize, r: isize) {
    let r2 = r * r;
    for y in 0..h {
        for x in 0..w {
            let dx = x as isize - cx;
            let dy = y as isize - cy;
            if dx * dx + dy * dy <= r2 {
                buf[y * w + x] = 255;
            }
        }
    }
}

// ============================================================================
// 1. Spatial Convolutions
// ============================================================================

#[test]
fn spatial_convolutions_and_validation() {
    // Constant plane invariance across smooth, sharpen, find_edges
    let flat = gray8(5, 5, vec![80; 25]);
    assert_eq!(as_gray8(&smooth_3x3(&flat, None).unwrap()), &[80; 25]);
    assert_eq!(as_gray8(&sharpen_3x3(&flat, None).unwrap()), &[80; 25]);
    assert_eq!(as_gray8(&find_edges_sobel(&flat, None).unwrap()), &[0; 25]);

    // 3x3 impulse response
    let mut imp = vec![0u8; 25];
    imp[2 * 5 + 2] = 90;
    let imp_plane = gray8(5, 5, imp);
    let sm = smooth_3x3(&imp_plane, None).unwrap();
    assert_eq!(as_gray8(&sm)[2 * 5 + 2], 10);
    assert_eq!(as_gray8(&sm)[5 + 1], 10);
    assert_eq!(as_gray8(&sm)[0], 0);

    let sh = sharpen_3x3(
        &gray32(5, 5, {
            let mut v = vec![0.0_f32; 25];
            v[2 * 5 + 2] = 100.0;
            v
        }),
        None,
    )
    .unwrap();
    assert!((as_gray32(&sh)[2 * 5 + 2] - 300.0).abs() < 1e-4);
    assert!((as_gray32(&sh)[2 * 5 + 1] - (-25.0)).abs() < 1e-4);

    // Sobel vertical step edge
    let mut step = vec![0.0_f32; 36];
    for y in 0..6 {
        for x in 3..6 {
            step[y * 6 + x] = 100.0;
        }
    }
    let edges = find_edges_sobel(&gray32(6, 6, step), None).unwrap();
    let ev = as_gray32(&edges);
    assert!((ev[2 * 6]).abs() < 1e-5);
    assert!((ev[2 * 6 + 2] - 400.0).abs() < 1e-3);
    assert!((ev[2 * 6 + 3] - 400.0).abs() < 1e-3);
    assert!((ev[2 * 6 + 5]).abs() < 1e-5);

    // Custom convolve validation & zero-sum normalize safety
    assert!(convolve(&flat, &[1.0; 4], 2, 2, false, None).is_err());
    assert!(convolve(&flat, &[1.0; 9], 3, 2, false, None).is_err());
    assert!(convolve(&flat, &[1.0; 8], 3, 3, false, None).is_err());
    assert!(convolve(&flat, &[f64::NAN; 9], 3, 3, false, None).is_err());
    let zero_sum = [-1.0, 0.0, 1.0];
    let zres = convolve(&flat, &zero_sum, 3, 1, true, None).unwrap();
    assert_eq!(as_gray8(&zres), &[0; 25]);

    // Selection masking & RGBA alpha preservation
    let mut rgba_data = Vec::with_capacity(5 * 5 * 4);
    for i in 0..25 {
        let v: u8 = if i == 12 { 180 } else { 20 };
        rgba_data.extend_from_slice(&[v, v.saturating_add(10), v / 2, (i * 9 + 7) as u8]);
    }
    let sel = Selection::Rectangle(RectRoi {
        x0: 1,
        y0: 1,
        x1: 4,
        y1: 4,
    });
    let r_out = smooth_3x3(&rgba8(5, 5, rgba_data.clone()), Some(&sel)).unwrap();
    let Samples::Rgba8(out_buf) = r_out.samples() else {
        panic!("expected Rgba8");
    };
    assert_alphas_u8(&rgba_data, out_buf);
    // Pixel (0, 0) outside selection is unchanged
    assert_eq!(&out_buf[0..4], &rgba_data[0..4]);
    // Center pixel (2, 2) inside selection smoothed
    assert_ne!(out_buf[12 * 4], rgba_data[12 * 4]);
}

// ============================================================================
// 2. Circular-Mask & Advanced Filters
// ============================================================================

#[test]
fn circular_rank_filters_and_nan_guards() {
    let img = gray8(
        5,
        5,
        vec![
            10, 10, 10, 10, 10, //
            10, 10, 10, 10, 10, //
            10, 10, 100, 10, 10, //
            10, 10, 10, 10, 10, //
            10, 10, 10, 10, 10, //
        ],
    );

    assert!(mean_filter(&img, 0.0, None).is_err());
    assert!(min_filter(&img, -1.0, None).is_err());
    assert!(max_filter(&img, f64::NAN, None).is_err());
    assert!(variance_filter(&img, f64::INFINITY, None).is_err());

    let mn = mean_filter(&img, 1.0, None).unwrap();
    assert_eq!(as_gray8(&mn)[12], 20);
    let lo = min_filter(&img, 1.0, None).unwrap();
    assert_eq!(as_gray8(&lo)[12], 10);
    let hi = max_filter(&img, 1.0, None).unwrap();
    assert_eq!(as_gray8(&hi)[11], 100);
    let vr = variance_filter(&img, 1.0, None).unwrap();
    assert!(as_gray8(&vr)[12] > 0);
    assert_eq!(as_gray8(&vr)[0], 0);

    // Gray32 NaN resilience
    let fimg = gray32(
        3,
        3,
        vec![10.0, 20.0, 30.0, 10.0, f32::NAN, 30.0, 10.0, 20.0, 30.0],
    );
    let fmean = mean_filter(&fimg, 1.0, None).unwrap();
    assert!(as_gray32(&fmean)[4].is_nan());
    assert!(as_gray32(&fmean)[0].is_finite());
}

#[test]
fn advanced_filters_unsharp_tophat_kuwahara_log_dog_bilateral_clahe_ad() {
    // Unsharp mask validation & sharpening
    let mut step = vec![50u8; 100];
    for y in 0..10 {
        for x in 5..10 {
            step[y * 10 + x] = 150;
        }
    }
    let step_plane = gray8(10, 10, step);
    assert!(unsharp_mask(&step_plane, 0.0, 0.5, None).is_err());
    assert!(unsharp_mask(&step_plane, 1.0, 0.05, None).is_err());
    assert!(unsharp_mask(&step_plane, 1.0, 0.95, None).is_err());
    let usm = unsharp_mask(&step_plane, 1.2, 0.6, None).unwrap();
    assert!(as_gray8(&usm)[5 * 10 + 5] > 150);
    assert!(as_gray8(&usm)[5 * 10 + 4] < 50);

    // Top-hat (white & black)
    let mut spot_bg = vec![0.0_f32; 25 * 25];
    for y in 0..25 {
        for x in 0..25 {
            spot_bg[y * 25 + x] = 10.0 + 0.5 * x as f32;
        }
    }
    spot_bg[12 * 25 + 12] += 100.0;
    let th_white = top_hat(&gray32(25, 25, spot_bg.clone()), 2.0, false, None).unwrap();
    let tw = as_gray32(&th_white);
    assert!(tw[12 * 25 + 12] > 90.0);
    assert!(tw[2 * 25 + 2].abs() < 2.5);

    let mut dark_spot = vec![200u8; 15 * 15];
    dark_spot[7 * 15 + 7] = 20;
    let th_black = top_hat(&gray8(15, 15, dark_spot), 2.0, true, None).unwrap();
    assert!(as_gray8(&th_black)[7 * 15 + 7] >= 170);
    assert_eq!(as_gray8(&th_black)[0], 0);

    // Kuwahara preserves step edge while smoothing flat noise
    assert!(kuwahara(&step_plane, 0, None).is_err());
    let mut noisy_step = vec![0.0_f32; 20 * 20];
    for y in 0..20 {
        for x in 0..20 {
            let ripple = if (x + y) % 2 == 0 { 4.0 } else { -4.0 };
            noisy_step[y * 20 + x] = if x < 10 { 30.0 } else { 200.0 } + ripple;
        }
    }
    let kuw = kuwahara(&gray32(20, 20, noisy_step), 2, None).unwrap();
    let kv = as_gray32(&kuw);
    assert!((kv[10 * 20 + 9] - 30.0).abs() < 6.0);
    assert!((kv[10 * 20 + 10] - 200.0).abs() < 6.0);

    // LoG & DoG
    let flat = gray32(15, 15, vec![42.0; 225]);
    assert!(as_gray32(&log_filter(&flat, 1.5, None).unwrap())
        .iter()
        .all(|v| v.abs() < 1e-4));
    assert!(as_gray32(&dog_filter(&flat, 1.0, 2.0, None).unwrap())
        .iter()
        .all(|v| v.abs() < 1e-4));
    let mut blob = vec![0.0_f32; 21 * 21];
    for y in 0..21 {
        for x in 0..21 {
            let dx = x as f32 - 10.0;
            let dy = y as f32 - 10.0;
            blob[y * 21 + x] = 100.0 * (-(dx * dx + dy * dy) / 8.0).exp();
        }
    }
    let blob_plane = gray32(21, 21, blob);
    let log_out = log_filter(&blob_plane, 1.5, None).unwrap();
    assert!(as_gray32(&log_out)[10 * 21 + 10] < -5.0);
    let dog_out = dog_filter(&blob_plane, 1.0, 2.5, None).unwrap();
    assert!(as_gray32(&dog_out)[10 * 21 + 10] > 10.0);

    // Bilateral filter preserves sharp edge while smoothing small interior oscillations
    assert!(bilateral_filter(&step_plane, 0.0, 10.0, None).is_err());
    assert!(bilateral_filter(&step_plane, 2.0, 0.0, None).is_err());
    let bf = bilateral_filter(&step_plane, 2.0, 15.0, None).unwrap();
    assert_eq!(as_gray8(&bf)[5 * 10 + 4], 50);
    assert_eq!(as_gray8(&bf)[5 * 10 + 5], 150);

    // CLAHE boosts contrast on low-contrast patch and keeps RGBA alpha untouched
    assert!(clahe(&step_plane, 0, 256, 3.0, None).is_err());
    assert!(clahe(&step_plane, 8, 0, 3.0, None).is_err());
    assert!(clahe(&step_plane, 8, 256, 0.5, None).is_err());
    let mut low_c = vec![0u8; 32 * 32 * 4];
    for y in 0..32 {
        for x in 0..32 {
            let idx = (y * 32 + x) * 4;
            let v = 110 + ((x + y) % 21) as u8;
            low_c[idx] = v;
            low_c[idx + 1] = v;
            low_c[idx + 2] = v;
            low_c[idx + 3] = ((x * 7 + y) & 0xFF) as u8;
        }
    }
    let clahe_out = clahe(&rgba8(32, 32, low_c.clone()), 16, 256, 3.0, None).unwrap();
    let Samples::Rgba8(cbuf) = clahe_out.samples() else {
        panic!("expected Rgba8");
    };
    assert_alphas_u8(&low_c, cbuf);
    let r_vals: Vec<u8> = cbuf.chunks_exact(4).map(|p| p[0]).collect();
    let min_r = *r_vals.iter().min().unwrap();
    let max_r = *r_vals.iter().max().unwrap();
    assert!(
        max_r - min_r > 40,
        "expected CLAHE span > 40, got {}",
        max_r - min_r
    );

    // Perona-Malik anisotropic diffusion
    assert!(anisotropic_diffusion(&step_plane, 5, 0.0, 0.2, None).is_err());
    assert!(anisotropic_diffusion(&step_plane, 5, 10.0, 0.3, None).is_err());
    assert_eq!(
        anisotropic_diffusion(&step_plane, 0, 10.0, 0.2, None).unwrap(),
        step_plane
    );
    let mut ad_in = vec![0.0_f32; 16 * 16];
    for y in 0..16 {
        for x in 0..16 {
            let ripple = if (x + y) % 2 == 0 { 3.0 } else { -3.0 };
            ad_in[y * 16 + x] = if x < 8 { 20.0 } else { 220.0 } + ripple;
        }
    }
    ad_in[0] = f32::NAN;
    let ad_out = anisotropic_diffusion(&gray32(16, 16, ad_in), 20, 15.0, 0.2, None).unwrap();
    let adv = as_gray32(&ad_out);
    assert!(adv[0].is_nan());
    assert!(adv[8 * 16 + 4].is_finite());
    assert!((adv[8 * 16 + 4] - 20.0).abs() < 1.0);
    assert!((adv[8 * 16 + 12] - 220.0).abs() < 1.0);
}

// ============================================================================
// 3. Noise & Shadows
// ============================================================================

#[test]
fn noise_despeckle_outliers_nans_and_shadows() {
    let flat32 = gray32(32, 32, vec![100.0; 1024]);
    assert!(add_gaussian_noise(&flat32, -1.0, 42, None).is_err());
    assert_eq!(add_gaussian_noise(&flat32, 0.0, 42, None).unwrap(), flat32);

    let g1 = add_gaussian_noise(&flat32, 10.0, 12345, None).unwrap();
    let g2 = add_gaussian_noise(&flat32, 10.0, 12345, None).unwrap();
    let g3 = add_gaussian_noise(&flat32, 10.0, 99999, None).unwrap();
    assert_eq!(g1, g2);
    assert_ne!(g1, g3);
    let vals = as_gray32(&g1);
    let mean = vals.iter().map(|&v| v as f64).sum::<f64>() / vals.len() as f64;
    let std =
        (vals.iter().map(|&v| (v as f64 - mean).powi(2)).sum::<f64>() / vals.len() as f64).sqrt();
    assert!((mean - 100.0).abs() < 1.5);
    assert!((std - 10.0).abs() < 1.5);

    // Salt & pepper + despeckle + remove_outliers
    let flat8 = gray8(20, 20, vec![128; 400]);
    assert!(salt_and_pepper(&flat8, 1.5, 1, None).is_err());
    let sp = salt_and_pepper(&flat8, 0.1, 77, None).unwrap();
    let spv = as_gray8(&sp);
    assert!(spv.contains(&0) && spv.contains(&255));
    let desp = despeckle(&sp, None).unwrap();
    let outlier_count = as_gray8(&desp)
        .iter()
        .filter(|&&v| v == 0 || v == 255)
        .count();
    let orig_sp_count = spv.iter().filter(|&&v| v == 0 || v == 255).count();
    assert!(outlier_count < orig_sp_count / 2);

    // remove_outliers bright vs dark
    let mut spikes = vec![100u8; 49];
    spikes[7 + 1] = 250; // bright spike
    spikes[5 * 7 + 5] = 5; // dark pit
    let spk = gray8(7, 7, spikes);
    assert!(remove_outliers(&spk, 0.0, 10.0, true, None).is_err());
    assert!(remove_outliers(&spk, 1.0, -1.0, true, None).is_err());
    let no_bright = remove_outliers(&spk, 1.0, 50.0, true, None).unwrap();
    assert_eq!(as_gray8(&no_bright)[7 + 1], 100);
    assert_eq!(as_gray8(&no_bright)[5 * 7 + 5], 5);
    let no_dark = remove_outliers(&spk, 1.0, 50.0, false, None).unwrap();
    assert_eq!(as_gray8(&no_dark)[7 + 1], 250);
    assert_eq!(as_gray8(&no_dark)[5 * 7 + 5], 100);

    // remove_nans
    let mut with_nan = vec![20.0_f32; 25];
    with_nan[12] = f32::NAN;
    with_nan[6] = f32::INFINITY;
    let pnan = gray32(5, 5, with_nan);
    assert!(remove_nans(&pnan, 0.0).is_err());
    let cleaned = remove_nans(&pnan, 1.0).unwrap();
    assert!(as_gray32(&cleaned).iter().all(|v| v.is_finite()));
    assert!((as_gray32(&cleaned)[12] - 20.0).abs() < 1e-5);

    // Shadow directions & alpha preservation
    let mut sq = vec![0u8; 9 * 9 * 4];
    for y in 0..9 {
        for x in 0..9 {
            let idx = (y * 9 + x) * 4;
            let v = if (3..=5).contains(&x) && (3..=5).contains(&y) {
                180
            } else {
                40
            };
            sq[idx] = v;
            sq[idx + 1] = v;
            sq[idx + 2] = v;
            sq[idx + 3] = 177;
        }
    }
    let sq_plane = rgba8(9, 9, sq.clone());
    let dirs = [
        ShadowDirection::North,
        ShadowDirection::Northeast,
        ShadowDirection::East,
        ShadowDirection::Southeast,
        ShadowDirection::South,
        ShadowDirection::Southwest,
        ShadowDirection::West,
        ShadowDirection::Northwest,
    ];
    let outputs: Vec<Plane> = dirs
        .iter()
        .map(|&d| shadow_filter(&sq_plane, d, None).unwrap())
        .collect();
    for out in &outputs {
        let Samples::Rgba8(b) = out.samples() else {
            panic!("expected Rgba8");
        };
        assert_alphas_u8(&sq, b);
    }
    assert_ne!(outputs[0], outputs[4]); // North != South
    assert_ne!(outputs[2], outputs[6]); // East != West
    assert_ne!(outputs[1], outputs[5]); // NE != SW
    assert_ne!(outputs[3], outputs[7]); // SE != NW
}

// ============================================================================
// 4. Contrast & Rolling Ball Background
// ============================================================================

#[test]
fn enhance_contrast_and_rolling_ball_background() {
    // Contrast enhancement
    let low = gray8(4, 2, vec![50, 75, 100, 125, 150, 75, 100, 125]);
    assert!(enhance_contrast(&low, -0.1, true, false, None).is_err());
    assert!(enhance_contrast(&low, 100.0, true, false, None).is_err());
    let stretched = enhance_contrast(&low, 0.0, true, false, None).unwrap();
    let sv = as_gray8(&stretched);
    assert_eq!(sv[0], 0);
    assert_eq!(sv[4], 255);

    let eq = enhance_contrast(&low, 0.0, false, true, None).unwrap();
    let ev = as_gray8(&eq);
    assert_eq!(*ev.iter().min().unwrap(), 0);
    assert_eq!(*ev.iter().max().unwrap(), 255);

    // Gray32 normalize to [0, 1] with NaN preserved
    let f32_low = gray32(4, 1, vec![10.0, 20.0, 30.0, f32::NAN]);
    let f32_norm = enhance_contrast(&f32_low, 0.0, true, false, None).unwrap();
    let fnv = as_gray32(&f32_norm);
    assert!((fnv[0] - 0.0).abs() < 1e-5);
    assert!((fnv[1] - 0.5).abs() < 1e-5);
    assert!((fnv[2] - 1.0).abs() < 1e-5);
    assert!(fnv[3].is_nan());

    // Rolling Ball & Sliding Paraboloid: remove slow linear ramp while keeping bright Gaussian peak
    assert!(subtract_background(&low, 0.0, false, false, false).is_err());
    let w = 64usize;
    let h = 64usize;
    let mut img = vec![0.0_f32; w * h];
    let mut ramp = vec![0.0_f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let bg = 20.0 + 0.4 * x as f32 + 0.3 * y as f32;
            let dx = x as f32 - 32.0;
            let dy = y as f32 - 32.0;
            let peak = 150.0 * (-(dx * dx + dy * dy) / (2.0 * 3.0 * 3.0)).exp();
            ramp[y * w + x] = bg;
            img[y * w + x] = bg + peak;
        }
    }
    let plane = gray32(w as u32, h as u32, img);

    for &sliding in &[false, true] {
        let sub = subtract_background(&plane, 20.0, false, false, sliding).unwrap();
        let sv = as_gray32(&sub);
        // Bright peak preserved near 150
        assert!(
            sv[32 * w + 32] > 135.0,
            "sliding={sliding}: peak dropped to {}",
            sv[32 * w + 32]
        );
        // Far corners & background ramp flattened close to 0
        for &(x, y) in &[(4, 4), (58, 5), (5, 58), (58, 58)] {
            assert!(
                sv[y * w + x].abs() < 2.0,
                "sliding={sliding}: residual at ({x},{y}) = {}",
                sv[y * w + x]
            );
        }

        // create_bg = true estimates the ramp beneath the peak
        let bg_est = subtract_background(&plane, 20.0, false, true, sliding).unwrap();
        let bv = as_gray32(&bg_est);
        assert!((bv[32 * w + 32] - ramp[32 * w + 32]).abs() < 12.0);
        assert!((bv[50 * w + 50] - ramp[50 * w + 50]).abs() < 2.0);
    }

    // Light background mode preserves dark dip on bright ramp
    let mut light_img = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let bg = 220.0 - 0.3 * x as f64;
            let dx = x as f64 - 32.0;
            let dy = y as f64 - 32.0;
            let dip = 140.0 * (-(dx * dx + dy * dy) / 18.0).exp();
            light_img[y * w + x] = (bg - dip).round().clamp(0.0, 255.0) as u8;
        }
    }
    let lsub = subtract_background(
        &gray8(w as u32, h as u32, light_img),
        20.0,
        true,
        false,
        true,
    )
    .unwrap();
    let lv = as_gray8(&lsub);
    assert!(lv[10 * w + 10] >= 250);
    assert!(lv[32 * w + 32] < 130);
}

// ============================================================================
// 5. Extended Math, Macro Parser & Image Calculator
// ============================================================================

#[test]
fn math_unary_macro_and_image_calculator() {
    // MathUnary
    let p32 = gray32(4, 1, vec![0.0, 4.0, -9.0, f32::NAN]);
    assert!(apply_math_unary(&p32, MathUnary::Gamma(0.0), None).is_err());
    assert!(apply_math_unary(
        &gray8(2, 1, vec![1, 2]),
        MathUnary::NanBackground(0.0, 1.0),
        None
    )
    .is_err());

    let rec = apply_math_unary(&p32, MathUnary::Reciprocal, None).unwrap();
    let rv = as_gray32(&rec);
    assert_eq!(rv[0], 0.0); // zero division guarded
    assert!((rv[1] - 0.25).abs() < 1e-6);
    assert!(rv[3].is_nan());

    let ab = apply_math_unary(&p32, MathUnary::Abs, None).unwrap();
    assert_eq!(as_gray32(&ab)[2], 9.0);
    assert!(as_gray32(&ab)[3].is_nan());

    let sq = apply_math_unary(&p32, MathUnary::Square, None).unwrap();
    assert_eq!(as_gray32(&sq)[1], 16.0);

    let nan_bg = apply_math_unary(&p32, MathUnary::NanBackground(1.0, 5.0), None).unwrap();
    let nbv = as_gray32(&nan_bg);
    assert!(nbv[0].is_nan());
    assert_eq!(nbv[1], 4.0);
    assert!(nbv[2].is_nan());
    assert!(nbv[3].is_nan());

    let p8 = gray8(4, 1, vec![0, 15, 100, 255]);
    assert_eq!(
        as_gray8(&apply_math_unary(&p8, MathUnary::MinClamp(50.0), None).unwrap()),
        &[50, 50, 100, 255]
    );
    assert_eq!(
        as_gray8(&apply_math_unary(&p8, MathUnary::MaxClamp(120.0), None).unwrap()),
        &[0, 15, 100, 120]
    );
    assert_eq!(
        as_gray8(&apply_math_unary(&p8, MathUnary::BitAnd(0x0F), None).unwrap()),
        &[0, 15, 4, 15]
    );
    assert_eq!(
        as_gray8(&apply_math_unary(&p8, MathUnary::BitOr(0x80), None).unwrap()),
        &[128, 143, 228, 255]
    );
    assert_eq!(
        as_gray8(&apply_math_unary(&p8, MathUnary::BitXor(0xFF), None).unwrap()),
        &[255, 240, 155, 0]
    );
    assert_eq!(
        as_gray8(&apply_math_unary(&p8, MathUnary::Set(42.0), None).unwrap()),
        &[42, 42, 42, 42]
    );
    let logged = apply_math_unary(&p8, MathUnary::Log, None).unwrap();
    assert_eq!(as_gray8(&logged)[0], 0);
    assert_eq!(as_gray8(&logged)[3], 255);
    let exped = apply_math_unary(&logged, MathUnary::Exp, None).unwrap();
    assert!((as_gray8(&exped)[2] as i32 - 100).abs() <= 1);
    let g8 = apply_math_unary(&gray8(2, 1, vec![0, 255]), MathUnary::Gamma(2.0), None).unwrap();
    assert_eq!(as_gray8(&g8), &[0, 255]);
    let sqr8 = apply_math_unary(&gray8(2, 1, vec![100, 255]), MathUnary::Sqrt, None).unwrap();
    assert_eq!(as_gray8(&sqr8), &[10, 16]);

    // Math Macro Parser
    let grid = gray8(4, 3, vec![1; 12]);
    let res = apply_math_macro(&grid, "v = x + y * 2", 0, None).unwrap();
    for y in 0..3u32 {
        for x in 0..4u32 {
            assert_eq!(as_gray8(&res)[(y * 4 + x) as usize], (x + y * 2) as u8);
        }
    }

    let fgrid = gray32(2, 2, vec![10.0; 4]);
    let f_res = apply_math_macro(
        &fgrid,
        "min(max(v, 5), 20) + pow(2, 3) - 2^3^2 * 0 + z + w + h + abs(-3) + sin(PI) + sqrt(16) + 0*d + 0*a",
        7,
        None,
    )
    .unwrap();
    // 10 + 8 - 0 + 7 + 2 + 2 + 3 + 0 + 4 = 36
    assert!((as_gray32(&f_res)[0] - 36.0).abs() < 1e-9);
    // Precedence & unary minus: -2^2 == -4
    let prec = apply_math_macro(&fgrid, "-2^2 + (v % 3) + (v / 0)", 0, None).unwrap();
    assert!((as_gray32(&prec)[0] - (-4.0 + 1.0 + 0.0)).abs() < 1e-6);

    // Macro syntax error handling
    for bad in &[
        "",
        "   ",
        "v =",
        "sin(1, 2)",
        "foo(1)",
        "(x + 1",
        "x = 1",
        "1e+",
        "x + * y",
    ] {
        assert!(
            apply_math_macro(&grid, bad, 0, None).is_err(),
            "expected err for '{bad}'"
        );
    }

    // Image Calculator
    let a = gray8(4, 1, vec![10, 20, 50, 200]);
    let b = gray8(4, 1, vec![3, 0, 100, 50]);
    assert!(image_calculator(&a, &gray8(2, 2, vec![1; 4]), CalcOp::Add, false).is_err());

    assert_eq!(
        as_gray8(&image_calculator(&a, &b, CalcOp::Add, false).unwrap()),
        &[13, 20, 150, 250]
    );
    assert_eq!(
        as_gray8(&image_calculator(&a, &b, CalcOp::Subtract, false).unwrap()),
        &[7, 20, 0, 150]
    );
    let sub_f = image_calculator(&a, &b, CalcOp::Subtract, true).unwrap();
    assert!((as_gray32(&sub_f)[2] - (-50.0)).abs() < 1e-6);
    assert_eq!(
        as_gray8(&image_calculator(&a, &b, CalcOp::Multiply, false).unwrap()),
        &[30, 0, 255, 255]
    );
    assert_eq!(
        as_gray8(&image_calculator(&a, &b, CalcOp::Divide, false).unwrap()),
        &[3, 0, 1, 4]
    ); // 10/3=3.33->3, div by 0->0, 50/100=0.5->1
    assert_eq!(
        as_gray8(&image_calculator(&a, &b, CalcOp::And, false).unwrap()),
        &[2, 0, 32, 0]
    );
    assert_eq!(
        as_gray8(&image_calculator(&a, &b, CalcOp::Or, false).unwrap()),
        &[11, 20, 118, 250]
    );
    assert_eq!(
        as_gray8(&image_calculator(&a, &b, CalcOp::Xor, false).unwrap()),
        &[9, 20, 86, 250]
    );
    assert_eq!(
        as_gray8(&image_calculator(&a, &b, CalcOp::Min, false).unwrap()),
        &[3, 0, 50, 50]
    );
    assert_eq!(
        as_gray8(&image_calculator(&a, &b, CalcOp::Max, false).unwrap()),
        &[10, 20, 100, 200]
    );
    assert_eq!(
        as_gray8(&image_calculator(&a, &b, CalcOp::Average, false).unwrap()),
        &[7, 10, 75, 125]
    );
    assert_eq!(
        as_gray8(&image_calculator(&a, &b, CalcOp::Difference, false).unwrap()),
        &[7, 20, 50, 150]
    );
    assert_eq!(
        as_gray8(&image_calculator(&a, &b, CalcOp::Copy, false).unwrap()),
        &[3, 0, 100, 50]
    );
    assert_eq!(
        as_gray8(&image_calculator(&a, &b, CalcOp::TransparentZero, false).unwrap()),
        &[3, 20, 100, 50]
    );

    // Gray16 contrast stretch & calculator check
    let g16 = gray16(2, 1, vec![1000, 2000]);
    let g16_norm = enhance_contrast(&g16, 0.0, true, false, None).unwrap();
    assert_eq!(as_gray16(&g16_norm), &[0, 65535]);

    // Alpha preserved on RGBA16 image calculator
    let ra16 = rgba16(2, 1, vec![100, 200, 300, 5000, 400, 500, 600, 9999]);
    let rb16 = rgba16(2, 1, vec![10, 20, 30, 1, 40, 50, 60, 2]);
    let rcalc = image_calculator(&ra16, &rb16, CalcOp::Add, false).unwrap();
    let Samples::Rgba16(rcbuf) = rcalc.samples() else {
        panic!("expected Rgba16");
    };
    assert_alphas_u16(&[100, 200, 300, 5000, 400, 500, 600, 9999], rcbuf);
    assert_eq!(rcbuf[0], 110);
    assert_eq!(rcbuf[4], 440);
}

// ============================================================================
// 6. Extended Binary & Find Maxima
// ============================================================================

#[test]
fn binary_edt_skeleton_watershed_voronoi_and_find_maxima() {
    // Non-binary rejection
    let non_bin = gray8(2, 2, vec![0, 128, 255, 0]);
    assert!(skeletonize(&non_bin).is_err());
    assert!(distance_map_edt(&non_bin).is_err());
    assert!(ultimate_points(&non_bin).is_err());
    assert!(watershed(&non_bin).is_err());
    assert!(voronoi(&non_bin).is_err());

    // Exact EDT: Pythagorean triple (3, 4, 5)
    let mut one_zero = vec![255u8; 36];
    one_zero[0] = 0;
    let edt = distance_map_edt(&gray8(6, 6, one_zero)).unwrap();
    let ev = as_gray32(&edt);
    assert!((ev[0] - 0.0).abs() < 1e-6);
    assert!((ev[6 + 1] - std::f32::consts::SQRT_2).abs() < 1e-5);
    assert!((ev[4 * 6 + 3] - 5.0).abs() < 1e-5);

    // Skeletonize: 15x5 horizontal bar -> 1-px thin line, 1 connected component
    let mut bar = vec![0u8; 19 * 9];
    for y in 2..7 {
        for x in 2..17 {
            bar[y * 19 + x] = 255;
        }
    }
    let skel = skeletonize(&gray8(19, 9, bar)).unwrap();
    let sv = as_gray8(&skel);
    assert!(sv.iter().all(|&v| v == 0 || v == 255));
    assert_eq!(skel.particles(None).unwrap().len(), 1);
    let skel_count = sv.iter().filter(|&&v| v == 255).count();
    assert!(
        (9..=15).contains(&skel_count),
        "unexpected skeleton count {skel_count}"
    );
    // Verify 1-px thickness in interior (no 2x2 block of foreground)
    for y in 0..8 {
        for x in 0..18 {
            let block = [
                sv[y * 19 + x],
                sv[y * 19 + x + 1],
                sv[(y + 1) * 19 + x],
                sv[(y + 1) * 19 + x + 1],
            ];
            assert!(
                !block.iter().all(|&v| v == 255),
                "found 2x2 thick block at ({x},{y})"
            );
        }
    }

    // Watershed splits two overlapping disks into 2 connected components
    let w = 40usize;
    let h = 40usize;
    let mut two_disks = vec![0u8; w * h];
    draw_disk(&mut two_disks, w, h, 14, 20, 8);
    draw_disk(&mut two_disks, w, h, 26, 20, 8);
    let merged = gray8(w as u32, h as u32, two_disks);
    assert_eq!(merged.particles(None).unwrap().len(), 1);

    let split = watershed(&merged).unwrap();
    let parts = split.particles(None).unwrap();
    assert_eq!(parts.len(), 2, "expected 2 split disks, got {parts:?}");

    // Ultimate points finds 2 centers on overlapping disks
    let uep = ultimate_points(&merged).unwrap();
    assert_eq!(uep.particles(None).unwrap().len(), 2);

    // Single disk does NOT over-segment under watershed
    let mut one_disk = vec![0u8; w * h];
    draw_disk(&mut one_disk, w, h, 20, 20, 10);
    let single = gray8(w as u32, h as u32, one_disk);
    assert_eq!(
        watershed(&single).unwrap().particles(None).unwrap().len(),
        1
    );

    // Voronoi separates two disjoint particles along exact midline
    let mut two_pts = vec![0u8; 33 * 17];
    two_pts[8 * 33 + 8] = 255;
    two_pts[8 * 33 + 24] = 255;
    let vor = voronoi(&gray8(33, 17, two_pts)).unwrap();
    let vv = as_gray8(&vor);
    for y in 0..17 {
        assert_eq!(vv[y * 33 + 16], 255, "missing midline at row {y}");
    }
    assert_eq!(
        voronoi(&single).unwrap().samples(),
        &Samples::Gray8(vec![0; w * h])
    );

    // Find Maxima prominence filtering, strict, exclude_edges, light_background, selection, NaN
    let mut peaks = vec![0.0_f32; 21 * 21];
    // Peak 1: height 200 at (5, 10)
    // Peak 2: height 150 at (15, 10)
    // Bridge along y=10 from x=5..=15 has saddle 120 at x=10 => Peak 2 prominence = 30
    for x in 5..=15 {
        let h_val = if x == 5 {
            200.0
        } else if x == 15 {
            150.0
        } else if x == 10 {
            120.0
        } else if x < 10 {
            200.0 - ((x - 5) as f32) * 15.0
        } else {
            150.0 - ((15 - x) as f32) * 5.0
        };
        peaks[10 * 21 + x] = h_val;
    }
    peaks[0] = 250.0; // Edge peak at (0, 0)
    peaks[2] = f32::NAN;

    let pk_plane = gray32(21, 21, peaks);
    let opts_low = FindMaximaOptions {
        prominence: 10.0,
        strict: false,
        exclude_edges: true,
        light_background: false,
    };
    let m2 = find_maxima(&pk_plane, None, &opts_low).unwrap();
    assert_eq!(m2, vec![[5, 10], [15, 10]]);

    let opts_high = FindMaximaOptions {
        prominence: 40.0,
        strict: false,
        exclude_edges: true,
        light_background: false,
    };
    let m1 = find_maxima(&pk_plane, None, &opts_high).unwrap();
    assert_eq!(m1, vec![[5, 10]]);

    // Include edges -> picks up (0, 0) = 250.0 first
    let m_edge = find_maxima(
        &pk_plane,
        None,
        &FindMaximaOptions {
            prominence: 40.0,
            strict: false,
            exclude_edges: false,
            light_background: false,
        },
    )
    .unwrap();
    assert_eq!(m_edge, vec![[0, 0], [5, 10]]);

    // Strict on completely flat image returns empty; non-strict returns 1 point
    let flat16 = gray16(5, 5, vec![1000; 25]);
    assert!(find_maxima(
        &flat16,
        None,
        &FindMaximaOptions {
            prominence: 0.0,
            strict: true,
            exclude_edges: false,
            light_background: false,
        },
    )
    .unwrap()
    .is_empty());
    assert_eq!(
        find_maxima(
            &flat16,
            None,
            &FindMaximaOptions {
                prominence: 0.0,
                strict: false,
                exclude_edges: false,
                light_background: false,
            },
        )
        .unwrap()
        .len(),
        1
    );

    // Light background finds dark minima
    let mut dark_well = vec![200u8; 9 * 9];
    dark_well[4 * 9 + 4] = 10;
    let mins = find_maxima(
        &gray8(9, 9, dark_well),
        None,
        &FindMaximaOptions {
            prominence: 50.0,
            strict: true,
            exclude_edges: true,
            light_background: true,
        },
    )
    .unwrap();
    assert_eq!(mins, vec![[4, 4]]);

    // Selection restricts search region
    let roi = Selection::Rectangle(RectRoi {
        x0: 11,
        y0: 0,
        x1: 21,
        y1: 21,
    });
    let m_roi: Vec<Point> = find_maxima(&pk_plane, Some(&roi), &opts_low).unwrap();
    assert_eq!(m_roi, vec![[15, 10]]);
}

#[test]
fn edge_cases_1x1_all_nan_128x128_rolling_ball_plateau_and_rgba16() {
    // 1x1 plane across spatial, advanced, contrast, background, binary, and maxima
    let one = gray8(1, 1, vec![255]);
    assert_eq!(as_gray8(&smooth_3x3(&one, None).unwrap()), &[255]);
    assert_eq!(as_gray8(&find_edges_sobel(&one, None).unwrap()), &[0]);
    assert_eq!(as_gray8(&mean_filter(&one, 2.0, None).unwrap()), &[255]);
    assert_eq!(as_gray8(&variance_filter(&one, 2.0, None).unwrap()), &[0]);
    let c1 = clahe(&one, 8, 16, 2.0, None).unwrap();
    assert_eq!((c1.width(), c1.height()), (1, 1));
    assert_eq!(
        as_gray8(&anisotropic_diffusion(&one, 3, 10.0, 0.2, None).unwrap()),
        &[255]
    );
    assert_eq!(
        as_gray8(&subtract_background(&one, 5.0, false, false, false).unwrap()),
        &[0]
    );
    assert_eq!(
        as_gray8(&subtract_background(&one, 5.0, false, false, true).unwrap()),
        &[0]
    );
    assert_eq!(as_gray8(&skeletonize(&one).unwrap()), &[255]);
    assert_eq!(as_gray32(&distance_map_edt(&one).unwrap()), &[0.0]);
    assert_eq!(as_gray8(&watershed(&one).unwrap()), &[255]);
    assert_eq!(as_gray8(&voronoi(&one).unwrap()), &[0]);
    assert_eq!(
        find_maxima(
            &one,
            None,
            &FindMaximaOptions {
                prominence: 0.0,
                strict: false,
                exclude_edges: false,
                light_background: false,
            },
        )
        .unwrap(),
        vec![[0, 0]]
    );

    // All-NaN Gray32 plane does not panic or divide by zero
    let all_nan = gray32(4, 4, vec![f32::NAN; 16]);
    assert!(as_gray32(&mean_filter(&all_nan, 1.0, None).unwrap())
        .iter()
        .all(|v| v.is_nan()));
    assert!(as_gray32(&clahe(&all_nan, 4, 16, 2.0, None).unwrap())
        .iter()
        .all(|v| v.is_nan()));
    assert!(
        as_gray32(&enhance_contrast(&all_nan, 0.0, true, false, None).unwrap())
            .iter()
            .all(|v| v.is_nan())
    );
    assert!(
        as_gray32(&subtract_background(&all_nan, 3.0, false, false, false).unwrap())
            .iter()
            .all(|v| v.is_nan())
    );
    assert!(as_gray32(&remove_nans(&all_nan, 1.0).unwrap())
        .iter()
        .all(|v| v.is_nan()));
    assert!(find_maxima(
        &all_nan,
        None,
        &FindMaximaOptions {
            prominence: 0.0,
            strict: false,
            exclude_edges: false,
            light_background: false,
        },
    )
    .unwrap()
    .is_empty());

    // 128x128 Rolling Ball downsampled path (sf = 2) removes ramp and keeps bright Gaussian peak
    let w = 128usize;
    let h = 128usize;
    let mut img128 = vec![0.0_f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let bg = 20.0 + 0.35 * x as f32 + 0.25 * y as f32;
            let dx = x as f32 - 64.0;
            let dy = y as f32 - 64.0;
            let peak = 160.0 * (-(dx * dx + dy * dy) / (2.0 * 4.0 * 4.0)).exp();
            img128[y * w + x] = bg + peak;
        }
    }
    let rb128 = subtract_background(
        &gray32(w as u32, h as u32, img128),
        25.0,
        false,
        false,
        false,
    )
    .unwrap();
    let rv128 = as_gray32(&rb128);
    assert!(rv128[64 * w + 64] > 140.0);
    assert!(rv128[10 * w + 10].abs() < 2.5);
    assert!(rv128[115 * w + 115].abs() < 2.5);

    // Multi-pixel flat plateau peak resolves to center point in find_maxima
    let mut plateau = vec![10.0_f32; 7 * 7];
    for y in 2..=4 {
        for x in 2..=4 {
            plateau[y * 7 + x] = 200.0;
        }
    }
    let pm = find_maxima(
        &gray32(7, 7, plateau),
        None,
        &FindMaximaOptions {
            prominence: 5.0,
            strict: true,
            exclude_edges: true,
            light_background: false,
        },
    )
    .unwrap();
    assert_eq!(pm, vec![[3, 3]]);

    // Rgba16 alpha untouched across noise, math macro, and RGB preserved
    let raw16 = vec![1000u16, 2000, 3000, 4242, 5000, 6000, 7000, 8181];
    let p16 = rgba16(2, 1, raw16.clone());
    let m16 = apply_math_macro(&p16, "v = v + x * 100", 0, None).unwrap();
    let Samples::Rgba16(m16v) = m16.samples() else {
        panic!("expected Rgba16");
    };
    assert_alphas_u16(&raw16, m16v);
    assert_eq!(m16v[0], 1000);
    assert_eq!(m16v[4], 5100);
    let n16 = add_gaussian_noise(&p16, 50.0, 123, None).unwrap();
    let Samples::Rgba16(n16v) = n16.samples() else {
        panic!("expected Rgba16");
    };
    assert_alphas_u16(&raw16, n16v);
}
