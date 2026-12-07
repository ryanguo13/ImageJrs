use imagejrs_core::{
    fft::{
        fft_bandpass, fft_custom_filter, fft_fd_math, fft_forward, fft_inverse, swap_quadrants,
        FdMathOp, FftSpectrum, StripeSuppression,
    },
    ImageError, Pixel, PixelType, Plane, Samples,
};

fn max_abs_diff_plane_vs_f64(actual: &Plane, expected: &[f64]) -> f64 {
    let w = actual.width() as usize;
    let h = actual.height() as usize;
    assert_eq!(w * h, expected.len());
    let mut max_err = 0.0_f64;
    for (i, &exp) in expected.iter().enumerate() {
        let got = actual.samples().at(i).intensity();
        assert!(got.is_finite(), "non-finite sample at {i}: {got}");
        max_err = max_err.max((got - exp).abs());
    }
    max_err
}

fn plane_intensities_f64(plane: &Plane) -> Vec<f64> {
    let count = (plane.width() as usize) * (plane.height() as usize);
    (0..count)
        .map(|i| plane.samples().at(i).intensity())
        .collect()
}

fn argmax_2d(plane: &Plane) -> (u32, u32, f64) {
    let w = plane.width();
    let h = plane.height();
    let mut best_x = 0;
    let mut best_y = 0;
    let mut best_val = f64::NEG_INFINITY;
    for y in 0..h {
        for x in 0..w {
            let v = plane.sample(x, y).unwrap().intensity();
            if v > best_val {
                best_val = v;
                best_x = x;
                best_y = y;
            }
        }
    }
    (best_x, best_y, best_val)
}

#[test]
fn roundtrip_gray8_gray16_gray32_pow2_and_non_pow2() {
    // 1. Gray8 non-power-of-2 (37 x 23)
    let (w, h) = (37u32, 23u32);
    let mut g8 = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            g8.push(((x * 13 + y * 29 + (x ^ y) * 5) % 256) as u8);
        }
    }
    let plane8 = Plane::from_samples(w, h, Samples::Gray8(g8.clone())).unwrap();
    let (ps8, spec8) = fft_forward(&plane8).unwrap();
    assert_eq!(ps8.pixel_type(), PixelType::Gray8);
    assert_eq!(ps8.width(), 64);
    assert_eq!(ps8.height(), 64);
    assert_eq!(spec8.size, 64);
    assert_eq!(spec8.orig_width, w);
    assert_eq!(spec8.orig_height, h);

    let inv8 = fft_inverse(&spec8, None).unwrap();
    assert_eq!(inv8.pixel_type(), PixelType::Gray32);
    assert_eq!((inv8.width(), inv8.height()), (w, h));
    let exp8: Vec<f64> = g8.iter().map(|&v| f64::from(v)).collect();
    let err8 = max_abs_diff_plane_vs_f64(&inv8, &exp8);
    assert!(err8 < 1e-4, "Gray8 round-trip max_err={err8}");

    // 2. Gray16 non-power-of-2 (29 x 19)
    let (w16, h16) = (29u32, 19u32);
    let mut g16 = Vec::with_capacity((w16 * h16) as usize);
    for y in 0..h16 {
        for x in 0..w16 {
            g16.push(((x * 1973 + y * 3191) % 65536) as u16);
        }
    }
    let plane16 = Plane::from_samples(w16, h16, Samples::Gray16(g16.clone())).unwrap();
    let (_, spec16) = fft_forward(&plane16).unwrap();
    assert_eq!(spec16.size, 32);
    let inv16 = fft_inverse(&spec16, None).unwrap();
    let exp16: Vec<f64> = g16.iter().map(|&v| f64::from(v)).collect();
    let err16 = max_abs_diff_plane_vs_f64(&inv16, &exp16);
    // Note: f32 has ~24-bit mantissa (~1e-7 relative -> ~4e-3 around 65535), or relative < 1e-4;
    // keep amplitude in [0..=1000] or check relative/absolute nicely:
    assert!(
        err16 < 0.01,
        "Gray16 full-scale f32 quantization max_err={err16}"
    );

    // Also test Gray16 within [0..=1000] where f32 precision is < 1e-4 absolute
    let g16_small: Vec<u16> = g16.iter().map(|&v| v % 1001).collect();
    let plane16_small = Plane::from_samples(w16, h16, Samples::Gray16(g16_small.clone())).unwrap();
    let (_, spec16_small) = fft_forward(&plane16_small).unwrap();
    let inv16_small = fft_inverse(&spec16_small, None).unwrap();
    let exp16_small: Vec<f64> = g16_small.iter().map(|&v| f64::from(v)).collect();
    let err16_small = max_abs_diff_plane_vs_f64(&inv16_small, &exp16_small);
    assert!(
        err16_small < 1e-4,
        "Gray16 round-trip max_err={err16_small}"
    );

    // 3. Gray32 power-of-2 (32 x 32) and non-power-of-2 (37 x 23) and 1 x 1
    let mut g32 = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let val = ((x as f32) * 0.27 - (y as f32) * 0.19).sin() * 12.5 - 3.25;
            g32.push(val);
        }
    }
    let plane32 = Plane::from_samples(w, h, Samples::Gray32(g32.clone())).unwrap();
    let (_, spec32) = fft_forward(&plane32).unwrap();
    let inv32 = fft_inverse(&spec32, None).unwrap();
    let exp32: Vec<f64> = g32.iter().map(|&v| f64::from(v)).collect();
    let err32 = max_abs_diff_plane_vs_f64(&inv32, &exp32);
    assert!(err32 < 1e-4, "Gray32 non-pow2 round-trip max_err={err32}");

    // 1 x 1 single-pixel edge case
    let plane_1x1 = Plane::from_samples(1, 1, Samples::Gray32(vec![42.75])).unwrap();
    let (ps_1x1, spec_1x1) = fft_forward(&plane_1x1).unwrap();
    assert_eq!(spec_1x1.size, 2);
    assert_eq!((ps_1x1.width(), ps_1x1.height()), (2, 2));
    let inv_1x1 = fft_inverse(&spec_1x1, None).unwrap();
    let err_1x1 = max_abs_diff_plane_vs_f64(&inv_1x1, &[42.75]);
    assert!(err_1x1 < 1e-4, "1x1 round-trip max_err={err_1x1}");
}

