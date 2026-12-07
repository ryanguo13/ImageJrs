use imagejrs_core::{
    geometry::{
        add_slice, bin_stack, canvas_size_plane, canvas_size_stack, color_threshold_mask,
        combine_stacks, concatenate_stacks, convert_stack_to_rgb8, delete_slice, depth_color_code,
        draw_arrow, draw_bitmap_text, draw_calibration_bar, draw_scale_bar, draw_selection_outline,
        flood_fill, hyperstack_to_stack, make_montage, make_substack, orthogonal_xz_yz,
        paint_brush_stroke, paste_with_mode, project_3d_rotation, reduce_dimensionality,
        remove_slices, reorder_hyperstack, resize_plane, resize_stack, reslice_stack,
        reverse_stack, rgb_to_hsb_stack, rgb_to_rgb_stack, rotate_plane_arbitrary,
        rotate_stack_arbitrary, stack_to_hyperstack, translate_plane, translate_stack, Anchor,
        BinMethod, ColorThresholdSpace, HyperstackOrder, Interpolation, PasteMode, ResliceFrom,
        ScaleBarOptions,
    },
    Axes, Calibration, Pixel, PixelType, Plane, RectRoi, Samples, Selection, Stack,
};

fn gray_lut() -> [[u8; 3]; 256] {
    let mut lut = [[0u8; 3]; 256];
    for (i, entry) in lut.iter_mut().enumerate() {
        let v = i as u8;
        *entry = [v, v, v];
    }
    lut
}

fn fire_like_lut() -> [[u8; 3]; 256] {
    let mut lut = [[0u8; 3]; 256];
    for (i, entry) in lut.iter_mut().enumerate() {
        *entry = [i as u8, ((i * 2) % 256) as u8, 255u8 - i as u8];
    }
    lut
}

fn make_gray8_plane(w: u32, h: u32, data: Vec<u8>) -> Plane {
    Plane::from_samples(w, h, Samples::Gray8(data)).unwrap()
}

fn make_gray8_stack(w: u32, h: u32, slices_data: Vec<Vec<u8>>, axes: Axes) -> Stack {
    let planes = slices_data
        .into_iter()
        .map(|d| make_gray8_plane(w, h, d))
        .collect();
    Stack::from_planes(planes, axes).unwrap()
}

#[test]
fn resize_nearest_bilinear_bicubic_and_stack_calibration() {
    let plane = make_gray8_plane(2, 2, vec![10, 30, 50, 70]);

    let near = resize_plane(&plane, 4, 4, Interpolation::Nearest).unwrap();
    assert_eq!(
        near.samples(),
        &Samples::Gray8(vec![
            10, 10, 30, 30, //
            10, 10, 30, 30, //
            50, 50, 70, 70, //
            50, 50, 70, 70,
        ])
    );

    let bil = resize_plane(&plane, 4, 4, Interpolation::Bilinear).unwrap();
    assert_eq!(
        bil.samples(),
        &Samples::Gray8(vec![
            10, 15, 25, 30, //
            20, 25, 35, 40, //
            40, 45, 55, 60, //
            50, 55, 65, 70,
        ])
    );

    let bic = resize_plane(&plane, 4, 4, Interpolation::Bicubic).unwrap();
    assert_eq!((bic.width(), bic.height()), (4, 4));
    assert_eq!(bic.sample(0, 0).unwrap().intensity(), 10.0);
    assert_eq!(bic.sample(3, 3).unwrap().intensity(), 70.0);

    // Constant plane remains exact under Bicubic.
    let constant = Plane::blank(4, 4, PixelType::Gray16, 1234).unwrap();
    let resized_const = resize_plane(&constant, 7, 5, Interpolation::Bicubic).unwrap();
    assert_eq!(resized_const.samples(), &Samples::Gray16(vec![1234; 35]));

    // Resize stack updates Calibration proportionally and preserves RGBA alpha.
    let rgba = Plane::from_samples(
        2,
        2,
        Samples::Rgba8(vec![
            10, 20, 30, 128, 40, 50, 60, 128, 70, 80, 90, 128, 100, 110, 120, 128,
        ]),
    )
    .unwrap();
    let mut stack = Stack::from_plane(rgba);
    stack.calibration = Some(Calibration {
        pixels_per_unit_x: (2, 1), // 0.5 um/px
        pixels_per_unit_y: (4, 1), // 0.25 um/px
        unit: "um".into(),
    });
    let resized = resize_stack(&stack, 4, 8, Interpolation::Bilinear).unwrap();
    let cal = resized.calibration.as_ref().unwrap();
    assert_eq!(cal.pixels_per_unit_x, (4, 1));
    assert_eq!(cal.pixels_per_unit_y, (16, 1));
    if let Samples::Rgba8(v) = resized.plane(0, 0, 0).unwrap().samples() {
        assert!(v.chunks_exact(4).all(|px| px[3] == 128));
    } else {
        panic!("expected Rgba8");
    }

    assert!(resize_plane(&plane, 0, 4, Interpolation::Bilinear).is_err());
    assert!(resize_plane(&plane, 4, 0, Interpolation::Bilinear).is_err());
}