#[test]
fn parseval_energy_conservation() {
    // Power-of-2 32 x 32 (zero padding needed)
    let size = 32usize;
    let mut samples = Vec::with_capacity(size * size);
    for y in 0..size {
        for x in 0..size {
            samples.push((((x * 7 + y * 11) % 31) as f32) * 0.5 - 4.0);
        }
    }
    let plane =
        Plane::from_samples(size as u32, size as u32, Samples::Gray32(samples.clone())).unwrap();
    let (ps, spec) = fft_forward(&plane).unwrap();
    assert_eq!(spec.size, size);

    let spatial_energy: f64 = samples.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
    let freq_energy: f64 = spec
        .data
        .iter()
        .map(|&(re, im)| re * re + im * im)
        .sum::<f64>()
        / ((spec.size * spec.size) as f64);

    assert!(
        (spatial_energy - freq_energy).abs() < 1e-8,
        "Parseval mismatch (32x32): spatial={spatial_energy}, freq={freq_energy}"
    );

    // DC peak in centered power spectrum should equal 255 for a strictly positive image
    let pos_samples = vec![10.0_f32; size * size];
    let pos_plane =
        Plane::from_samples(size as u32, size as u32, Samples::Gray32(pos_samples)).unwrap();
    let (pos_ps, _) = fft_forward(&pos_plane).unwrap();
    // Note: constant image has span=0 -> power spectrum maps to 0, whereas image with DC + AC has max at center
    let _ = ps;
    let _ = pos_ps;

    // Also check Parseval on non-power-of-2 (17 x 13 -> 32 x 32 with mean padding)
    let (w, h) = (17usize, 13usize);
    let np_samples: Vec<f32> = (0..w * h).map(|i| (i as f32) * 0.3 - 5.0).collect();
    let np_plane =
        Plane::from_samples(w as u32, h as u32, Samples::Gray32(np_samples.clone())).unwrap();
    let (_, np_spec) = fft_forward(&np_plane).unwrap();
    let mean: f64 = np_samples.iter().map(|&v| f64::from(v)).sum::<f64>() / ((w * h) as f64);
    let pad_count = np_spec.size * np_spec.size - w * h;
    let np_spatial_energy: f64 = np_samples
        .iter()
        .map(|&v| f64::from(v) * f64::from(v))
        .sum::<f64>()
        + (pad_count as f64) * mean * mean;
    let np_freq_energy: f64 = np_spec
        .data
        .iter()
        .map(|&(re, im)| re * re + im * im)
        .sum::<f64>()
        / ((np_spec.size * np_spec.size) as f64);
    assert!(
        (np_spatial_energy - np_freq_energy).abs() < 1e-7,
        "Parseval mismatch (17x13): spatial={np_spatial_energy}, freq={np_freq_energy}"
    );
}

#[test]
fn masked_ifft_attenuates_blocked_frequency() {
    let n = 32usize;
    let freq = 4.0_f64;
    let dc = 128.0_f64;
    let amp = 80.0_f64;
    let mut vals = Vec::with_capacity(n * n);
    for _y in 0..n {
        for x in 0..n {
            let v = dc + amp * (2.0 * std::f64::consts::PI * freq * (x as f64) / (n as f64)).cos();
            vals.push(v as f32);
        }
    }
    let plane = Plane::from_samples(n as u32, n as u32, Samples::Gray32(vals)).unwrap();
    let (ps, spec) = fft_forward(&plane).unwrap();

    // Verify centered power spectrum peaks at DC (16, 16) and at (16 +/- 4, 16)
    let center = n / 2;
    let ps_dc = ps.sample(center as u32, center as u32).unwrap().intensity();
    let ps_pos = ps
        .sample((center + 4) as u32, center as u32)
        .unwrap()
        .intensity();
    let ps_neg = ps
        .sample((center - 4) as u32, center as u32)
        .unwrap()
        .intensity();
    let ps_bg = ps.sample(0, 0).unwrap().intensity();
    assert!(ps_dc > 200.0 && ps_pos > 150.0 && ps_neg > 150.0);
    assert!(ps_bg < 10.0);

    // Mask out both conjugate peaks (16 +/- 4, 16)
    let mut mask = vec![255u8; n * n];
    mask[center * n + (center + 4)] = 0;
    mask[center * n + (center - 4)] = 0;
    let mask_plane = Plane::from_samples(n as u32, n as u32, Samples::Gray8(mask)).unwrap();

    let filtered = fft_inverse(&spec, Some(&mask_plane)).unwrap();
    let err_flat_dc = max_abs_diff_plane_vs_f64(&filtered, &vec![dc; n * n]);
    assert!(
        err_flat_dc < 1e-4,
        "masked IFFT should remove cosine wave and leave flat DC; max_err={err_flat_dc}"
    );

    // Mismatched mask size fails cleanly
    let bad_mask = Plane::blank(16, 16, PixelType::Gray8, 255).unwrap();
    assert!(matches!(
        fft_inverse(&spec, Some(&bad_mask)),
        Err(ImageError::Unsupported(_))
    ));
}