#[test]
fn canvas_size_all_anchors_and_stack() {
    let plane = make_gray8_plane(2, 2, vec![1, 2, 3, 4]);

    let tl = canvas_size_plane(&plane, 4, 4, Anchor::TopLeft, 9).unwrap();
    assert_eq!(tl.sample(0, 0).unwrap().intensity(), 1.0);
    assert_eq!(tl.sample(1, 1).unwrap().intensity(), 4.0);
    assert_eq!(tl.sample(2, 2).unwrap().intensity(), 9.0);

    let center = canvas_size_plane(&plane, 4, 4, Anchor::Center, 0).unwrap();
    assert_eq!(
        center.samples(),
        &Samples::Gray8(vec![
            0, 0, 0, 0, //
            0, 1, 2, 0, //
            0, 3, 4, 0, //
            0, 0, 0, 0,
        ])
    );

    let br = canvas_size_plane(&plane, 4, 4, Anchor::BottomRight, 7).unwrap();
    assert_eq!(br.sample(2, 2).unwrap().intensity(), 1.0);
    assert_eq!(br.sample(3, 3).unwrap().intensity(), 4.0);
    assert_eq!(br.sample(0, 0).unwrap().intensity(), 7.0);

    let tc = canvas_size_plane(&plane, 4, 3, Anchor::TopCenter, 0).unwrap();
    assert_eq!(tc.sample(1, 0).unwrap().intensity(), 1.0);
    assert_eq!(tc.sample(2, 1).unwrap().intensity(), 4.0);

    let tr = canvas_size_plane(&plane, 4, 3, Anchor::TopRight, 0).unwrap();
    assert_eq!(tr.sample(2, 0).unwrap().intensity(), 1.0);

    let cl = canvas_size_plane(&plane, 3, 4, Anchor::CenterLeft, 0).unwrap();
    assert_eq!(cl.sample(0, 1).unwrap().intensity(), 1.0);

    let cr = canvas_size_plane(&plane, 4, 4, Anchor::CenterRight, 0).unwrap();
    assert_eq!(cr.sample(2, 1).unwrap().intensity(), 1.0);

    let bl = canvas_size_plane(&plane, 4, 4, Anchor::BottomLeft, 0).unwrap();
    assert_eq!(bl.sample(0, 2).unwrap().intensity(), 1.0);

    let bc = canvas_size_plane(&plane, 4, 4, Anchor::BottomCenter, 0).unwrap();
    assert_eq!(bc.sample(1, 2).unwrap().intensity(), 1.0);

    // Crop smaller via BottomRight.
    let big = make_gray8_plane(3, 3, (1..=9).collect());
    let cropped = canvas_size_plane(&big, 2, 2, Anchor::BottomRight, 0).unwrap();
    assert_eq!(cropped.samples(), &Samples::Gray8(vec![5, 6, 8, 9]));

    // Stack preserves count and calibration.
    let stack = make_gray8_stack(
        2,
        2,
        vec![vec![1, 2, 3, 4], vec![5, 6, 7, 8]],
        Axes {
            channels: 1,
            slices: 2,
            frames: 1,
        },
    );
    let expanded = canvas_size_stack(&stack, 4, 4, Anchor::Center, 0).unwrap();
    assert_eq!(expanded.planes().len(), 2);
    assert_eq!(
        expanded
            .plane(0, 1, 0)
            .unwrap()
            .sample(1, 1)
            .unwrap()
            .intensity(),
        5.0
    );
    assert!(canvas_size_plane(&plane, 0, 2, Anchor::Center, 0).is_err());
}

#[test]
fn rotate_90_45_enlarge_and_translate() {
    let rect = make_gray8_plane(3, 2, vec![1, 2, 3, 4, 5, 6]);
    let rot90 = rotate_plane_arbitrary(&rect, 90.0, Interpolation::Nearest, true, 0).unwrap();
    assert_eq!((rot90.width(), rot90.height()), (2, 3));
    assert_eq!(rot90.samples(), &Samples::Gray8(vec![4, 1, 5, 2, 6, 3]));

    let square = make_gray8_plane(
        5,
        5,
        vec![
            0, 0, 0, 0, 0, //
            0, 200, 200, 200, 0, //
            0, 200, 255, 200, 0, //
            0, 200, 200, 200, 0, //
            0, 0, 0, 0, 0,
        ],
    );
    let rot45 = rotate_plane_arbitrary(&square, 45.0, Interpolation::Bilinear, true, 0).unwrap();
    assert_eq!((rot45.width(), rot45.height()), (8, 8));
    // All four central pixels around (3.5, 3.5) match symmetrically and corners have fill 0.
    assert_eq!(rot45.sample(3, 3).unwrap().intensity(), 216.0);
    assert_eq!(rot45.sample(4, 3).unwrap().intensity(), 216.0);
    assert_eq!(rot45.sample(3, 4).unwrap().intensity(), 216.0);
    assert_eq!(rot45.sample(4, 4).unwrap().intensity(), 216.0);
    assert_eq!(rot45.sample(0, 0).unwrap().intensity(), 0.0);
    assert_eq!(rot45.sample(7, 7).unwrap().intensity(), 0.0);

    let rot45_same =
        rotate_plane_arbitrary(&square, 45.0, Interpolation::Bicubic, false, 0).unwrap();
    assert_eq!((rot45_same.width(), rot45_same.height()), (5, 5));
    assert_eq!(rot45_same.sample(2, 2).unwrap().intensity(), 255.0);

    let stack = Stack::from_plane(rect.clone());
    let rot_stack = rotate_stack_arbitrary(&stack, -90.0, Interpolation::Nearest, true, 0).unwrap();
    assert_eq!(
        rot_stack.plane(0, 0, 0).unwrap().samples(),
        &Samples::Gray8(vec![3, 6, 2, 5, 1, 4])
    );
    assert!(rotate_plane_arbitrary(&rect, f64::NAN, Interpolation::Nearest, false, 0).is_err());

    // Translate integer and fractional.
    let p = make_gray8_plane(
        4,
        3,
        vec![10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120],
    );
    let tr_int = translate_plane(&p, 1.0, 1.0, Interpolation::Nearest, 9).unwrap();
    assert_eq!(
        tr_int.samples(),
        &Samples::Gray8(vec![
            9, 9, 9, 9, //
            9, 10, 20, 30, //
            9, 50, 60, 70,
        ])
    );

    let tr_half = translate_plane(&p, 0.5, 0.0, Interpolation::Bilinear, 0).unwrap();
    assert_eq!(tr_half.sample(0, 0).unwrap().intensity(), 0.0);
    assert_eq!(tr_half.sample(1, 0).unwrap().intensity(), 15.0);
    assert_eq!(tr_half.sample(2, 0).unwrap().intensity(), 25.0);

    let tr_stack = translate_stack(
        &Stack::from_plane(p.clone()),
        -1.0,
        0.0,
        Interpolation::Nearest,
        5,
    )
    .unwrap();
    assert_eq!(
        tr_stack
            .plane(0, 0, 0)
            .unwrap()
            .sample(0, 0)
            .unwrap()
            .intensity(),
        20.0
    );
    assert_eq!(
        tr_stack
            .plane(0, 0, 0)
            .unwrap()
            .sample(3, 0)
            .unwrap()
            .intensity(),
        5.0
    );
    assert!(translate_plane(&p, f64::INFINITY, 0.0, Interpolation::Nearest, 0).is_err());
}