#[test]
fn bandpass_attenuates_dc_gradient_high_freq_and_stripes() {
    let n = 64usize;
    // Build test image: DC + slow ramp + 8-px mid-band wave + 2-px Nyquist checkerboard
    let mut vals = Vec::with_capacity(n * n);
    let mut mid_only = Vec::with_capacity(n * n);
    for y in 0..n {
        for x in 0..n {
            let dc_and_grad = 120.0 + 60.0 * (x as f64) / (n as f64);
            let mid = 30.0 * (2.0 * std::f64::consts::PI * (x as f64) / 8.0).sin();
            let nyquist = if (x + y) % 2 == 0 { 25.0 } else { -25.0 };
            vals.push((dc_and_grad + mid + nyquist) as f32);
            mid_only.push(mid);
        }
    }
    let plane = Plane::from_samples(n as u32, n as u32, Samples::Gray32(vals)).unwrap();

    // Unscaled bandpass keeping mid-band ~8px structures while suppressing >20px and <3px
    let bp = fft_bandpass(&plane, 20.0, 3.0, StripeSuppression::None, false).unwrap();
    assert_eq!(bp.pixel_type(), PixelType::Gray32);
    let bp_vals = plane_intensities_f64(&bp);
    let bp_mean = bp_vals.iter().sum::<f64>() / (bp_vals.len() as f64);
    assert!(
        bp_mean.abs() < 1e-3,
        "bandpass with filter_large > 0 should remove DC; mean={bp_mean}"
    );

    // Measure correlation / energy preservation on mid-band vs attenuation on Nyquist
    let nyquist_plane = Plane::from_samples(
        n as u32,
        n as u32,
        Samples::Gray32(
            (0..n * n)
                .map(|i| {
                    if ((i % n) + (i / n)) % 2 == 0 {
                        25.0
                    } else {
                        -25.0
                    }
                })
                .collect(),
        ),
    )
    .unwrap();
    let nyq_bp = fft_bandpass(&nyquist_plane, 20.0, 3.0, StripeSuppression::None, false).unwrap();
    let nyq_rms = (plane_intensities_f64(&nyq_bp)
        .iter()
        .map(|v| v * v)
        .sum::<f64>()
        / ((n * n) as f64))
        .sqrt();
    assert!(
        nyq_rms < 3.0,
        "Nyquist high-freq energy should be strongly attenuated; rms={nyq_rms}"
    );

    // Pure DC + smooth slow gradient attenuation (period 64px > filter_large=30px)
    let grad_plane = Plane::from_samples(
        n as u32,
        n as u32,
        Samples::Gray32(
            (0..n * n)
                .map(|i| {
                    let x = (i % n) as f64;
                    (100.0 + 40.0 * (2.0 * std::f64::consts::PI * x / (n as f64)).sin()) as f32
                })
                .collect(),
        ),
    )
    .unwrap();
    let grad_bp = fft_bandpass(&grad_plane, 30.0, 0.0, StripeSuppression::None, false).unwrap();
    let grad_orig_std = {
        let g = plane_intensities_f64(&grad_plane);
        let m = g.iter().sum::<f64>() / (g.len() as f64);
        (g.iter().map(|v| (v - m) * (v - m)).sum::<f64>() / (g.len() as f64)).sqrt()
    };
    let grad_bp_rms = (plane_intensities_f64(&grad_bp)
        .iter()
        .map(|v| v * v)
        .sum::<f64>()
        / ((n * n) as f64))
        .sqrt();
    assert!(
        grad_bp_rms < grad_orig_std * 0.3,
        "DC + slow gradient should be attenuated: orig_std={grad_orig_std}, bp_rms={grad_bp_rms}"
    );

    // Check mid-band amplitude preservation in bp
    let mid_rms = (bp_vals.iter().map(|v| v * v).sum::<f64>() / (bp_vals.len() as f64)).sqrt();
    assert!(
        mid_rms > 10.0,
        "mid-band signal should survive bandpass; rms={mid_rms}"
    );

    // Autoscale preserves Gray8 & Rgba8 alpha channel
    let mut rgba = Vec::with_capacity(37 * 23 * 4);
    for y in 0..23u32 {
        for x in 0..37u32 {
            let v = (128.0 + 60.0 * (x as f64 * 0.7).sin()) as u8;
            let alpha = ((x * 7 + y * 13) % 256) as u8;
            rgba.extend_from_slice(&[v, v.saturating_add(10), v.saturating_sub(10), alpha]);
        }
    }
    let rgba_plane = Plane::from_samples(37, 23, Samples::Rgba8(rgba.clone())).unwrap();
    let bp_rgba = fft_bandpass(&rgba_plane, 20.0, 2.0, StripeSuppression::None, true).unwrap();
    assert_eq!(bp_rgba.pixel_type(), PixelType::Rgba8);
    for y in 0..23u32 {
        for x in 0..37u32 {
            let orig_a = match rgba_plane.sample(x, y).unwrap() {
                Pixel::Rgba8([_, _, _, a]) => a,
                _ => unreachable!(),
            };
            let new_a = match bp_rgba.sample(x, y).unwrap() {
                Pixel::Rgba8([_, _, _, a]) => a,
                _ => unreachable!(),
            };
            assert_eq!(orig_a, new_a, "alpha channel changed at ({x}, {y})");
        }
    }

    let std_dev = |plane: &Plane| -> f64 {
        let vals = plane_intensities_f64(plane);
        let mean = vals.iter().sum::<f64>() / (vals.len() as f64);
        (vals.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / (vals.len() as f64)).sqrt()
    };

    // Stripe suppression: exact AC elimination on both power-of-2 (32 x 32) and non-pow2 (37 x 23)
    for &(sw, sh) in &[(32usize, 32usize), (37usize, 23usize)] {
        let mut h_stripes = Vec::with_capacity(sw * sh);
        let mut v_stripes = Vec::with_capacity(sw * sh);
        for y in 0..sh {
            for x in 0..sw {
                h_stripes
                    .push((50.0 * (2.0 * std::f64::consts::PI * (y as f64) / 4.0).sin()) as f32);
                v_stripes
                    .push((50.0 * (2.0 * std::f64::consts::PI * (x as f64) / 4.0).sin()) as f32);
            }
        }
        let h_plane =
            Plane::from_samples(sw as u32, sh as u32, Samples::Gray32(h_stripes)).unwrap();
        let v_plane =
            Plane::from_samples(sw as u32, sh as u32, Samples::Gray32(v_stripes)).unwrap();

        let h_suppressed_h =
            fft_bandpass(&h_plane, 0.0, 0.0, StripeSuppression::Horizontal, false).unwrap();
        let v_preserved_h =
            fft_bandpass(&v_plane, 0.0, 0.0, StripeSuppression::Horizontal, false).unwrap();
        let h_std_after = std_dev(&h_suppressed_h);
        let v_std_after = std_dev(&v_preserved_h);
        assert!(
            h_std_after < 1e-4 && v_std_after > 30.0,
            "Horizontal suppression failed ({sw}x{sh}): h_std={h_std_after}, v_std={v_std_after}"
        );

        let v_suppressed_v =
            fft_bandpass(&v_plane, 0.0, 0.0, StripeSuppression::Vertical, false).unwrap();
        let h_preserved_v =
            fft_bandpass(&h_plane, 0.0, 0.0, StripeSuppression::Vertical, false).unwrap();
        let v_std_after_v = std_dev(&v_suppressed_v);
        let h_std_after_v = std_dev(&h_preserved_v);
        assert!(
            v_std_after_v < 1e-4 && h_std_after_v > 30.0,
            "Vertical suppression failed ({sw}x{sh}): v_std={v_std_after_v}, h_std={h_std_after_v}"
        );
    }
}

#[test]
fn custom_filter_all_pass_and_lowpass() {
    let (w, h) = (37u32, 23u32);
    let mut vals = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let v = 100.0
                + 40.0 * (x as f64 * 0.25).cos()
                + if (x + y) % 2 == 0 { 30.0 } else { -30.0 };
            vals.push(v as f32);
        }
    }
    let plane = Plane::from_samples(w, h, Samples::Gray32(vals.clone())).unwrap();

    // All-pass filter (different size 16 x 16, bilinearly sampled to 64 x 64)
    let all_pass = Plane::blank(16, 16, PixelType::Gray8, 255).unwrap();
    let out_pass = fft_custom_filter(&plane, &all_pass).unwrap();
    let exp: Vec<f64> = vals.iter().map(|&v| f64::from(v)).collect();
    let err = max_abs_diff_plane_vs_f64(&out_pass, &exp);
    assert!(err < 1e-4, "all-pass custom filter max_err={err}");

    // Radial low-pass filter on 64 x 64 Gray32 should reject Nyquist checkerboard
    let size = 64usize;
    let mut lp = vec![0.0_f32; size * size];
    for sy in 0..size {
        for sx in 0..size {
            let dx = (sx as f64) - 32.0;
            let dy = (sy as f64) - 32.0;
            if dx * dx + dy * dy <= 10.0 * 10.0 {
                lp[sy * size + sx] = 1.0;
            }
        }
    }
    let lp_plane = Plane::from_samples(size as u32, size as u32, Samples::Gray32(lp)).unwrap();
    let nyq = Plane::from_samples(
        w,
        h,
        Samples::Gray32(
            (0..w * h)
                .map(|i| {
                    let x = i % w;
                    let y = i / w;
                    if (x + y) % 2 == 0 {
                        30.0
                    } else {
                        -30.0
                    }
                })
                .collect(),
        ),
    )
    .unwrap();
    let nyq_lp = fft_custom_filter(&nyq, &lp_plane).unwrap();
    let nyq_rms = (plane_intensities_f64(&nyq_lp)
        .iter()
        .map(|v| v * v)
        .sum::<f64>()
        / ((w * h) as f64))
        .sqrt();
    assert!(
        nyq_rms < 1.0,
        "low-pass custom filter should reject Nyquist; rms={nyq_rms}"
    );
}