#[test]
fn bin_stack_methods_nan_and_calibration() {
    let mut stack = make_gray8_stack(
        4,
        4,
        vec![
            vec![
                10, 20, 30, 40, //
                30, 40, 50, 60, //
                0, 0, 200, 200, //
                0, 0, 200, 200,
            ],
            vec![
                20, 40, 60, 80, //
                60, 80, 100, 120, //
                10, 10, 220, 220, //
                10, 10, 220, 220,
            ],
        ],
        Axes {
            channels: 1,
            slices: 2,
            frames: 1,
        },
    );
    stack.spacing = Some(1.5);
    stack.calibration = Some(Calibration {
        pixels_per_unit_x: (4, 1),
        pixels_per_unit_y: (4, 1),
        unit: "um".into(),
    });

    let avg = bin_stack(&stack, 2, 2, 1, BinMethod::Average).unwrap();
    assert_eq!(avg.axes.slices, 2);
    assert_eq!(
        avg.plane(0, 0, 0).unwrap().samples(),
        &Samples::Gray8(vec![25, 45, 0, 200])
    );
    assert_eq!(avg.calibration.as_ref().unwrap().pixels_per_unit_x, (2, 1));

    let b3d = bin_stack(&stack, 2, 2, 2, BinMethod::Max).unwrap();
    assert_eq!(b3d.axes.slices, 1);
    assert_eq!(b3d.spacing, Some(3.0));
    assert_eq!(
        b3d.plane(0, 0, 0).unwrap().samples(),
        &Samples::Gray8(vec![80, 120, 10, 220])
    );

    let min_b = bin_stack(&stack, 2, 2, 2, BinMethod::Min).unwrap();
    assert_eq!(
        min_b.plane(0, 0, 0).unwrap().samples(),
        &Samples::Gray8(vec![10, 30, 0, 200])
    );

    let sum_b = bin_stack(&stack, 2, 2, 1, BinMethod::Sum).unwrap();
    assert_eq!(
        sum_b.plane(0, 0, 0).unwrap().samples(),
        &Samples::Gray8(vec![100, 180, 0, 255])
    );

    // Gray32 NaN guard in bin_stack.
    let f32_plane =
        Plane::from_samples(2, 2, Samples::Gray32(vec![1.0, f32::NAN, 3.0, 5.0])).unwrap();
    let f32_stack = Stack::from_plane(f32_plane);
    let f32_binned = bin_stack(&f32_stack, 2, 2, 1, BinMethod::Median).unwrap();
    assert_eq!(
        f32_binned
            .plane(0, 0, 0)
            .unwrap()
            .sample(0, 0)
            .unwrap()
            .intensity(),
        3.0
    );

    assert!(bin_stack(&stack, 0, 2, 1, BinMethod::Average).is_err());
    assert!(bin_stack(&stack, 8, 2, 1, BinMethod::Average).is_err());
}