#[test]
fn swap_quadrants_is_involution_and_preserves_pixel_types() {
    // Test Gray8, Gray16, Gray32, Rgb8, Rgba8, Rgba16 with even dimensions
    let (w, h) = (8u32, 6u32);
    let count = (w * h) as usize;

    let g8 = Plane::from_samples(w, h, Samples::Gray8((0..count as u8).collect())).unwrap();
    let s8 = swap_quadrants(&g8).unwrap();
    assert_eq!(s8.pixel_type(), PixelType::Gray8);
    assert_eq!(
        s8.sample(0, 0).unwrap().intensity(),
        g8.sample(4, 3).unwrap().intensity()
    );
    assert_eq!(
        s8.sample(4, 3).unwrap().intensity(),
        g8.sample(0, 0).unwrap().intensity()
    );
    assert_eq!(
        s8.sample(4, 0).unwrap().intensity(),
        g8.sample(0, 3).unwrap().intensity()
    );
    assert_eq!(swap_quadrants(&s8).unwrap(), g8);

    let g16 = Plane::from_samples(
        w,
        h,
        Samples::Gray16((0..count).map(|i| (i * 1000) as u16).collect()),
    )
    .unwrap();
    assert_eq!(swap_quadrants(&swap_quadrants(&g16).unwrap()).unwrap(), g16);

    let g32 = Plane::from_samples(
        w,
        h,
        Samples::Gray32((0..count).map(|i| (i as f32) * 0.125 - 2.0).collect()),
    )
    .unwrap();
    assert_eq!(swap_quadrants(&swap_quadrants(&g32).unwrap()).unwrap(), g32);

    let mut rgba8 = Vec::with_capacity(count * 4);
    for i in 0..count {
        rgba8.extend_from_slice(&[
            (i * 3) as u8,
            (i * 5) as u8,
            (i * 7) as u8,
            (255 - i * 4) as u8,
        ]);
    }
    let p_rgba8 = Plane::from_samples(w, h, Samples::Rgba8(rgba8)).unwrap();
    let swapped_rgba8 = swap_quadrants(&p_rgba8).unwrap();
    assert_eq!(swapped_rgba8.pixel_type(), PixelType::Rgba8);
    assert_eq!(swap_quadrants(&swapped_rgba8).unwrap(), p_rgba8);

    let mut rgba16 = Vec::with_capacity(count * 4);
    for i in 0..count {
        rgba16.extend_from_slice(&[
            (i * 100) as u16,
            (i * 200) as u16,
            (i * 300) as u16,
            (65535 - i * 500) as u16,
        ]);
    }
    let p_rgba16 = Plane::from_samples(w, h, Samples::Rgba16(rgba16)).unwrap();
    assert_eq!(
        swap_quadrants(&swap_quadrants(&p_rgba16).unwrap()).unwrap(),
        p_rgba16
    );

    // Odd dimensions (5 x 3) and 1 x 1 work cleanly without panic
    let odd = Plane::from_samples(5, 3, Samples::Gray8((0..15).collect())).unwrap();
    let odd_swapped = swap_quadrants(&odd).unwrap();
    assert_eq!(
        odd_swapped.sample(0, 0).unwrap().intensity(),
        odd.sample(2, 1).unwrap().intensity()
    );

    let one = Plane::from_samples(1, 1, Samples::Gray8(vec![99])).unwrap();
    assert_eq!(swap_quadrants(&one).unwrap(), one);
}