#[test]
fn stack_manipulation_substack_remove_concat_combine_reverse_montage() {
    let slices: Vec<Vec<u8>> = (1u8..=6).map(|i| vec![i; 4]).collect();
    let stack = make_gray8_stack(
        2,
        2,
        slices,
        Axes {
            channels: 1,
            slices: 6,
            frames: 1,
        },
    );

    // Add & Delete slice across hyperstack.
    let hs = stack_to_hyperstack(&stack, HyperstackOrder::Xyczt, 2, 3, 1).unwrap();
    let added = add_slice(&hs, 0, 99).unwrap();
    assert_eq!(
        added.axes,
        Axes {
            channels: 2,
            slices: 4,
            frames: 1
        }
    );
    assert_eq!(
        added
            .plane(0, 1, 0)
            .unwrap()
            .sample(0, 0)
            .unwrap()
            .intensity(),
        99.0
    );
    assert_eq!(
        added
            .plane(1, 1, 0)
            .unwrap()
            .sample(0, 0)
            .unwrap()
            .intensity(),
        99.0
    );
    let deleted = delete_slice(&added, 1).unwrap();
    assert_eq!(deleted.axes, hs.axes);
    assert_eq!(deleted.planes(), hs.planes());
    assert!(delete_slice(&Stack::from_plane(make_gray8_plane(2, 2, vec![1; 4])), 0).is_err());
    assert!(add_slice(&hs, 99, 0).is_err());

    // Make substack & remove slices.
    let sub1 = make_substack(&stack, "1-2,5,2-6-2").unwrap();
    let vals1: Vec<f64> = sub1
        .planes()
        .iter()
        .map(|p| p.sample(0, 0).unwrap().intensity())
        .collect();
    assert_eq!(vals1, vec![1.0, 2.0, 5.0, 2.0, 4.0, 6.0]);
    assert!(make_substack(&stack, "0").is_err());
    assert!(make_substack(&stack, "4-2").is_err());

    let rem = remove_slices(&stack, 2, 6, 2).unwrap();
    let rem_vals: Vec<f64> = rem
        .planes()
        .iter()
        .map(|p| p.sample(0, 0).unwrap().intensity())
        .collect();
    assert_eq!(rem_vals, vec![1.0, 3.0, 5.0]);
    assert!(remove_slices(&stack, 1, 6, 1).is_err());

    // Reverse & Concatenate.
    let rev = reverse_stack(&rem).unwrap();
    let rev_vals: Vec<f64> = rev
        .planes()
        .iter()
        .map(|p| p.sample(0, 0).unwrap().intensity())
        .collect();
    assert_eq!(rev_vals, vec![5.0, 3.0, 1.0]);

    let cat = concatenate_stacks(&[&rem, &rev]).unwrap();
    assert_eq!(cat.axes.slices, 6);
    assert_eq!(
        cat.plane(0, 3, 0)
            .unwrap()
            .sample(0, 0)
            .unwrap()
            .intensity(),
        5.0
    );

    // Combine horizontally & vertically with different heights.
    let a = Stack::from_plane(make_gray8_plane(2, 2, vec![10; 4]));
    let b = Stack::from_plane(make_gray8_plane(3, 3, vec![20; 9]));
    let horiz = combine_stacks(&a, &b, true).unwrap();
    assert_eq!(
        (
            horiz.plane(0, 0, 0).unwrap().width(),
            horiz.plane(0, 0, 0).unwrap().height()
        ),
        (5, 3)
    );
    assert_eq!(
        horiz
            .plane(0, 0, 0)
            .unwrap()
            .sample(0, 0)
            .unwrap()
            .intensity(),
        10.0
    );
    assert_eq!(
        horiz
            .plane(0, 0, 0)
            .unwrap()
            .sample(0, 2)
            .unwrap()
            .intensity(),
        0.0
    );
    assert_eq!(
        horiz
            .plane(0, 0, 0)
            .unwrap()
            .sample(4, 2)
            .unwrap()
            .intensity(),
        20.0
    );

    let vert = combine_stacks(&a, &b, false).unwrap();
    assert_eq!(
        (
            vert.plane(0, 0, 0).unwrap().width(),
            vert.plane(0, 0, 0).unwrap().height()
        ),
        (3, 5)
    );
    assert_eq!(
        vert.plane(0, 0, 0)
            .unwrap()
            .sample(0, 2)
            .unwrap()
            .intensity(),
        20.0
    );

    // Montage with border and labels.
    let big_slices: Vec<Vec<u8>> = (1u8..=4).map(|i| vec![i * 20; 100]).collect();
    let big_stack = make_gray8_stack(
        10,
        10,
        big_slices,
        Axes {
            channels: 1,
            slices: 4,
            frames: 1,
        },
    );
    let montage = make_montage(&big_stack, 2, 2, 1.0, 2, 1, 4, 1, true).unwrap();
    assert_eq!((montage.width(), montage.height()), (22, 22));
    // Border between col 0 and col 1 at x=10..12 is 0.
    assert_eq!(montage.sample(10, 5).unwrap().intensity(), 0.0);
    // Label "1" at top-left of tile 0 draws white (255) pixels while rest of tile 0 is 20.
    assert_eq!(montage.sample(9, 9).unwrap().intensity(), 20.0);
    assert_eq!(montage.sample(12, 0).unwrap().intensity(), 40.0);
    let has_label_pixel =
        (1..7).any(|ly| (1..7).any(|lx| montage.sample(lx, ly).unwrap().intensity() == 255.0));
    assert!(has_label_pixel);
}

#[test]
fn reslice_orthogonal_hyperstack_and_3d_projections() {
    // 3x2x4 volume: voxel(x, y, z) = 100*z + 10*y + x (as Gray16).
    let w = 3u32;
    let h = 2u32;
    let d = 4usize;
    let planes: Vec<Plane> = (0..d)
        .map(|z| {
            let mut vals = Vec::new();
            for y in 0..h {
                for x in 0..w {
                    vals.push((z * 100 + y as usize * 10 + x as usize) as u16);
                }
            }
            Plane::from_samples(w, h, Samples::Gray16(vals)).unwrap()
        })
        .collect();
    let vol = Stack::from_planes(
        planes,
        Axes {
            channels: 1,
            slices: d,
            frames: 1,
        },
    )
    .unwrap();

    let top = reslice_stack(&vol, ResliceFrom::Top).unwrap();
    assert_eq!(top.axes.slices, h as usize);
    assert_eq!(
        (
            top.plane(0, 0, 0).unwrap().width(),
            top.plane(0, 0, 0).unwrap().height()
        ),
        (w, d as u32)
    );
    assert_eq!(
        top.plane(0, 1, 0)
            .unwrap()
            .sample(2, 3)
            .unwrap()
            .intensity(),
        312.0
    );

    let bottom = reslice_stack(&vol, ResliceFrom::Bottom).unwrap();
    assert_eq!(
        bottom
            .plane(0, 0, 0)
            .unwrap()
            .sample(2, 3)
            .unwrap()
            .intensity(),
        312.0
    );

    let left = reslice_stack(&vol, ResliceFrom::Left).unwrap();
    assert_eq!(left.axes.slices, w as usize);
    assert_eq!(
        left.plane(0, 2, 0)
            .unwrap()
            .sample(1, 3)
            .unwrap()
            .intensity(),
        312.0
    );

    let right = reslice_stack(&vol, ResliceFrom::Right).unwrap();
    assert_eq!(
        right
            .plane(0, 0, 0)
            .unwrap()
            .sample(1, 3)
            .unwrap()
            .intensity(),
        312.0
    );

    let (xz, yz) = orthogonal_xz_yz(&vol, 2, 1).unwrap();
    assert_eq!((xz.width(), xz.height()), (w, d as u32));
    assert_eq!((yz.width(), yz.height()), (d as u32, h));
    assert_eq!(xz.sample(2, 3).unwrap().intensity(), 312.0);
    assert_eq!(yz.sample(3, 1).unwrap().intensity(), 312.0);
    assert!(orthogonal_xz_yz(&vol, 3, 0).is_err());

    // Stack <-> Hyperstack round-trip across orders.
    let flat_planes: Vec<Plane> = (0..12)
        .map(|i| make_gray8_plane(2, 2, vec![i as u8; 4]))
        .collect();
    let flat = Stack::from_planes(
        flat_planes,
        Axes {
            channels: 1,
            slices: 12,
            frames: 1,
        },
    )
    .unwrap();
    for order in [
        HyperstackOrder::Xyczt,
        HyperstackOrder::Xyctz,
        HyperstackOrder::Xyzct,
        HyperstackOrder::Xyztc,
        HyperstackOrder::Xytcz,
        HyperstackOrder::Xytzc,
    ] {
        let hs = stack_to_hyperstack(&flat, order, 2, 3, 2).unwrap();
        assert_eq!(
            hs.axes,
            Axes {
                channels: 2,
                slices: 3,
                frames: 2
            }
        );
        let back = hyperstack_to_stack(&hs).unwrap();
        assert_eq!(
            back.axes,
            Axes {
                channels: 1,
                slices: 12,
                frames: 1
            }
        );
        if order == HyperstackOrder::Xyczt {
            assert_eq!(back.planes(), flat.planes());
        }
    }
    assert!(stack_to_hyperstack(&flat, HyperstackOrder::Xyczt, 2, 2, 2).is_err());

    // Reorder hyperstack and reduce dimensionality.
    let hs = stack_to_hyperstack(&flat, HyperstackOrder::Xyczt, 2, 3, 2).unwrap();
    let swapped = reorder_hyperstack(&hs, [0, 2, 1]).unwrap();
    assert_eq!(
        swapped.axes,
        Axes {
            channels: 2,
            slices: 2,
            frames: 3
        }
    );
    assert_eq!(swapped.plane(1, 1, 2).unwrap(), hs.plane(1, 2, 1).unwrap());
    assert!(reorder_hyperstack(&hs, [0, 0, 1]).is_err());

    let reduced = reduce_dimensionality(&hs, false, true, false, 1, 0, 1).unwrap();
    assert_eq!(
        reduced.axes,
        Axes {
            channels: 1,
            slices: 3,
            frames: 1
        }
    );
    assert_eq!(reduced.plane(0, 2, 0).unwrap(), hs.plane(1, 2, 1).unwrap());

    // 3D rotation projection.
    let rot_proj = project_3d_rotation(&vol, true, 2, 0.0, 90.0).unwrap();
    assert_eq!(
        rot_proj.axes,
        Axes {
            channels: 1,
            slices: 1,
            frames: 2
        }
    );
    // At 0 deg, matches Z max projection (slice 3 = 312).
    assert_eq!(
        rot_proj
            .plane(0, 0, 0)
            .unwrap()
            .sample(2, 1)
            .unwrap()
            .intensity(),
        312.0
    );
    // At 90 deg, volume still projects nonzero intensities.
    assert!(
        rot_proj
            .plane(0, 0, 1)
            .unwrap()
            .sample(1, 1)
            .unwrap()
            .intensity()
            > 0.0
    );

    // Depth color code.
    let lut = fire_like_lut();
    let depth_planes = vec![
        make_gray8_plane(2, 2, vec![255, 0, 0, 0]),
        make_gray8_plane(2, 2, vec![0, 0, 0, 255]),
    ];
    let depth_stack = Stack::from_planes(
        depth_planes,
        Axes {
            channels: 1,
            slices: 2,
            frames: 1,
        },
    )
    .unwrap();
    let coded = depth_color_code(&depth_stack, &lut, false).unwrap();
    assert_eq!(coded.pixel_type(), PixelType::Rgb8);
    assert!(matches!(coded.sample(0, 0).unwrap(), Pixel::Rgb(c) if c == lut[0]));
    assert!(matches!(coded.sample(1, 1).unwrap(), Pixel::Rgb(c) if c == lut[255]));
    assert!(matches!(coded.sample(1, 0).unwrap(), Pixel::Rgb([0, 0, 0])));
}

#[test]
fn color_conversions_and_thresholding() {
    let lut = fire_like_lut();
    let gray16 = Plane::from_samples(2, 1, Samples::Gray16(vec![1000, 2000])).unwrap();
    let s16 = Stack::from_plane(gray16);
    let rgb = convert_stack_to_rgb8(&s16, 1000, 2000, &lut).unwrap();
    let rp = rgb.plane(0, 0, 0).unwrap();
    assert_eq!(rp.pixel_type(), PixelType::Rgb8);
    assert!(matches!(rp.sample(0, 0).unwrap(), Pixel::Rgb(c) if c == lut[0]));
    assert!(matches!(rp.sample(1, 0).unwrap(), Pixel::Rgb(c) if c == lut[255]));

    // Gray32 NaN safe conversion.
    let f32_p = Plane::from_samples(2, 1, Samples::Gray32(vec![f32::NAN, 100.0])).unwrap();
    let f32_rgb = convert_stack_to_rgb8(&Stack::from_plane(f32_p), 0, 100, &gray_lut()).unwrap();
    assert!(matches!(
        f32_rgb.plane(0, 0, 0).unwrap().sample(0, 0).unwrap(),
        Pixel::Rgb([0, 0, 0])
    ));
    assert!(matches!(
        f32_rgb.plane(0, 0, 0).unwrap().sample(1, 0).unwrap(),
        Pixel::Rgb([255, 255, 255])
    ));

    // RGB -> RGB stack & HSB stack.
    let color_plane = Plane::from_samples(
        4,
        1,
        Samples::Rgb8(vec![
            255, 0, 0, // Red: H=0, S=255, B=255
            0, 255, 0, // Green: H=85, S=255, B=255
            0, 0, 255, // Blue: H=170, S=255, B=255
            128, 128, 128, // Gray: H=0, S=0, B=128
        ]),
    )
    .unwrap();
    let color_stack = Stack::from_plane(color_plane.clone());
    let rgb_split = rgb_to_rgb_stack(&color_stack).unwrap();
    assert_eq!(rgb_split.axes.slices, 3);
    assert_eq!(
        rgb_split.plane(0, 0, 0).unwrap().samples(),
        &Samples::Gray8(vec![255, 0, 0, 128])
    );
    assert_eq!(
        rgb_split.plane(0, 1, 0).unwrap().samples(),
        &Samples::Gray8(vec![0, 255, 0, 128])
    );
    assert_eq!(
        rgb_split.plane(0, 2, 0).unwrap().samples(),
        &Samples::Gray8(vec![0, 0, 255, 128])
    );

    let hsb = rgb_to_hsb_stack(&color_stack).unwrap();
    assert_eq!(hsb.axes.slices, 3);
    assert_eq!(
        hsb.plane(0, 0, 0).unwrap().samples(),
        &Samples::Gray8(vec![0, 85, 170, 0])
    );
    assert_eq!(
        hsb.plane(0, 1, 0).unwrap().samples(),
        &Samples::Gray8(vec![255, 255, 255, 0])
    );
    assert_eq!(
        hsb.plane(0, 2, 0).unwrap().samples(),
        &Samples::Gray8(vec![255, 255, 255, 128])
    );

    // Color threshold HSB wrap-around (select Red near 0/255 and Blue near 170) & RGB.
    let hsb_mask = color_threshold_mask(
        &color_plane,
        ColorThresholdSpace::Hsb,
        (165.0, 10.0),
        (200.0, 255.0),
        (200.0, 255.0),
    )
    .unwrap();
    assert_eq!(hsb_mask.samples(), &Samples::Gray8(vec![255, 0, 255, 0]));

    let rgb_mask = color_threshold_mask(
        &color_plane,
        ColorThresholdSpace::Rgb,
        (0.0, 10.0),
        (200.0, 255.0),
        (0.0, 10.0),
    )
    .unwrap();
    assert_eq!(rgb_mask.samples(), &Samples::Gray8(vec![0, 255, 0, 0]));
}