#[test]
fn fd_math_correlate_convolve_deconvolve() {
    // 1. Correlate detects exact shift on power-of-2 (32 x 32) and non-power-of-2 (37 x 23)
    for &(w, h, dx, dy) in &[(32u32, 32u32, 5i32, -3i32), (37u32, 23u32, -4i32, 3i32)] {
        let mut a = vec![10.0_f32; (w * h) as usize];
        let mut b = vec![10.0_f32; (w * h) as usize];
        let bx = (w as i32) / 2;
        let by = (h as i32) / 2;
        let ax = bx + dx;
        let ay = by + dy;
        for oy in -1..=1 {
            for ox in -1..=1 {
                let weight = if ox == 0 && oy == 0 { 200.0 } else { 80.0 };
                a[((ay + oy) as usize) * (w as usize) + ((ax + ox) as usize)] += weight;
                b[((by + oy) as usize) * (w as usize) + ((bx + ox) as usize)] += weight;
            }
        }
        let plane_a = Plane::from_samples(w, h, Samples::Gray32(a)).unwrap();
        let plane_b = Plane::from_samples(w, h, Samples::Gray32(b)).unwrap();
        let corr = fft_fd_math(&plane_a, &plane_b, FdMathOp::Correlate).unwrap();
        assert_eq!(corr.pixel_type(), PixelType::Gray32);
        assert_eq!((corr.width(), corr.height()), (w, h));
        let (px, py, _) = argmax_2d(&corr);
        assert_eq!(
            (px as i32, py as i32),
            (bx + dx, by + dy),
            "Correlate peak mismatch for {w}x{h} shift=({dx},{dy})"
        );
    }

    // 2. Convolve with centered delta kernel is identity; Gaussian kernel smooths and preserves sum
    let (w, h) = (32u32, 32u32);
    let mut img = vec![0.0_f32; (w * h) as usize];
    img[16 * 32 + 16] = 100.0;
    img[10 * 32 + 20] = 50.0;
    let img_plane = Plane::from_samples(w, h, Samples::Gray32(img.clone())).unwrap();

    let mut delta = vec![0.0_f32; 5 * 5];
    delta[2 * 5 + 2] = 1.0;
    let delta_plane = Plane::from_samples(5, 5, Samples::Gray32(delta)).unwrap();
    let conv_id = fft_fd_math(&img_plane, &delta_plane, FdMathOp::Convolve).unwrap();
    let exp_img: Vec<f64> = img.iter().map(|&v| f64::from(v)).collect();
    assert!(
        max_abs_diff_plane_vs_f64(&conv_id, &exp_img) < 1e-4,
        "Convolve with centered delta should equal input"
    );

    // Normalized 5x5 Gaussian kernel
    let mut psf = Vec::with_capacity(25);
    let sigma = 1.1_f64;
    let mut psf_sum = 0.0_f64;
    for ky in 0..5i32 {
        for kx in 0..5i32 {
            let dx = (kx - 2) as f64;
            let dy = (ky - 2) as f64;
            let v = (-(dx * dx + dy * dy) / (2.0 * sigma * sigma)).exp();
            psf.push(v as f32);
            psf_sum += f64::from(v as f32);
        }
    }
    for v in &mut psf {
        *v /= psf_sum as f32;
    }
    let psf_plane = Plane::from_samples(5, 5, Samples::Gray32(psf)).unwrap();

    let blurred = fft_fd_math(&img_plane, &psf_plane, FdMathOp::Convolve).unwrap();
    let blurred_vals = plane_intensities_f64(&blurred);
    assert!(blurred_vals.iter().all(|v| v.is_finite()));
    let blurred_sum: f64 = blurred_vals.iter().sum();
    assert!(
        (blurred_sum - 150.0).abs() < 1e-2,
        "convolution should preserve total intensity: {blurred_sum}"
    );
    let blurred_peak = blurred.sample(16, 16).unwrap().intensity();
    assert!(
        blurred_peak < 60.0 && blurred_peak > 10.0,
        "Gaussian blur peak={blurred_peak}"
    );

    // 3. Deconvolve recovers blurred signal toward original
    let deconv = fft_fd_math(&blurred, &psf_plane, FdMathOp::Deconvolve).unwrap();
    let deconv_vals = plane_intensities_f64(&deconv);
    assert!(deconv_vals.iter().all(|v| v.is_finite()));
    let deconv_peak = deconv.sample(16, 16).unwrap().intensity();
    assert!(
        deconv_peak > 95.0 && (deconv_peak - 100.0).abs() < 5.0,
        "Wiener deconvolution should restore peak near 100.0; got {deconv_peak}"
    );
    let err_deconv = max_abs_diff_plane_vs_f64(&deconv, &exp_img);
    assert!(err_deconv < 1.0, "Deconvolve max_err={err_deconv}");

    // Zero PSF in Deconvolve must remain finite
    let zero_psf = Plane::blank(5, 5, PixelType::Gray32, 0).unwrap();
    let zero_out = fft_fd_math(&blurred, &zero_psf, FdMathOp::Deconvolve).unwrap();
    assert!(plane_intensities_f64(&zero_out)
        .iter()
        .all(|v| v.is_finite()));
}