#[test]
fn paste_modes_and_rgba_alpha_preservation() {
    let base = make_gray8_plane(3, 1, vec![100, 150, 200]);
    let patch = make_gray8_plane(3, 1, vec![0, 50, 255]);

    let mut blend = base.clone();
    paste_with_mode(&mut blend, &patch, [0, 0], PasteMode::Blend).unwrap();
    assert_eq!(blend.samples(), &Samples::Gray8(vec![50, 100, 227]));

    let mut diff = base.clone();
    paste_with_mode(&mut diff, &patch, [0, 0], PasteMode::Difference).unwrap();
    assert_eq!(diff.samples(), &Samples::Gray8(vec![100, 100, 55]));

    let mut tz = base.clone();
    paste_with_mode(&mut tz, &patch, [0, 0], PasteMode::TransparentZero).unwrap();
    assert_eq!(tz.samples(), &Samples::Gray8(vec![100, 50, 255]));

    let mut tw = base.clone();
    paste_with_mode(&mut tw, &patch, [0, 0], PasteMode::TransparentWhite).unwrap();
    assert_eq!(tw.samples(), &Samples::Gray8(vec![0, 50, 200]));

    let mut add = base.clone();
    paste_with_mode(&mut add, &patch, [0, 0], PasteMode::Add).unwrap();
    assert_eq!(add.samples(), &Samples::Gray8(vec![100, 200, 255]));

    let mut sub = base.clone();
    paste_with_mode(&mut sub, &patch, [0, 0], PasteMode::Subtract).unwrap();
    assert_eq!(sub.samples(), &Samples::Gray8(vec![100, 100, 0]));

    let mut mul = make_gray8_plane(2, 1, vec![10, 20]);
    paste_with_mode(
        &mut mul,
        &make_gray8_plane(2, 1, vec![3, 20]),
        [0, 0],
        PasteMode::Multiply,
    )
    .unwrap();
    assert_eq!(mul.samples(), &Samples::Gray8(vec![30, 255]));

    let mut and_p = make_gray8_plane(2, 1, vec![0b1100, 0b1010]);
    paste_with_mode(
        &mut and_p,
        &make_gray8_plane(2, 1, vec![0b1010, 0b0101]),
        [0, 0],
        PasteMode::And,
    )
    .unwrap();
    assert_eq!(and_p.samples(), &Samples::Gray8(vec![0b1000, 0b0000]));

    let mut or_p = make_gray8_plane(2, 1, vec![0b1100, 0b1010]);
    paste_with_mode(
        &mut or_p,
        &make_gray8_plane(2, 1, vec![0b0011, 0b0100]),
        [0, 0],
        PasteMode::Or,
    )
    .unwrap();
    assert_eq!(or_p.samples(), &Samples::Gray8(vec![0b1111, 0b1110]));

    let mut xor_p = make_gray8_plane(1, 1, vec![0b1100]);
    paste_with_mode(
        &mut xor_p,
        &make_gray8_plane(1, 1, vec![0b1010]),
        [0, 0],
        PasteMode::Xor,
    )
    .unwrap();
    assert_eq!(xor_p.samples(), &Samples::Gray8(vec![0b0110]));

    let mut min_p = base.clone();
    paste_with_mode(&mut min_p, &patch, [0, 0], PasteMode::Min).unwrap();
    assert_eq!(min_p.samples(), &Samples::Gray8(vec![0, 50, 200]));

    let mut max_p = base.clone();
    paste_with_mode(&mut max_p, &patch, [0, 0], PasteMode::Max).unwrap();
    assert_eq!(max_p.samples(), &Samples::Gray8(vec![100, 150, 255]));

    // RGBA destination alpha preserved on Blend/Add/etc.
    let mut rgba_dst = Plane::from_samples(1, 1, Samples::Rgba8(vec![100, 100, 100, 77])).unwrap();
    let rgba_src = Plane::from_samples(1, 1, Samples::Rgba8(vec![200, 50, 0, 255])).unwrap();
    paste_with_mode(&mut rgba_dst, &rgba_src, [0, 0], PasteMode::Blend).unwrap();
    assert_eq!(rgba_dst.samples(), &Samples::Rgba8(vec![150, 75, 50, 77]));
}