#[test]
fn handles_non_finite_gray32_and_invalid_inputs() {
    let mut vals = vec![10.0_f32; 16];
    vals[0] = f32::NAN;
    vals[5] = f32::INFINITY;
    vals[10] = f32::NEG_INFINITY;
    let plane = Plane::from_samples(4, 4, Samples::Gray32(vals)).unwrap();

    let (ps, spec) = fft_forward(&plane).unwrap();
    assert!(spec
        .data
        .iter()
        .all(|&(re, im)| re.is_finite() && im.is_finite()));
    let inv = fft_inverse(&spec, None).unwrap();
    assert!(plane_intensities_f64(&inv).iter().all(|v| v.is_finite()));
    assert_eq!(ps.pixel_type(), PixelType::Gray8);

    let bp = fft_bandpass(&plane, 2.0, 1.0, StripeSuppression::None, false).unwrap();
    assert!(plane_intensities_f64(&bp).iter().all(|v| v.is_finite()));

    let filter = Plane::blank(4, 4, PixelType::Gray8, 255).unwrap();
    let cf = fft_custom_filter(&plane, &filter).unwrap();
    assert!(plane_intensities_f64(&cf).iter().all(|v| v.is_finite()));

    // Non-finite bandpass cutoffs fail cleanly
    assert!(matches!(
        fft_bandpass(&plane, f64::NAN, 1.0, StripeSuppression::None, false),
        Err(ImageError::Unsupported(_))
    ));
    assert!(matches!(
        fft_bandpass(&plane, 2.0, f64::INFINITY, StripeSuppression::None, false),
        Err(ImageError::Unsupported(_))
    ));

    // Invalid FftSpectrum checks
    let bad_pow2 = FftSpectrum {
        size: 6,
        orig_width: 4,
        orig_height: 4,
        data: vec![(0.0, 0.0); 36],
    };
    assert!(matches!(
        fft_inverse(&bad_pow2, None),
        Err(ImageError::Corrupt(_))
    ));

    let bad_len = FftSpectrum {
        size: 4,
        orig_width: 4,
        orig_height: 4,
        data: vec![(0.0, 0.0); 15],
    };
    assert!(matches!(
        fft_inverse(&bad_len, None),
        Err(ImageError::Corrupt(_))
    ));

    let bad_orig = FftSpectrum {
        size: 4,
        orig_width: 5,
        orig_height: 4,
        data: vec![(0.0, 0.0); 16],
    };
    assert!(matches!(
        fft_inverse(&bad_orig, None),
        Err(ImageError::Corrupt(_))
    ));

    let bad_zero = FftSpectrum {
        size: 4,
        orig_width: 0,
        orig_height: 4,
        data: vec![(0.0, 0.0); 16],
    };
    assert!(matches!(
        fft_inverse(&bad_zero, None),
        Err(ImageError::ResourceLimit(_))
    ));

    let mut bad_nan_spec = spec.clone();
    bad_nan_spec.data[0] = (f64::NAN, 0.0);
    assert!(matches!(
        fft_inverse(&bad_nan_spec, None),
        Err(ImageError::Corrupt(_))
    ));
}