#[test]
fn drawing_primitives_text_scale_bar_and_calibration_bar() {
    // Paintbrush & Selection outline on Rgba8 preserving custom alpha.
    let mut canvas =
        Plane::from_samples(20, 20, Samples::Rgba8([0, 0, 0, 88].repeat(400))).unwrap();
    paint_brush_stroke(&mut canvas, [2.0, 2.0], [10.0, 2.0], 1.5, [255, 0, 128]);
    assert!(matches!(
        canvas.sample(6, 2).unwrap(),
        Pixel::Rgba8([255, 0, 128, 88])
    ));
    assert!(matches!(
        canvas.sample(6, 3).unwrap(),
        Pixel::Rgba8([255, 0, 128, 88])
    ));
    assert!(matches!(
        canvas.sample(6, 5).unwrap(),
        Pixel::Rgba8([0, 0, 0, 88])
    ));

    let rect_sel = Selection::Rectangle(RectRoi {
        x0: 12,
        y0: 10,
        x1: 18,
        y1: 16,
    });
    draw_selection_outline(&mut canvas, &rect_sel, [0, 255, 0], 1);
    assert!(matches!(
        canvas.sample(12, 10).unwrap(),
        Pixel::Rgba8([0, 255, 0, 88])
    ));
    assert!(matches!(
        canvas.sample(15, 13).unwrap(),
        Pixel::Rgba8([0, 0, 0, 88])
    ));

    // Flood fill bounded by closed outline.
    let mut ff = Plane::blank(10, 10, PixelType::Rgb8, 0).unwrap();
    let box_sel = Selection::Rectangle(RectRoi {
        x0: 2,
        y0: 2,
        x1: 8,
        y1: 8,
    });
    draw_selection_outline(&mut ff, &box_sel, [255, 255, 255], 1);
    flood_fill(&mut ff, [4, 4], 0.0, false, [10, 20, 30]);
    assert!(matches!(ff.sample(4, 4).unwrap(), Pixel::Rgb([10, 20, 30])));
    assert!(matches!(
        ff.sample(2, 2).unwrap(),
        Pixel::Rgb([255, 255, 255])
    ));
    assert!(matches!(ff.sample(0, 0).unwrap(), Pixel::Rgb([0, 0, 0])));

    // Arrow drawing.
    let mut arrow_plane = Plane::blank(30, 30, PixelType::Rgb8, 0).unwrap();
    draw_arrow(
        &mut arrow_plane,
        [4.0, 15.0],
        [24.0, 15.0],
        2,
        6.0,
        [255, 100, 0],
    );
    assert!(matches!(
        arrow_plane.sample(24, 15).unwrap(),
        Pixel::Rgb([255, 100, 0])
    ));
    assert!(matches!(
        arrow_plane.sample(10, 15).unwrap(),
        Pixel::Rgb([255, 100, 0])
    ));
    // Wing points should be filled near x=19, y=13..17.
    assert!(matches!(
        arrow_plane.sample(19, 13).unwrap(),
        Pixel::Rgb([255, 100, 0])
    ));

    // Built-in 5x7 ASCII bitmap text covering printable range.
    let mut text_plane = Plane::blank(600, 40, PixelType::Rgb8, 0).unwrap();
    let all_ascii: String = (0x20u8..=0x7Eu8).map(char::from).collect();
    draw_bitmap_text(&mut text_plane, 2, 2, &all_ascii, 1, [200, 210, 220]);
    // Verify 'A' (index 33, x = 2 + 33 * 6 = 200) top-center pixel at (202, 2) is lit.
    assert!(matches!(
        text_plane.sample(202, 2).unwrap(),
        Pixel::Rgb([200, 210, 220])
    ));
    // Verify space (x = 2..7) remains blank.
    assert!(matches!(
        text_plane.sample(4, 4).unwrap(),
        Pixel::Rgb([0, 0, 0])
    ));

    // Scale bar with Calibration and background box.
    let mut sb_plane = Plane::blank(100, 80, PixelType::Rgb8, 0).unwrap();
    let cal = Calibration {
        pixels_per_unit_x: (2, 1), // 0.5 um/px -> 10 um = 20 px
        pixels_per_unit_y: (2, 1),
        unit: "um".into(),
    };
    draw_scale_bar(
        &mut sb_plane,
        Some(&cal),
        &ScaleBarOptions {
            width_units: 10.0,
            height_px: 4,
            font_scale: 1,
            color: [255, 255, 255],
            bg_color: Some([20, 20, 20]),
            location: Anchor::BottomRight,
            hide_text: false,
        },
    );
    let white_count = (0..80)
        .flat_map(|y| (0..100).map(move |x| (x, y)))
        .filter(|&(x, y)| matches!(sb_plane.sample(x, y).unwrap(), Pixel::Rgb([255, 255, 255])))
        .count();
    assert!(white_count >= 20 * 4);

    // Calibration bar with LUT ramp.
    let mut cb_plane = Plane::blank(120, 100, PixelType::Rgb8, 0).unwrap();
    let lut = fire_like_lut();
    draw_calibration_bar(&mut cb_plane, 0.0, 100.0, &lut, Anchor::TopRight);
    let has_max_color = (0..100)
        .flat_map(|y| (0..120).map(move |x| (x, y)))
        .any(|(x, y)| matches!(cb_plane.sample(x, y).unwrap(), Pixel::Rgb(c) if c == lut[255]));
    let has_min_color = (0..100)
        .flat_map(|y| (0..120).map(move |x| (x, y)))
        .any(|(x, y)| matches!(cb_plane.sample(x, y).unwrap(), Pixel::Rgb(c) if c == lut[0]));
    assert!(has_max_color);
    assert!(has_min_color);
}

#[test]
fn edge_cases_nan_alpha_selections_and_types() {
    // 1. Rgba16 alpha preservation across geometric transforms & drawing.
    let mut rgba16 =
        Plane::from_samples(4, 4, Samples::Rgba16([100, 200, 300, 4321].repeat(16))).unwrap();
    draw_selection_outline(
        &mut rgba16,
        &Selection::Ellipse(RectRoi {
            x0: 0,
            y0: 0,
            x1: 4,
            y1: 4,
        }),
        [255, 128, 0],
        1,
    );
    if let Samples::Rgba16(vals) = rgba16.samples() {
        assert!(vals.chunks_exact(4).all(|px| px[3] == 4321));
    } else {
        panic!("expected Rgba16");
    }

    let rotated16 = rotate_plane_arbitrary(&rgba16, 90.0, Interpolation::Nearest, true, 0).unwrap();
    if let Samples::Rgba16(vals) = rotated16.samples() {
        assert!(vals.chunks_exact(4).all(|px| px[3] == 4321));
    } else {
        panic!("expected Rgba16");
    }

    // 2. Other Selection outline shapes (Polygon, Line, Point, MultiPoint, Angle, Mask).
    let mut sel_canvas = Plane::blank(12, 12, PixelType::Rgb8, 0).unwrap();
    draw_selection_outline(
        &mut sel_canvas,
        &Selection::Polygon(vec![[1, 1], [5, 1], [5, 5], [1, 5]]),
        [255, 0, 0],
        1,
    );
    assert!(matches!(
        sel_canvas.sample(3, 1).unwrap(),
        Pixel::Rgb([255, 0, 0])
    ));
    draw_selection_outline(
        &mut sel_canvas,
        &Selection::Mask {
            bounds: RectRoi {
                x0: 7,
                y0: 7,
                x1: 10,
                y1: 10,
            },
            mask: vec![true; 9],
        },
        [0, 0, 255],
        1,
    );
    assert!(matches!(
        sel_canvas.sample(7, 7).unwrap(),
        Pixel::Rgb([0, 0, 255])
    ));
    assert!(matches!(
        sel_canvas.sample(8, 8).unwrap(),
        Pixel::Rgb([0, 0, 0])
    ));

    // 3. Gray32 NaN resilience across flood_fill, depth_color_code, project_3d_rotation, calibration bar.
    let mut nan_plane = Plane::from_samples(
        3,
        3,
        Samples::Gray32(vec![
            f32::NAN,
            10.0,
            10.0, //
            10.0,
            10.0,
            10.0, //
            10.0,
            10.0,
            f32::NAN,
        ]),
    )
    .unwrap();
    flood_fill(&mut nan_plane, [1, 1], 1.0, false, [200, 200, 200]);
    assert!(matches!(nan_plane.sample(0, 0).unwrap(), Pixel::Float(v) if v.is_nan()));
    assert_eq!(nan_plane.sample(1, 1).unwrap().intensity(), 200.0);

    // Flood fill from NaN seed is a safe no-op.
    let before = nan_plane.clone();
    flood_fill(&mut nan_plane, [0, 0], 5.0, true, [50, 50, 50]);
    assert!(matches!(nan_plane.sample(0, 0).unwrap(), Pixel::Float(v) if v.is_nan()));
    assert_eq!(
        nan_plane.sample(1, 1).unwrap().intensity(),
        before.sample(1, 1).unwrap().intensity()
    );

    let nan_stack = Stack::from_plane(nan_plane.clone());
    let coded = depth_color_code(&nan_stack, &gray_lut(), false).unwrap();
    assert_eq!(coded.pixel_type(), PixelType::Rgb8);

    // 3D rotation around X axis (axis_y = false) with Gray32 NaNs.
    let proj_x = project_3d_rotation(&nan_stack, false, 2, 0.0, 45.0).unwrap();
    assert_eq!(proj_x.axes.frames, 2);
    assert!(proj_x
        .plane(0, 0, 0)
        .unwrap()
        .sample(1, 1)
        .unwrap()
        .intensity()
        .is_finite());

    // 4. Eight-connected vs four-connected flood_fill.
    let mut diag = make_gray8_plane(
        3,
        3,
        vec![
            10, 0, 0, //
            0, 10, 0, //
            0, 0, 10,
        ],
    );
    let mut diag4 = diag.clone();
    flood_fill(&mut diag4, [0, 0], 0.0, false, [255, 255, 255]);
    assert_eq!(diag4.sample(0, 0).unwrap().intensity(), 255.0);
    assert_eq!(diag4.sample(1, 1).unwrap().intensity(), 10.0);

    flood_fill(&mut diag, [0, 0], 0.0, true, [255, 255, 255]);
    assert_eq!(diag.sample(2, 2).unwrap().intensity(), 255.0);

    // 5. Montage scaling & scale bar without calibration.
    let s = make_gray8_stack(
        4,
        4,
        vec![vec![100; 16], vec![200; 16]],
        Axes {
            channels: 1,
            slices: 2,
            frames: 1,
        },
    );
    let m = make_montage(&s, 2, 1, 0.5, 1, 1, 2, 1, false).unwrap();
    assert_eq!((m.width(), m.height()), (5, 2));
    assert_eq!(m.sample(2, 0).unwrap().intensity(), 0.0);
    assert_eq!(m.sample(3, 0).unwrap().intensity(), 200.0);

    let mut uncal = Plane::blank(60, 40, PixelType::Gray8, 0).unwrap();
    draw_scale_bar(
        &mut uncal,
        None,
        &ScaleBarOptions {
            width_units: 12.0,
            height_px: 3,
            font_scale: 1,
            color: [255, 255, 255],
            bg_color: None,
            location: Anchor::BottomLeft,
            hide_text: true,
        },
    );
    let lit: usize = (0..40)
        .flat_map(|y| (0..60).map(move |x| (x, y)))
        .filter(|&(x, y)| uncal.sample(x, y).unwrap().intensity() == 255.0)
        .count();
    assert_eq!(lit, 12 * 3);
}
