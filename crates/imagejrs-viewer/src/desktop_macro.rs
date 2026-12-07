//! Command registry, ImageJ macro parser/evaluator, extension runner, plugin scanner, and window layout helpers.

use imagejrs_core::{Plane, RectRoi, RoiMeasurement, Selection};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_MACRO_STEPS: usize = 10_000;
static TEMP_MANIFEST_SEQ: AtomicU64 = AtomicU64::new(0);

/// Metadata for one discoverable desktop command (used by `Find Commands...` and `List Shortcuts...`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandSpec {
    pub id: &'static str,
    pub menu_path: &'static str,
    pub name: &'static str,
    pub shortcut: &'static str,
}

macro_rules! cmd {
    ($id:expr, $path:expr, $name:expr, $key:expr) => {
        CommandSpec {
            id: $id,
            menu_path: $path,
            name: $name,
            shortcut: $key,
        }
    };
}

/// Complete registry of ImageJRS desktop commands across File, Edit, Image, Process, Analyze, Plugins, Window, and Help.
pub static COMMAND_REGISTRY: &[CommandSpec] = &[
    // --- File ---
    cmd!("file.new", "File > New > Image...", "Image...", "Ctrl+N"),
    cmd!(
        "file.new_text",
        "File > New > Text Window",
        "Text Window",
        ""
    ),
    cmd!("file.open", "File > Open...", "Open...", "Ctrl+O"),
    cmd!(
        "file.open_next",
        "File > Open Next",
        "Open Next",
        "Ctrl+Shift+O"
    ),
    cmd!("file.open_recent", "File > Open Recent", "Open Recent", ""),
    cmd!(
        "file.sample.blobs",
        "File > Open Samples > Blobs (25K)",
        "Blobs (25K)",
        ""
    ),
    cmd!(
        "file.sample.fluorescent_cells",
        "File > Open Samples > Fluorescent Cells",
        "Fluorescent Cells",
        ""
    ),
    cmd!(
        "file.sample.confocal",
        "File > Open Samples > Confocal Series (256x256x16)",
        "Confocal Series (256x256x16)",
        ""
    ),
    cmd!(
        "file.sample.m51",
        "File > Open Samples > M51 Galaxy (16-bit)",
        "M51 Galaxy (16-bit)",
        ""
    ),
    cmd!(
        "file.sample.gel",
        "File > Open Samples > Gel Lanes",
        "Gel Lanes",
        ""
    ),
    cmd!(
        "file.sample.hela",
        "File > Open Samples > HeLa Cells Hyperstack",
        "HeLa Cells Hyperstack",
        ""
    ),
    cmd!("file.sample.ramp", "File > Open Samples > Ramp", "Ramp", ""),
    cmd!(
        "file.sample.color_wheel",
        "File > Open Samples > Color Wheel",
        "Color Wheel",
        ""
    ),
    cmd!(
        "file.sample.test_chart",
        "File > Open Samples > Test Chart",
        "Test Chart",
        ""
    ),
    cmd!(
        "file.sample.mandelbrot",
        "File > Open Samples > Mandelbrot Set",
        "Mandelbrot Set",
        ""
    ),
    cmd!(
        "file.import.sequence",
        "File > Import > Image Sequence...",
        "Image Sequence...",
        ""
    ),
    cmd!("file.import.raw", "File > Import > Raw...", "Raw...", ""),
    cmd!(
        "file.import.text",
        "File > Import > Text Image...",
        "Text Image...",
        ""
    ),
    cmd!("file.import.lut", "File > Import > LUT...", "LUT...", ""),
    cmd!("file.close", "File > Close", "Close", "Ctrl+W"),
    cmd!("file.close_all", "File > Close All", "Close All", ""),
    cmd!("file.save", "File > Save", "Save", "Ctrl+S"),
    cmd!(
        "file.save_as.tiff",
        "File > Save As > Tiff...",
        "Tiff...",
        ""
    ),
    cmd!(
        "file.save_as.stack_tiff",
        "File > Save As > Tiff (Stack)...",
        "Tiff (Stack)...",
        ""
    ),
    cmd!("file.save_as.png", "File > Save As > PNG...", "PNG...", ""),
    cmd!(
        "file.save_as.jpeg",
        "File > Save As > Jpeg...",
        "Jpeg...",
        ""
    ),
    cmd!("file.save_as.bmp", "File > Save As > BMP...", "BMP...", ""),
    cmd!("file.save_as.gif", "File > Save As > Gif...", "Gif...", ""),
    cmd!(
        "file.save_as.raw",
        "File > Save As > Raw Data...",
        "Raw Data...",
        ""
    ),
    cmd!(
        "file.save_as.text",
        "File > Save As > Text Image...",
        "Text Image...",
        ""
    ),
    cmd!("file.save_as.lut", "File > Save As > LUT...", "LUT...", ""),
    cmd!(
        "file.save_as.measurements",
        "File > Save As > Measurements...",
        "Measurements...",
        ""
    ),
    cmd!(
        "file.save_as.selection",
        "File > Save As > Selection...",
        "Selection...",
        ""
    ),
    cmd!(
        "file.open_session",
        "File > Open Session...",
        "Open Session...",
        ""
    ),
    cmd!(
        "file.save_session",
        "File > Save Session...",
        "Save Session...",
        ""
    ),
    cmd!(
        "file.export_roi_csv",
        "File > Export ROI CSV...",
        "Export ROI CSV...",
        ""
    ),
    cmd!("file.revert", "File > Revert", "Revert", ""),
    cmd!(
        "file.page_setup",
        "File > Page Setup...",
        "Page Setup...",
        ""
    ),
    cmd!("file.print", "File > Print...", "Print...", "Ctrl+P"),
    cmd!("file.quit", "File > Quit", "Quit", ""),
    // --- Edit ---
    cmd!("edit.undo", "Edit > Undo", "Undo", "Ctrl+Z"),
    cmd!("edit.redo", "Edit > Redo", "Redo", "Ctrl+Y"),
    cmd!("edit.cut", "Edit > Cut", "Cut", "Ctrl+X"),
    cmd!("edit.copy", "Edit > Copy", "Copy", "Ctrl+C"),
    cmd!(
        "edit.copy_to_system",
        "Edit > Copy to System",
        "Copy to System",
        "Ctrl+Shift+C"
    ),
    cmd!("edit.paste", "Edit > Paste", "Paste", "Ctrl+V"),
    cmd!(
        "edit.paste_control",
        "Edit > Paste Control...",
        "Paste Control...",
        ""
    ),
    cmd!("edit.clear", "Edit > Clear", "Clear", ""),
    cmd!(
        "edit.clear_outside",
        "Edit > Clear Outside",
        "Clear Outside",
        ""
    ),
    cmd!("edit.fill", "Edit > Fill", "Fill", "Ctrl+F"),
    cmd!("edit.draw", "Edit > Draw", "Draw", "Ctrl+D"),
    cmd!("edit.invert", "Edit > Invert", "Invert", "Ctrl+Shift+I"),
    cmd!(
        "edit.selection.all",
        "Edit > Selection > Select All",
        "Select All",
        "Ctrl+A"
    ),
    cmd!(
        "edit.selection.none",
        "Edit > Selection > Select None",
        "Select None",
        "Ctrl+Shift+A"
    ),
    cmd!(
        "edit.selection.restore",
        "Edit > Selection > Restore Selection",
        "Restore Selection",
        "Ctrl+Shift+E"
    ),
    cmd!(
        "edit.selection.fit_spline",
        "Edit > Selection > Fit Spline",
        "Fit Spline",
        ""
    ),
    cmd!(
        "edit.selection.fit_circle",
        "Edit > Selection > Fit Circle",
        "Fit Circle",
        ""
    ),
    cmd!(
        "edit.selection.fit_ellipse",
        "Edit > Selection > Fit Ellipse",
        "Fit Ellipse",
        ""
    ),
    cmd!(
        "edit.selection.convex_hull",
        "Edit > Selection > Convex Hull",
        "Convex Hull",
        ""
    ),
    cmd!(
        "edit.selection.enlarge",
        "Edit > Selection > Enlarge...",
        "Enlarge...",
        ""
    ),
    cmd!(
        "edit.selection.make_band",
        "Edit > Selection > Make Band...",
        "Make Band...",
        ""
    ),
    cmd!(
        "edit.selection.make_inverse",
        "Edit > Selection > Make Inverse",
        "Make Inverse",
        ""
    ),
    cmd!(
        "edit.selection.rotate",
        "Edit > Selection > Rotate...",
        "Rotate...",
        ""
    ),
    cmd!(
        "edit.selection.scale",
        "Edit > Selection > Scale...",
        "Scale...",
        ""
    ),
    cmd!(
        "edit.selection.create_mask",
        "Edit > Selection > Create Mask",
        "Create Mask",
        ""
    ),
    cmd!(
        "edit.selection.create_selection",
        "Edit > Selection > Create Selection",
        "Create Selection",
        ""
    ),
    cmd!(
        "edit.selection.properties",
        "Edit > Selection > Properties...",
        "Properties...",
        ""
    ),
    cmd!(
        "edit.selection.add_to_manager",
        "Edit > Selection > Add to Manager",
        "Add to Manager",
        "T"
    ),
    cmd!(
        "edit.options.line_width",
        "Edit > Options > Line Width...",
        "Line Width...",
        ""
    ),
    cmd!(
        "edit.options.io",
        "Edit > Options > Input/Output...",
        "Input/Output...",
        ""
    ),
    cmd!(
        "edit.options.fonts",
        "Edit > Options > Fonts...",
        "Fonts...",
        ""
    ),
    cmd!(
        "edit.options.profile_plot",
        "Edit > Options > Profile Plot Options...",
        "Profile Plot Options...",
        ""
    ),
    cmd!(
        "edit.options.point_tool",
        "Edit > Options > Point Tool...",
        "Point Tool...",
        ""
    ),
    cmd!(
        "edit.options.wand_tool",
        "Edit > Options > Wand Tool...",
        "Wand Tool...",
        ""
    ),
    cmd!(
        "edit.options.colors",
        "Edit > Options > Colors...",
        "Colors...",
        ""
    ),
    cmd!(
        "edit.options.appearance",
        "Edit > Options > Appearance...",
        "Appearance...",
        ""
    ),
    cmd!(
        "edit.options.conversions",
        "Edit > Options > Conversions...",
        "Conversions...",
        ""
    ),
    cmd!(
        "edit.options.memory",
        "Edit > Options > Memory & Threads...",
        "Memory & Threads...",
        ""
    ),
    cmd!(
        "edit.options.misc",
        "Edit > Options > Misc...",
        "Misc...",
        ""
    ),
    // --- Image ---
    cmd!("image.type.8bit", "Image > Type > 8-bit", "8-bit", ""),
    cmd!("image.type.16bit", "Image > Type > 16-bit", "16-bit", ""),
    cmd!("image.type.32bit", "Image > Type > 32-bit", "32-bit", ""),
    cmd!(
        "image.type.rgb",
        "Image > Type > RGB Color",
        "RGB Color",
        ""
    ),
    cmd!(
        "image.type.rgb_stack",
        "Image > Type > RGB Stack",
        "RGB Stack",
        ""
    ),
    cmd!(
        "image.type.hsb_stack",
        "Image > Type > HSB Stack",
        "HSB Stack",
        ""
    ),
    cmd!(
        "image.adjust.bc",
        "Image > Adjust > Brightness/Contrast...",
        "Brightness/Contrast...",
        "Shift+C"
    ),
    cmd!(
        "image.adjust.wl",
        "Image > Adjust > Window/Level...",
        "Window/Level...",
        ""
    ),
    cmd!(
        "image.adjust.color_balance",
        "Image > Adjust > Color Balance...",
        "Color Balance...",
        ""
    ),
    cmd!(
        "image.adjust.threshold",
        "Image > Adjust > Threshold...",
        "Threshold...",
        "Ctrl+Shift+T"
    ),
    cmd!(
        "image.adjust.color_threshold",
        "Image > Adjust > Color Threshold...",
        "Color Threshold...",
        ""
    ),
    cmd!(
        "image.adjust.size",
        "Image > Adjust > Size...",
        "Size...",
        ""
    ),
    cmd!(
        "image.adjust.canvas_size",
        "Image > Adjust > Canvas Size...",
        "Canvas Size...",
        ""
    ),
    cmd!(
        "image.show_info",
        "Image > Show Info...",
        "Show Info...",
        "Ctrl+I"
    ),
    cmd!(
        "image.properties",
        "Image > Properties...",
        "Properties...",
        "Ctrl+Shift+P"
    ),
    cmd!(
        "image.color.split_channels",
        "Image > Color > Split Channels",
        "Split Channels",
        ""
    ),
    cmd!(
        "image.color.merge_channels",
        "Image > Color > Merge Channels...",
        "Merge Channels...",
        ""
    ),
    cmd!(
        "image.color.arrange_channels",
        "Image > Color > Arrange Channels...",
        "Arrange Channels...",
        ""
    ),
    cmd!(
        "image.color.channels_tool",
        "Image > Color > Channels Tool...",
        "Channels Tool...",
        "Ctrl+Shift+Z"
    ),
    cmd!(
        "image.color.stack_to_rgb",
        "Image > Color > Stack to RGB",
        "Stack to RGB",
        ""
    ),
    cmd!(
        "image.color.make_composite",
        "Image > Color > Make Composite",
        "Make Composite",
        ""
    ),
    cmd!(
        "image.stacks.add_slice",
        "Image > Stacks > Add Slice",
        "Add Slice",
        ""
    ),
    cmd!(
        "image.stacks.delete_slice",
        "Image > Stacks > Delete Slice",
        "Delete Slice",
        ""
    ),
    cmd!(
        "image.stacks.next_slice",
        "Image > Stacks > Next Slice",
        "Next Slice",
        "]"
    ),
    cmd!(
        "image.stacks.prev_slice",
        "Image > Stacks > Previous Slice",
        "Previous Slice",
        "["
    ),
    cmd!(
        "image.stacks.set_slice",
        "Image > Stacks > Set Slice...",
        "Set Slice...",
        ""
    ),
    cmd!(
        "image.stacks.images_to_stack",
        "Image > Stacks > Images to Stack",
        "Images to Stack",
        ""
    ),
    cmd!(
        "image.stacks.stack_to_images",
        "Image > Stacks > Stack to Images",
        "Stack to Images",
        ""
    ),
    cmd!(
        "image.stacks.make_montage",
        "Image > Stacks > Make Montage...",
        "Make Montage...",
        ""
    ),
    cmd!(
        "image.stacks.reslice",
        "Image > Stacks > Reslice [/]...",
        "Reslice [/]...",
        "/"
    ),
    cmd!(
        "image.stacks.orthogonal",
        "Image > Stacks > Orthogonal Views",
        "Orthogonal Views",
        "Ctrl+Shift+H"
    ),
    cmd!(
        "image.stacks.z_project",
        "Image > Stacks > Z Project...",
        "Z Project...",
        ""
    ),
    cmd!(
        "image.stacks.z_project_max",
        "Image > Stacks > Z Project (Max Intensity)",
        "Z Project (Max Intensity)",
        ""
    ),
    cmd!(
        "image.stacks.3d_project",
        "Image > Stacks > 3D Project...",
        "3D Project...",
        ""
    ),
    cmd!(
        "image.stacks.plot_z_profile",
        "Image > Stacks > Plot Z-axis Profile",
        "Plot Z-axis Profile",
        ""
    ),
    cmd!(
        "image.stacks.tools.combine",
        "Image > Stacks > Tools > Combine...",
        "Combine...",
        ""
    ),
    cmd!(
        "image.stacks.tools.concatenate",
        "Image > Stacks > Tools > Concatenate...",
        "Concatenate...",
        ""
    ),
    cmd!(
        "image.stacks.tools.slice_remover",
        "Image > Stacks > Tools > Slice Remover...",
        "Slice Remover...",
        ""
    ),
    cmd!(
        "image.stacks.tools.reverse",
        "Image > Stacks > Tools > Reverse",
        "Reverse",
        ""
    ),
    cmd!(
        "image.stacks.anim.start",
        "Image > Stacks > Animation > Start Animation",
        "Start Animation",
        "\\"
    ),
    cmd!(
        "image.stacks.anim.stop",
        "Image > Stacks > Animation > Stop Animation",
        "Stop Animation",
        ""
    ),
    cmd!(
        "image.stacks.anim.options",
        "Image > Stacks > Animation > Animation Options...",
        "Animation Options...",
        ""
    ),
    cmd!(
        "image.hyperstacks.stack_to_hyper",
        "Image > Hyperstacks > Stack to Hyperstack...",
        "Stack to Hyperstack...",
        ""
    ),
    cmd!(
        "image.hyperstacks.hyper_to_stack",
        "Image > Hyperstacks > Hyperstack to Stack",
        "Hyperstack to Stack",
        ""
    ),
    cmd!(
        "image.hyperstacks.reorder",
        "Image > Hyperstacks > Re-order Hyperstack...",
        "Re-order Hyperstack...",
        ""
    ),
    cmd!(
        "image.hyperstacks.reduce",
        "Image > Hyperstacks > Reduce Dimensionality...",
        "Reduce Dimensionality...",
        ""
    ),
    cmd!("image.crop", "Image > Crop", "Crop", ""),
    cmd!(
        "image.duplicate",
        "Image > Duplicate...",
        "Duplicate...",
        "Ctrl+Shift+D"
    ),
    cmd!("image.rename", "Image > Rename...", "Rename...", ""),
    cmd!("image.scale", "Image > Scale...", "Scale...", "Ctrl+E"),
    cmd!(
        "image.translate",
        "Image > Translate...",
        "Translate...",
        ""
    ),
    cmd!(
        "image.transform.flip_h",
        "Image > Transform > Flip Horizontally",
        "Flip Horizontally",
        ""
    ),
    cmd!(
        "image.transform.flip_v",
        "Image > Transform > Flip Vertically",
        "Flip Vertically",
        ""
    ),
    cmd!(
        "image.transform.flip_z",
        "Image > Transform > Flip Z",
        "Flip Z",
        ""
    ),
    cmd!(
        "image.transform.rot_90_r",
        "Image > Transform > Rotate 90 Degrees Right",
        "Rotate 90 Degrees Right",
        ""
    ),
    cmd!(
        "image.transform.rot_90_l",
        "Image > Transform > Rotate 90 Degrees Left",
        "Rotate 90 Degrees Left",
        ""
    ),
    cmd!(
        "image.transform.rotate",
        "Image > Transform > Rotate...",
        "Rotate...",
        ""
    ),
    cmd!(
        "image.transform.bin",
        "Image > Transform > Bin...",
        "Bin...",
        ""
    ),
    cmd!("image.zoom.in", "Image > Zoom > In", "In", "+"),
    cmd!("image.zoom.out", "Image > Zoom > Out", "Out", "-"),
    cmd!(
        "image.zoom.original",
        "Image > Zoom > Original Scale",
        "Original Scale",
        "Ctrl+4"
    ),
    cmd!(
        "image.zoom.100",
        "Image > Zoom > View 100%",
        "View 100%",
        "Ctrl+5"
    ),
    cmd!(
        "image.zoom.to_selection",
        "Image > Zoom > To Selection",
        "To Selection",
        ""
    ),
    cmd!(
        "image.zoom.fit",
        "Image > Zoom > Fit to Window",
        "Fit to Window",
        ""
    ),
    cmd!("image.zoom.set", "Image > Zoom > Set...", "Set...", ""),
    cmd!(
        "image.overlay.add_selection",
        "Image > Overlay > Add Selection...",
        "Add Selection...",
        "Ctrl+B"
    ),
    cmd!(
        "image.overlay.add_image",
        "Image > Overlay > Add Image...",
        "Add Image...",
        ""
    ),
    cmd!(
        "image.overlay.hide",
        "Image > Overlay > Hide Overlay",
        "Hide Overlay",
        ""
    ),
    cmd!(
        "image.overlay.show",
        "Image > Overlay > Show Overlay",
        "Show Overlay",
        ""
    ),
    cmd!(
        "image.overlay.from_roi_mgr",
        "Image > Overlay > From ROI Manager",
        "From ROI Manager",
        ""
    ),
    cmd!(
        "image.overlay.to_roi_mgr",
        "Image > Overlay > To ROI Manager",
        "To ROI Manager",
        ""
    ),
    cmd!(
        "image.overlay.remove",
        "Image > Overlay > Remove Overlay",
        "Remove Overlay",
        ""
    ),
    cmd!(
        "image.overlay.flatten",
        "Image > Overlay > Flatten",
        "Flatten",
        "Ctrl+Shift+F"
    ),
    cmd!(
        "image.overlay.labels",
        "Image > Overlay > Labels...",
        "Labels...",
        ""
    ),
    cmd!(
        "image.lut.grays",
        "Image > Lookup Tables > Grays",
        "Grays",
        ""
    ),
    cmd!(
        "image.lut.invert",
        "Image > Lookup Tables > Invert LUT",
        "Invert LUT",
        ""
    ),
    cmd!("image.lut.fire", "Image > Lookup Tables > Fire", "Fire", ""),
    cmd!("image.lut.red", "Image > Lookup Tables > Red", "Red", ""),
    cmd!(
        "image.lut.green",
        "Image > Lookup Tables > Green",
        "Green",
        ""
    ),
    cmd!("image.lut.blue", "Image > Lookup Tables > Blue", "Blue", ""),
    cmd!("image.lut.cyan", "Image > Lookup Tables > Cyan", "Cyan", ""),
    cmd!(
        "image.lut.magenta",
        "Image > Lookup Tables > Magenta",
        "Magenta",
        ""
    ),
    cmd!(
        "image.lut.yellow",
        "Image > Lookup Tables > Yellow",
        "Yellow",
        ""
    ),
    cmd!("image.lut.ice", "Image > Lookup Tables > Ice", "Ice", ""),
    cmd!(
        "image.lut.spectrum",
        "Image > Lookup Tables > Spectrum",
        "Spectrum",
        ""
    ),
    cmd!(
        "image.lut.rgb332",
        "Image > Lookup Tables > RGB 3-3-2",
        "RGB 3-3-2",
        ""
    ),
    cmd!(
        "image.lut.redgreen",
        "Image > Lookup Tables > Red/Green",
        "Red/Green",
        ""
    ),
    cmd!(
        "image.lut.cyan_hot",
        "Image > Lookup Tables > Cyan Hot",
        "Cyan Hot",
        ""
    ),
    cmd!(
        "image.lut.magenta_hot",
        "Image > Lookup Tables > Magenta Hot",
        "Magenta Hot",
        ""
    ),
    cmd!(
        "image.lut.orange_hot",
        "Image > Lookup Tables > Orange Hot",
        "Orange Hot",
        ""
    ),
    cmd!(
        "image.lut.yellow_hot",
        "Image > Lookup Tables > Yellow Hot",
        "Yellow Hot",
        ""
    ),
    cmd!("image.lut.hilo", "Image > Lookup Tables > HiLo", "HiLo", ""),
    cmd!(
        "image.lut.physics",
        "Image > Lookup Tables > Physics",
        "Physics",
        ""
    ),
    cmd!(
        "image.lut.thermal",
        "Image > Lookup Tables > Thermal",
        "Thermal",
        ""
    ),
    cmd!(
        "image.lut.viridis",
        "Image > Lookup Tables > Viridis",
        "Viridis",
        ""
    ),
    cmd!(
        "image.lut.magma",
        "Image > Lookup Tables > Magma",
        "Magma",
        ""
    ),
    cmd!(
        "image.lut.inferno",
        "Image > Lookup Tables > Inferno",
        "Inferno",
        ""
    ),
    cmd!(
        "image.lut.plasma",
        "Image > Lookup Tables > Plasma",
        "Plasma",
        ""
    ),
    cmd!(
        "image.lut.turbo",
        "Image > Lookup Tables > Turbo",
        "Turbo",
        ""
    ),
    cmd!(
        "image.lut.glasbey",
        "Image > Lookup Tables > Glasbey",
        "Glasbey",
        ""
    ),
    cmd!(
        "image.lut.show_lut",
        "Image > Lookup Tables > Show LUT",
        "Show LUT",
        ""
    ),
    // --- Process ---
    cmd!(
        "process.smooth",
        "Process > Smooth",
        "Smooth",
        "Ctrl+Shift+S"
    ),
    cmd!("process.sharpen", "Process > Sharpen", "Sharpen", ""),
    cmd!(
        "process.find_edges",
        "Process > Find Edges",
        "Find Edges",
        ""
    ),
    cmd!(
        "process.find_maxima",
        "Process > Find Maxima...",
        "Find Maxima...",
        ""
    ),
    cmd!(
        "process.enhance_contrast",
        "Process > Enhance Contrast...",
        "Enhance Contrast...",
        ""
    ),
    cmd!(
        "process.noise.add",
        "Process > Noise > Add Noise",
        "Add Noise",
        ""
    ),
    cmd!(
        "process.noise.add_specified",
        "Process > Noise > Add Specified Noise...",
        "Add Specified Noise...",
        ""
    ),
    cmd!(
        "process.noise.salt_pepper",
        "Process > Noise > Salt and Pepper",
        "Salt and Pepper",
        ""
    ),
    cmd!(
        "process.noise.despeckle",
        "Process > Noise > Despeckle",
        "Despeckle",
        ""
    ),
    cmd!(
        "process.noise.remove_outliers",
        "Process > Noise > Remove Outliers...",
        "Remove Outliers...",
        ""
    ),
    cmd!(
        "process.noise.remove_nans",
        "Process > Noise > Remove NaNs...",
        "Remove NaNs...",
        ""
    ),
    cmd!(
        "process.shadows.north",
        "Process > Shadows > North",
        "North",
        ""
    ),
    cmd!(
        "process.shadows.northeast",
        "Process > Shadows > Northeast",
        "Northeast",
        ""
    ),
    cmd!(
        "process.shadows.east",
        "Process > Shadows > East",
        "East",
        ""
    ),
    cmd!(
        "process.shadows.southeast",
        "Process > Shadows > Southeast",
        "Southeast",
        ""
    ),
    cmd!(
        "process.shadows.south",
        "Process > Shadows > South",
        "South",
        ""
    ),
    cmd!(
        "process.shadows.southwest",
        "Process > Shadows > Southwest",
        "Southwest",
        ""
    ),
    cmd!(
        "process.shadows.west",
        "Process > Shadows > West",
        "West",
        ""
    ),
    cmd!(
        "process.shadows.northwest",
        "Process > Shadows > Northwest",
        "Northwest",
        ""
    ),
    cmd!(
        "process.binary.make_binary",
        "Process > Binary > Make Binary",
        "Make Binary",
        ""
    ),
    cmd!(
        "process.binary.convert_to_mask",
        "Process > Binary > Convert to Mask",
        "Convert to Mask",
        ""
    ),
    cmd!(
        "process.binary.erode",
        "Process > Binary > Erode",
        "Erode",
        ""
    ),
    cmd!(
        "process.binary.dilate",
        "Process > Binary > Dilate",
        "Dilate",
        ""
    ),
    cmd!("process.binary.open", "Process > Binary > Open", "Open", ""),
    cmd!(
        "process.binary.close",
        "Process > Binary > Close",
        "Close",
        ""
    ),
    cmd!(
        "process.binary.outline",
        "Process > Binary > Outline",
        "Outline",
        ""
    ),
    cmd!(
        "process.binary.fill_holes",
        "Process > Binary > Fill Holes",
        "Fill Holes",
        ""
    ),
    cmd!(
        "process.binary.skeletonize",
        "Process > Binary > Skeletonize",
        "Skeletonize",
        ""
    ),
    cmd!(
        "process.binary.distance_map",
        "Process > Binary > Distance Map",
        "Distance Map",
        ""
    ),
    cmd!(
        "process.binary.ultimate_points",
        "Process > Binary > Ultimate Points",
        "Ultimate Points",
        ""
    ),
    cmd!(
        "process.binary.watershed",
        "Process > Binary > Watershed",
        "Watershed",
        ""
    ),
    cmd!(
        "process.binary.voronoi",
        "Process > Binary > Voronoi",
        "Voronoi",
        ""
    ),
    cmd!(
        "process.binary.options",
        "Process > Binary > Options...",
        "Options...",
        ""
    ),
    cmd!("process.math.add", "Process > Math > Add...", "Add...", ""),
    cmd!(
        "process.math.subtract",
        "Process > Math > Subtract...",
        "Subtract...",
        ""
    ),
    cmd!(
        "process.math.multiply",
        "Process > Math > Multiply...",
        "Multiply...",
        ""
    ),
    cmd!(
        "process.math.divide",
        "Process > Math > Divide...",
        "Divide...",
        ""
    ),
    cmd!("process.math.and", "Process > Math > AND...", "AND...", ""),
    cmd!("process.math.or", "Process > Math > OR...", "OR...", ""),
    cmd!("process.math.xor", "Process > Math > XOR...", "XOR...", ""),
    cmd!("process.math.min", "Process > Math > Min...", "Min...", ""),
    cmd!("process.math.max", "Process > Math > Max...", "Max...", ""),
    cmd!(
        "process.math.gamma",
        "Process > Math > Gamma...",
        "Gamma...",
        ""
    ),
    cmd!("process.math.set", "Process > Math > Set...", "Set...", ""),
    cmd!("process.math.log", "Process > Math > Log", "Log", ""),
    cmd!("process.math.exp", "Process > Math > Exp", "Exp", ""),
    cmd!(
        "process.math.square",
        "Process > Math > Square",
        "Square",
        ""
    ),
    cmd!(
        "process.math.sqrt",
        "Process > Math > Square Root",
        "Square Root",
        ""
    ),
    cmd!("process.math.abs", "Process > Math > Abs", "Abs", ""),
    cmd!(
        "process.math.reciprocal",
        "Process > Math > Reciprocal",
        "Reciprocal",
        ""
    ),
    cmd!(
        "process.math.nan_bg",
        "Process > Math > NaN Background",
        "NaN Background",
        ""
    ),
    cmd!(
        "process.math.macro",
        "Process > Math > Macro...",
        "Macro...",
        ""
    ),
    cmd!("process.fft.fft", "Process > FFT > FFT", "FFT", ""),
    cmd!(
        "process.fft.inverse",
        "Process > FFT > Inverse FFT",
        "Inverse FFT",
        ""
    ),
    cmd!(
        "process.fft.bandpass",
        "Process > FFT > Bandpass Filter...",
        "Bandpass Filter...",
        ""
    ),
    cmd!(
        "process.fft.custom",
        "Process > FFT > Custom Filter...",
        "Custom Filter...",
        ""
    ),
    cmd!(
        "process.fft.fd_math",
        "Process > FFT > FD Math...",
        "FD Math...",
        ""
    ),
    cmd!(
        "process.fft.swap_quadrants",
        "Process > FFT > Swap Quadrants",
        "Swap Quadrants",
        ""
    ),
    cmd!(
        "process.filters.convolve",
        "Process > Filters > Convolve...",
        "Convolve...",
        ""
    ),
    cmd!(
        "process.filters.gaussian",
        "Process > Filters > Gaussian Blur...",
        "Gaussian Blur...",
        ""
    ),
    cmd!(
        "process.filters.median",
        "Process > Filters > Median...",
        "Median...",
        ""
    ),
    cmd!(
        "process.filters.mean",
        "Process > Filters > Mean...",
        "Mean...",
        ""
    ),
    cmd!(
        "process.filters.min",
        "Process > Filters > Minimum...",
        "Minimum...",
        ""
    ),
    cmd!(
        "process.filters.max",
        "Process > Filters > Maximum...",
        "Maximum...",
        ""
    ),
    cmd!(
        "process.filters.variance",
        "Process > Filters > Variance...",
        "Variance...",
        ""
    ),
    cmd!(
        "process.filters.unsharp",
        "Process > Filters > Unsharp Mask...",
        "Unsharp Mask...",
        ""
    ),
    cmd!(
        "process.filters.top_hat",
        "Process > Filters > Top Hat...",
        "Top Hat...",
        ""
    ),
    cmd!(
        "process.filters.kuwahara",
        "Process > Filters > Kuwahara Filter...",
        "Kuwahara Filter...",
        ""
    ),
    cmd!(
        "process.filters.log",
        "Process > Filters > LoG...",
        "LoG...",
        ""
    ),
    cmd!(
        "process.filters.dog",
        "Process > Filters > DoG...",
        "DoG...",
        ""
    ),
    cmd!(
        "process.filters.bilateral",
        "Process > Filters > Bilateral Filter...",
        "Bilateral Filter...",
        ""
    ),
    cmd!(
        "process.filters.clahe",
        "Process > Filters > Enhance Local Contrast (CLAHE)...",
        "Enhance Local Contrast (CLAHE)...",
        ""
    ),
    cmd!(
        "process.filters.anisotropic",
        "Process > Filters > Anisotropic Diffusion...",
        "Anisotropic Diffusion...",
        ""
    ),
    cmd!(
        "process.batch.macro",
        "Process > Batch > Macro...",
        "Macro...",
        ""
    ),
    cmd!(
        "process.batch.convert",
        "Process > Batch > Convert...",
        "Convert...",
        ""
    ),
    cmd!(
        "process.batch.measure",
        "Process > Batch > Measure...",
        "Measure...",
        ""
    ),
    cmd!(
        "process.image_calculator",
        "Process > Image Calculator...",
        "Image Calculator...",
        ""
    ),
    cmd!(
        "process.subtract_background",
        "Process > Subtract Background...",
        "Subtract Background...",
        ""
    ),
    cmd!(
        "process.repeat_command",
        "Process > Repeat Command",
        "Repeat Command",
        "Ctrl+R"
    ),
    // --- Analyze ---
    cmd!("analyze.measure", "Analyze > Measure", "Measure", "Ctrl+M"),
    cmd!(
        "analyze.particles",
        "Analyze > Analyze Particles...",
        "Analyze Particles...",
        ""
    ),
    cmd!("analyze.summarize", "Analyze > Summarize", "Summarize", ""),
    cmd!(
        "analyze.clear_results",
        "Analyze > Clear Results",
        "Clear Results",
        ""
    ),
    cmd!(
        "analyze.distribution",
        "Analyze > Distribution...",
        "Distribution...",
        ""
    ),
    cmd!("analyze.label", "Analyze > Label", "Label", ""),
    cmd!(
        "analyze.set_measurements",
        "Analyze > Set Measurements...",
        "Set Measurements...",
        ""
    ),
    cmd!(
        "analyze.set_scale",
        "Analyze > Set Scale...",
        "Set Scale...",
        ""
    ),
    cmd!(
        "analyze.calibrate",
        "Analyze > Calibrate...",
        "Calibrate...",
        ""
    ),
    cmd!(
        "analyze.histogram",
        "Analyze > Histogram",
        "Histogram",
        "Ctrl+H"
    ),
    cmd!(
        "analyze.plot_profile",
        "Analyze > Plot Profile",
        "Plot Profile",
        "Ctrl+K"
    ),
    cmd!(
        "analyze.surface_plot",
        "Analyze > Surface Plot...",
        "Surface Plot...",
        ""
    ),
    cmd!(
        "analyze.gels.first_lane",
        "Analyze > Gels > Select First Lane",
        "Select First Lane",
        "Ctrl+1"
    ),
    cmd!(
        "analyze.gels.next_lane",
        "Analyze > Gels > Select Next Lane",
        "Select Next Lane",
        "Ctrl+2"
    ),
    cmd!(
        "analyze.gels.plot_lanes",
        "Analyze > Gels > Plot Lanes",
        "Plot Lanes",
        "Ctrl+3"
    ),
    cmd!(
        "analyze.gels.label_peaks",
        "Analyze > Gels > Label Peaks",
        "Label Peaks",
        ""
    ),
    cmd!(
        "analyze.tools.roi_manager",
        "Analyze > Tools > ROI Manager...",
        "ROI Manager...",
        ""
    ),
    cmd!(
        "analyze.tools.add_roi",
        "Analyze > Tools > Add to Manager",
        "Add to Manager",
        "T"
    ),
    cmd!(
        "analyze.tools.cal_bar",
        "Analyze > Tools > Calibration Bar...",
        "Calibration Bar...",
        ""
    ),
    cmd!(
        "analyze.tools.scale_bar",
        "Analyze > Tools > Scale Bar...",
        "Scale Bar...",
        ""
    ),
    cmd!(
        "analyze.tools.grid",
        "Analyze > Tools > Grid...",
        "Grid...",
        ""
    ),
    cmd!(
        "analyze.tools.pixel_inspector",
        "Analyze > Tools > Pixel Inspector",
        "Pixel Inspector",
        ""
    ),
    cmd!(
        "analyze.tools.cell_counter",
        "Analyze > Tools > Cell Counter...",
        "Cell Counter...",
        ""
    ),
    cmd!(
        "analyze.tools.sync_windows",
        "Analyze > Tools > Synchronize Windows",
        "Synchronize Windows",
        ""
    ),
    cmd!(
        "analyze.tools.colocalization",
        "Analyze > Tools > Colocalization...",
        "Colocalization...",
        ""
    ),
    // --- Plugins ---
    cmd!(
        "plugins.macros.run",
        "Plugins > Macros > Run...",
        "Run...",
        ""
    ),
    cmd!(
        "plugins.macros.record",
        "Plugins > Macros > Record...",
        "Record...",
        ""
    ),
    cmd!(
        "plugins.macros.edit",
        "Plugins > Macros > Edit...",
        "Edit...",
        ""
    ),
    cmd!(
        "plugins.macros.install",
        "Plugins > Macros > Install...",
        "Install...",
        ""
    ),
    cmd!(
        "plugins.macros.startup",
        "Plugins > Macros > Startup Macros...",
        "Startup Macros...",
        ""
    ),
    cmd!(
        "plugins.utilities.find_commands",
        "Plugins > Utilities > Find Commands...",
        "Find Commands...",
        "Ctrl+L"
    ),
    cmd!(
        "plugins.utilities.list_shortcuts",
        "Plugins > Utilities > List Shortcuts...",
        "List Shortcuts...",
        ""
    ),
    cmd!(
        "plugins.utilities.monitor_memory",
        "Plugins > Utilities > Monitor Memory...",
        "Monitor Memory...",
        ""
    ),
    cmd!(
        "plugins.utilities.reset",
        "Plugins > Utilities > Reset...",
        "Reset...",
        ""
    ),
    cmd!(
        "plugins.utilities.properties",
        "Plugins > Utilities > ImageJ Properties...",
        "ImageJ Properties...",
        ""
    ),
    cmd!("plugins.new.macro", "Plugins > New > Macro", "Macro", ""),
    cmd!(
        "plugins.new.extension",
        "Plugins > New > Extension Manifest",
        "Extension Manifest",
        ""
    ),
    cmd!("plugins.install", "Plugins > Install...", "Install...", ""),
    cmd!(
        "plugins.run_extension",
        "Plugins > Run Extension Manifest...",
        "Run Extension Manifest...",
        ""
    ),
    cmd!(
        "plugins.shortcuts.add",
        "Plugins > Shortcuts > Add Shortcut...",
        "Add Shortcut...",
        ""
    ),
    cmd!(
        "plugins.shortcuts.remove",
        "Plugins > Shortcuts > Remove Shortcut...",
        "Remove Shortcut...",
        ""
    ),
    // --- Window ---
    cmd!("window.show_all", "Window > Show All", "Show All", ""),
    cmd!(
        "window.main_window",
        "Window > Main Window",
        "Main Window",
        ""
    ),
    cmd!("window.cascade", "Window > Cascade", "Cascade", ""),
    cmd!("window.tile", "Window > Tile", "Tile", ""),
    cmd!("window.put_behind", "Window > Put Behind", "Put Behind", ""),
    cmd!("window.results", "Window > Results", "Results", ""),
    cmd!("window.log", "Window > Log", "Log", ""),
    // --- Help ---
    cmd!(
        "help.docs",
        "Help > ImageJRS Documentation",
        "ImageJRS Documentation",
        ""
    ),
    cmd!(
        "help.macro_functions",
        "Help > Macro Functions...",
        "Macro Functions...",
        ""
    ),
    cmd!(
        "help.examples.norm_mean",
        "Help > Examples > Normalized Mean (Extension JSON)",
        "Normalized Mean (Extension JSON)",
        ""
    ),
    cmd!(
        "help.examples.blobs",
        "Help > Examples > Blobs Particle Workflow (Macro)",
        "Blobs Particle Workflow (Macro)",
        ""
    ),
    cmd!(
        "help.examples.batch_measure",
        "Help > Examples > Batch Threshold & Measure (Macro)",
        "Batch Threshold & Measure (Macro)",
        ""
    ),
    cmd!(
        "help.examples.line_profile",
        "Help > Examples > Line Profile Demo (Macro)",
        "Line Profile Demo (Macro)",
        ""
    ),
    cmd!("help.shortcuts", "Help > Shortcuts...", "Shortcuts...", ""),
    cmd!(
        "help.system_info",
        "Help > System Info...",
        "System Info...",
        ""
    ),
    cmd!(
        "help.about",
        "Help > About ImageJRS...",
        "About ImageJRS...",
        ""
    ),
];

/// Case-insensitive multi-token search over `COMMAND_REGISTRY` (name, menu path, id, shortcut).
pub fn search_commands(query: &str) -> Vec<&'static CommandSpec> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return COMMAND_REGISTRY.iter().collect();
    }
    let tokens: Vec<String> = trimmed
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .collect();
    let mut ranked: Vec<(u8, usize, &'static CommandSpec)> = Vec::new();
    for (idx, spec) in COMMAND_REGISTRY.iter().enumerate() {
        let name_lc = spec.name.to_ascii_lowercase();
        let path_lc = spec.menu_path.to_ascii_lowercase();
        let id_lc = spec.id.to_ascii_lowercase();
        let key_lc = spec.shortcut.to_ascii_lowercase();
        let matches_all = tokens.iter().all(|tok| {
            name_lc.contains(tok)
                || path_lc.contains(tok)
                || id_lc.contains(tok)
                || (!key_lc.is_empty() && key_lc.contains(tok))
        });
        if !matches_all {
            continue;
        }
        let q_lc = trimmed.to_ascii_lowercase();
        let rank = if name_lc == q_lc {
            0
        } else if name_lc.starts_with(&q_lc) {
            1
        } else if name_lc.contains(&q_lc) {
            2
        } else {
            3
        };
        ranked.push((rank, idx, spec));
    }
    ranked.sort_by_key(|&(rank, idx, _)| (rank, idx));
    ranked.into_iter().map(|(_, _, spec)| spec).collect()
}

/// Abstract syntax tree statements supported by the ImageJRS macro parser and evaluator.
#[derive(Clone, Debug, PartialEq)]
pub enum MacroStmt {
    Run {
        command: String,
        args: String,
    },
    Open(String),
    SaveAs {
        format: String,
        path: String,
    },
    MakeRect(u32, u32, u32, u32),
    MakeOval(u32, u32, u32, u32),
    MakeLine(u32, u32, u32, u32),
    MakePoint(u32, u32),
    SelectWindow(String),
    SetThreshold(f64, f64),
    SetMinAndMax(f64, f64),
    Print(String),
    Close,
    Assign {
        var: String,
        expr: String,
    },
    ForLoop {
        var: String,
        start: i64,
        limit: i64,
        step: i64,
        body: Vec<MacroStmt>,
    },
    If {
        cond: String,
        then_body: Vec<MacroStmt>,
        else_body: Vec<MacroStmt>,
    },
    AutomationLine(String),
}

/// Parse an ImageJ macro script (including `//`, `/* ... */`, `for`, `if/else`, built-ins, and `desktop_automation` lines).
pub fn parse_macro(src: &str) -> Result<Vec<MacroStmt>, String> {
    let cleaned = strip_comments_preserving_newlines(src)?;
    let mut parser = MacroParser {
        src: &cleaned,
        pos: 0,
    };
    let mut stmts = Vec::new();
    loop {
        parser.skip_ws_and_semis();
        if parser.is_eof() {
            break;
        }
        if parser.peek_char() == Some('}') {
            return Err("Unexpected closing brace '}'".to_owned());
        }
        stmts.push(parser.parse_stmt()?);
    }
    Ok(stmts)
}

/// Unroll loops, evaluate variables/conditionals, and emit concrete leaf actions capped at 10,000 steps.
pub fn expand_macro_to_actions(
    stmts: &[MacroStmt],
    vars: &mut BTreeMap<String, f64>,
    prints: &mut Vec<String>,
) -> Result<Vec<MacroStmt>, String> {
    let mut out = Vec::new();
    let mut steps = 0usize;
    expand_inner(stmts, vars, prints, &mut out, &mut steps)?;
    Ok(out)
}

fn step_budget(steps: &mut usize) -> Result<(), String> {
    *steps += 1;
    if *steps > MAX_MACRO_STEPS {
        Err(format!(
            "Macro exceeded maximum execution step cap ({MAX_MACRO_STEPS})"
        ))
    } else {
        Ok(())
    }
}

fn expand_inner(
    stmts: &[MacroStmt],
    vars: &mut BTreeMap<String, f64>,
    prints: &mut Vec<String>,
    out: &mut Vec<MacroStmt>,
    steps: &mut usize,
) -> Result<(), String> {
    for stmt in stmts {
        match stmt {
            MacroStmt::Assign { var, expr } => {
                step_budget(steps)?;
                let value = eval_f64(expr, vars)?;
                vars.insert(var.clone(), value);
            }
            MacroStmt::Print(raw) => {
                step_budget(steps)?;
                let text = eval_print_expr(raw, vars)?;
                prints.push(text.clone());
                out.push(MacroStmt::Print(text));
            }
            MacroStmt::ForLoop {
                var,
                start,
                limit,
                step,
                body,
            } => {
                if *step == 0 {
                    return Err("Macro for-loop step cannot be zero".to_owned());
                }
                let mut cur = *start;
                vars.insert(var.clone(), cur as f64);
                while if *step > 0 {
                    cur < *limit
                } else {
                    cur > *limit
                } {
                    step_budget(steps)?;
                    vars.insert(var.clone(), cur as f64);
                    expand_inner(body, vars, prints, out, steps)?;
                    let updated = vars
                        .get(var)
                        .copied()
                        .map(|v| v.round() as i64)
                        .unwrap_or(cur);
                    cur = updated.saturating_add(*step);
                }
                vars.insert(var.clone(), cur as f64);
            }
            MacroStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                step_budget(steps)?;
                if eval_cond(cond, vars)? {
                    expand_inner(then_body, vars, prints, out, steps)?;
                } else {
                    expand_inner(else_body, vars, prints, out, steps)?;
                }
            }
            MacroStmt::Run { command, args } => {
                step_budget(steps)?;
                let resolved_args =
                    if args.contains('"') || args.contains('\'') || args.contains('+') {
                        eval_print_expr(args, vars).unwrap_or_else(|_| args.clone())
                    } else {
                        args.clone()
                    };
                out.push(MacroStmt::Run {
                    command: command.clone(),
                    args: resolved_args,
                });
            }
            MacroStmt::AutomationLine(line) => {
                step_budget(steps)?;
                if let Some(resolved) = try_resolve_dynamic_call(line, vars)? {
                    out.push(resolved);
                } else {
                    out.push(MacroStmt::AutomationLine(line.clone()));
                }
            }
            leaf => {
                step_budget(steps)?;
                out.push(leaf.clone());
            }
        }
    }
    Ok(())
}

fn try_resolve_dynamic_call(
    line: &str,
    vars: &BTreeMap<String, f64>,
) -> Result<Option<MacroStmt>, String> {
    let Some((name, raw_args)) = split_function_call(line.trim()) else {
        return Ok(None);
    };
    let args = split_top_level_args(raw_args)?;
    match name {
        "makeRectangle" | "makeRect" if args.len() == 4 => {
            let x = eval_u32(&args[0], vars)?;
            let y = eval_u32(&args[1], vars)?;
            let w = eval_u32(&args[2], vars)?;
            let h = eval_u32(&args[3], vars)?;
            Ok(Some(MacroStmt::MakeRect(x, y, w, h)))
        }
        "makeOval" if args.len() == 4 => {
            let x = eval_u32(&args[0], vars)?;
            let y = eval_u32(&args[1], vars)?;
            let w = eval_u32(&args[2], vars)?;
            let h = eval_u32(&args[3], vars)?;
            Ok(Some(MacroStmt::MakeOval(x, y, w, h)))
        }
        "makeLine" if args.len() == 4 => {
            let x0 = eval_u32(&args[0], vars)?;
            let y0 = eval_u32(&args[1], vars)?;
            let x1 = eval_u32(&args[2], vars)?;
            let y1 = eval_u32(&args[3], vars)?;
            Ok(Some(MacroStmt::MakeLine(x0, y0, x1, y1)))
        }
        "makePoint" if args.len() == 2 => {
            let x = eval_u32(&args[0], vars)?;
            let y = eval_u32(&args[1], vars)?;
            Ok(Some(MacroStmt::MakePoint(x, y)))
        }
        "setThreshold" if args.len() == 2 || args.len() == 3 => {
            let lo = eval_f64(&args[0], vars)?;
            let hi = eval_f64(&args[1], vars)?;
            Ok(Some(MacroStmt::SetThreshold(lo, hi)))
        }
        "setMinAndMax" if args.len() == 2 => {
            let lo = eval_f64(&args[0], vars)?;
            let hi = eval_f64(&args[1], vars)?;
            Ok(Some(MacroStmt::SetMinAndMax(lo, hi)))
        }
        "open" if args.len() == 1 => {
            let p = eval_print_expr(&args[0], vars)?;
            Ok(Some(MacroStmt::Open(p)))
        }
        "selectWindow" | "selectImage" if args.len() == 1 => {
            let title = eval_print_expr(&args[0], vars)?;
            Ok(Some(MacroStmt::SelectWindow(title)))
        }
        "saveAs" if args.len() == 1 || args.len() == 2 => {
            let fmt = eval_print_expr(&args[0], vars)?;
            let path = if args.len() == 2 {
                eval_print_expr(&args[1], vars)?
            } else {
                String::new()
            };
            Ok(Some(MacroStmt::SaveAs { format: fmt, path }))
        }
        _ => Ok(None),
    }
}

fn strip_comments_preserving_newlines(src: &str) -> Result<String, String> {
    let mut out = String::with_capacity(src.len());
    let bytes = src.as_bytes();
    let mut i = 0;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                let end = advance_char_end(src, i + 1);
                out.push_str(&src[i..end]);
                i = end;
                continue;
            }
            if b == b'\n' {
                return Err("Unterminated string literal in macro".to_owned());
            }
            if b == q {
                quote = None;
            }
            let end = advance_char_end(src, i);
            out.push_str(&src[i..end]);
            i = end;
            continue;
        }

        if b == b'"' || b == b'\'' {
            quote = Some(b);
            out.push(b as char);
            i += 1;
        } else if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            let mut closed = false;
            while i < bytes.len() {
                if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    i += 2;
                    closed = true;
                    break;
                }
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            if !closed {
                return Err("Unterminated block comment '/*' in macro".to_owned());
            }
        } else {
            let end = advance_char_end(src, i);
            out.push_str(&src[i..end]);
            i = end;
        }
    }
    if quote.is_some() {
        return Err("Unterminated string literal at end of macro".to_owned());
    }
    Ok(out)
}

fn advance_char_end(s: &str, start: usize) -> usize {
    let mut next = start + 1;
    while next < s.len() && !s.is_char_boundary(next) {
        next += 1;
    }
    next
}

struct MacroParser<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> MacroParser<'a> {
    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.src.len()
    }

    fn peek_char(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn skip_ws(&mut self) {
        while let Some(ch) = self.peek_char() {
            if ch.is_whitespace() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    fn skip_ws_and_semis(&mut self) {
        while let Some(ch) = self.peek_char() {
            if ch.is_whitespace() || ch == ';' {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    fn starts_with_keyword(&self, kw: &str) -> bool {
        let rest = self.rest();
        if !rest.starts_with(kw) {
            return false;
        }
        match rest[kw.len()..].chars().next() {
            None => true,
            Some(c) => !c.is_ascii_alphanumeric() && c != '_',
        }
    }

    fn parse_stmt(&mut self) -> Result<MacroStmt, String> {
        self.skip_ws_and_semis();
        if self.starts_with_keyword("for") {
            self.parse_for()
        } else if self.starts_with_keyword("if") {
            self.parse_if()
        } else {
            self.parse_simple_stmt()
        }
    }

    fn parse_block_or_single(&mut self) -> Result<Vec<MacroStmt>, String> {
        self.skip_ws();
        if self.peek_char() == Some('{') {
            self.pos += 1;
            let mut body = Vec::new();
            loop {
                self.skip_ws_and_semis();
                if self.is_eof() {
                    return Err("Unterminated '{' block in macro".to_owned());
                }
                if self.peek_char() == Some('}') {
                    self.pos += 1;
                    return Ok(body);
                }
                body.push(self.parse_stmt()?);
            }
        } else {
            let stmt = self.parse_stmt()?;
            Ok(vec![stmt])
        }
    }

    fn read_balanced_parens(&mut self) -> Result<String, String> {
        self.skip_ws();
        if self.peek_char() != Some('(') {
            return Err("Expected '('".to_owned());
        }
        self.pos += 1;
        let start = self.pos;
        let mut depth = 1usize;
        let mut quote: Option<char> = None;
        while let Some(ch) = self.peek_char() {
            if let Some(q) = quote {
                if ch == '\\' {
                    self.pos += 1;
                    if let Some(next_ch) = self.peek_char() {
                        self.pos += next_ch.len_utf8();
                    }
                    continue;
                }
                if ch == q {
                    quote = None;
                }
                self.pos += ch.len_utf8();
                continue;
            }
            match ch {
                '"' | '\'' => {
                    quote = Some(ch);
                    self.pos += 1;
                }
                '(' => {
                    depth += 1;
                    self.pos += 1;
                }
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        let inner = self.src[start..self.pos].to_owned();
                        self.pos += 1;
                        return Ok(inner);
                    }
                    self.pos += 1;
                }
                _ => self.pos += ch.len_utf8(),
            }
        }
        Err("Unterminated '(' in macro".to_owned())
    }

    fn parse_for(&mut self) -> Result<MacroStmt, String> {
        self.pos += "for".len();
        let header = self.read_balanced_parens()?;
        let parts = split_top_level_char(&header, ';')?;
        if parts.len() != 3 {
            return Err(format!("Invalid for-loop header '({header})'"));
        }
        let init_str = parts[0].trim();
        let init_clean = strip_var_keyword(init_str);
        let (lhs, rhs) = split_assignment(init_clean)
            .ok_or_else(|| format!("Invalid for-loop initializer '{init_str}'"))?;
        let var = validate_ident(lhs.trim())?.to_owned();
        let start_f = eval_f64(rhs.trim(), &BTreeMap::new())?;
        let start = start_f.round() as i64;

        let cond_str = parts[1].trim();
        let (limit, step_sign_hint) = parse_for_cond(cond_str, &var)?;

        let incr_str = parts[2].trim();
        let step = parse_for_step(incr_str, &var)?;
        let adjusted_limit = match step_sign_hint {
            ForCondKind::Lt => limit,
            ForCondKind::Le => limit.saturating_add(1),
            ForCondKind::Gt => limit,
            ForCondKind::Ge => limit.saturating_sub(1),
        };

        let body = self.parse_block_or_single()?;
        Ok(MacroStmt::ForLoop {
            var,
            start,
            limit: adjusted_limit,
            step,
            body,
        })
    }

    fn parse_if(&mut self) -> Result<MacroStmt, String> {
        self.pos += "if".len();
        let cond = self.read_balanced_parens()?.trim().to_owned();
        if cond.is_empty() {
            return Err("Empty condition in if (...)".to_owned());
        }
        let then_body = self.parse_block_or_single()?;
        self.skip_ws();
        let else_body = if self.starts_with_keyword("else") {
            self.pos += "else".len();
            self.parse_block_or_single()?
        } else {
            Vec::new()
        };
        Ok(MacroStmt::If {
            cond,
            then_body,
            else_body,
        })
    }

    fn parse_simple_stmt(&mut self) -> Result<MacroStmt, String> {
        let start = self.pos;
        let mut paren_depth = 0usize;
        let mut quote: Option<char> = None;
        while let Some(ch) = self.peek_char() {
            if let Some(q) = quote {
                if ch == '\\' {
                    self.pos += 1;
                    if let Some(next_ch) = self.peek_char() {
                        self.pos += next_ch.len_utf8();
                    }
                    continue;
                }
                if ch == q {
                    quote = None;
                }
                self.pos += ch.len_utf8();
                continue;
            }
            match ch {
                '"' | '\'' => {
                    quote = Some(ch);
                    self.pos += 1;
                }
                '(' => {
                    paren_depth += 1;
                    self.pos += 1;
                }
                ')' => {
                    paren_depth = paren_depth.saturating_sub(1);
                    self.pos += 1;
                }
                ';' if paren_depth == 0 => {
                    let raw = self.src[start..self.pos].trim();
                    self.pos += 1;
                    return classify_simple_stmt(raw);
                }
                '\n' | '\r' if paren_depth == 0 => {
                    let raw = self.src[start..self.pos].trim();
                    return classify_simple_stmt(raw);
                }
                '}' if paren_depth == 0 => {
                    let raw = self.src[start..self.pos].trim();
                    return classify_simple_stmt(raw);
                }
                _ => self.pos += ch.len_utf8(),
            }
        }
        let raw = self.src[start..self.pos].trim();
        classify_simple_stmt(raw)
    }
}

#[derive(Clone, Copy)]
enum ForCondKind {
    Lt,
    Le,
    Gt,
    Ge,
}

fn parse_for_cond(cond: &str, var: &str) -> Result<(i64, ForCondKind), String> {
    for (op, kind) in [
        ("<=", ForCondKind::Le),
        (">=", ForCondKind::Ge),
        ("<", ForCondKind::Lt),
        (">", ForCondKind::Gt),
    ] {
        if let Some((lhs, rhs)) = cond.split_once(op) {
            if lhs.trim() != var {
                return Err(format!(
                    "Expected loop variable '{var}' on left side of '{cond}'"
                ));
            }
            let val = eval_f64(rhs.trim(), &BTreeMap::new())?;
            return Ok((val.round() as i64, kind));
        }
    }
    Err(format!("Unsupported for-loop condition '{cond}'"))
}

fn parse_for_step(incr: &str, var: &str) -> Result<i64, String> {
    let s = incr.trim();
    if s == format!("{var}++") || s == format!("++{var}") {
        return Ok(1);
    }
    if s == format!("{var}--") || s == format!("--{var}") {
        return Ok(-1);
    }
    if let Some((lhs, rhs)) = s.split_once("+=")
        && lhs.trim() == var
    {
        let step = eval_f64(rhs.trim(), &BTreeMap::new())?.round() as i64;
        if step == 0 {
            return Err("For-loop step cannot be zero".to_owned());
        }
        return Ok(step);
    }
    if let Some((lhs, rhs)) = s.split_once("-=")
        && lhs.trim() == var
    {
        let step = -(eval_f64(rhs.trim(), &BTreeMap::new())?.round() as i64);
        if step == 0 {
            return Err("For-loop step cannot be zero".to_owned());
        }
        return Ok(step);
    }
    if let Some((lhs, rhs)) = split_assignment(s)
        && lhs.trim() == var
    {
        let r = rhs.trim();
        if let Some(after_var) = r.strip_prefix(var) {
            let tail = after_var.trim();
            if let Some(delta) = tail.strip_prefix('+') {
                let step = eval_f64(delta.trim(), &BTreeMap::new())?.round() as i64;
                if step != 0 {
                    return Ok(step);
                }
            } else if let Some(delta) = tail.strip_prefix('-') {
                let step = -(eval_f64(delta.trim(), &BTreeMap::new())?.round() as i64);
                if step != 0 {
                    return Ok(step);
                }
            }
        }
    }
    Err(format!("Unsupported for-loop increment '{incr}'"))
}

fn strip_var_keyword(s: &str) -> &str {
    if let Some(rest) = s.strip_prefix("var")
        && rest.starts_with(char::is_whitespace)
    {
        return rest.trim_start();
    }
    s
}

fn validate_ident(s: &str) -> Result<&str, String> {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return Err("Empty identifier".to_owned());
    };
    if !first.is_ascii_alphabetic() && first != '_' {
        return Err(format!("Invalid identifier '{s}'"));
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(format!("Invalid identifier '{s}'"));
    }
    Ok(s)
}

fn split_assignment(s: &str) -> Option<(&str, &str)> {
    let bytes = s.as_bytes();
    let mut quote: Option<u8> = None;
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b'=' if depth == 0 => {
                let prev = i.checked_sub(1).and_then(|k| bytes.get(k)).copied();
                let next = bytes.get(i + 1).copied();
                if matches!(prev, Some(b'!' | b'<' | b'>' | b'=')) || next == Some(b'=') {
                    i += 1;
                    continue;
                }
                return Some((&s[..i], &s[i + 1..]));
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn classify_simple_stmt(raw: &str) -> Result<MacroStmt, String> {
    let s = strip_var_keyword(raw.trim());
    if s.is_empty() {
        return Err("Empty statement".to_owned());
    }

    if let Some(ident) = s.strip_suffix("++").or_else(|| s.strip_prefix("++"))
        && let Ok(var) = validate_ident(ident.trim())
    {
        return Ok(MacroStmt::Assign {
            var: var.to_owned(),
            expr: format!("{var} + 1"),
        });
    }
    if let Some(ident) = s.strip_suffix("--").or_else(|| s.strip_prefix("--"))
        && let Ok(var) = validate_ident(ident.trim())
    {
        return Ok(MacroStmt::Assign {
            var: var.to_owned(),
            expr: format!("{var} - 1"),
        });
    }

    for (op, bin) in [("+=", '+'), ("-=", '-'), ("*=", '*'), ("/=", '/')] {
        if let Some((lhs, rhs)) = s.split_once(op)
            && let Ok(var) = validate_ident(lhs.trim())
        {
            let rhs = rhs.trim();
            if rhs.is_empty() {
                return Err(format!("Missing right-hand side for '{op}'"));
            }
            return Ok(MacroStmt::Assign {
                var: var.to_owned(),
                expr: format!("{var} {bin} ({rhs})"),
            });
        }
    }

    if let Some((name, raw_args)) = split_function_call(s) {
        let args = split_top_level_args(raw_args)?;
        let empty = &BTreeMap::new();
        return match name {
            "run" => {
                if args.is_empty() || args.len() > 2 {
                    return Err(format!(
                        "run() expects 1 or 2 arguments, got {}",
                        args.len()
                    ));
                }
                let command = unquote_string_literal(&args[0]).ok_or_else(|| {
                    format!("run() command must be a string literal: {}", args[0])
                })?;
                let run_args = if args.len() == 2 {
                    unquote_string_literal(&args[1]).unwrap_or_else(|| args[1].clone())
                } else {
                    String::new()
                };
                Ok(MacroStmt::Run {
                    command,
                    args: run_args,
                })
            }
            "open" => {
                if args.is_empty() {
                    Ok(MacroStmt::Run {
                        command: "Open...".to_owned(),
                        args: String::new(),
                    })
                } else if args.len() == 1 {
                    if let Some(path) = unquote_string_literal(&args[0]) {
                        Ok(MacroStmt::Open(path))
                    } else {
                        Ok(MacroStmt::AutomationLine(s.to_owned()))
                    }
                } else {
                    Err(format!(
                        "open() expects 0 or 1 argument, got {}",
                        args.len()
                    ))
                }
            }
            "saveAs" => {
                if args.is_empty() || args.len() > 2 {
                    return Err(format!(
                        "saveAs() expects 1 or 2 arguments, got {}",
                        args.len()
                    ));
                }
                let Some(fmt) = unquote_string_literal(&args[0]) else {
                    return Ok(MacroStmt::AutomationLine(s.to_owned()));
                };
                if args.len() == 1 {
                    Ok(MacroStmt::SaveAs {
                        format: fmt,
                        path: String::new(),
                    })
                } else if let Some(path) = unquote_string_literal(&args[1]) {
                    Ok(MacroStmt::SaveAs { format: fmt, path })
                } else {
                    Ok(MacroStmt::AutomationLine(s.to_owned()))
                }
            }
            "makeRectangle" | "makeRect" => {
                if args.len() != 4 {
                    return Err(format!("{name}() expects 4 arguments, got {}", args.len()));
                }
                if let (Ok(x), Ok(y), Ok(w), Ok(h)) = (
                    eval_u32(&args[0], empty),
                    eval_u32(&args[1], empty),
                    eval_u32(&args[2], empty),
                    eval_u32(&args[3], empty),
                ) {
                    Ok(MacroStmt::MakeRect(x, y, w, h))
                } else {
                    Ok(MacroStmt::AutomationLine(s.to_owned()))
                }
            }
            "makeOval" => {
                if args.len() != 4 {
                    return Err(format!(
                        "makeOval() expects 4 arguments, got {}",
                        args.len()
                    ));
                }
                if let (Ok(x), Ok(y), Ok(w), Ok(h)) = (
                    eval_u32(&args[0], empty),
                    eval_u32(&args[1], empty),
                    eval_u32(&args[2], empty),
                    eval_u32(&args[3], empty),
                ) {
                    Ok(MacroStmt::MakeOval(x, y, w, h))
                } else {
                    Ok(MacroStmt::AutomationLine(s.to_owned()))
                }
            }
            "makeLine" => {
                if args.len() != 4 {
                    return Err(format!(
                        "makeLine() expects 4 arguments, got {}",
                        args.len()
                    ));
                }
                if let (Ok(x0), Ok(y0), Ok(x1), Ok(y1)) = (
                    eval_u32(&args[0], empty),
                    eval_u32(&args[1], empty),
                    eval_u32(&args[2], empty),
                    eval_u32(&args[3], empty),
                ) {
                    Ok(MacroStmt::MakeLine(x0, y0, x1, y1))
                } else {
                    Ok(MacroStmt::AutomationLine(s.to_owned()))
                }
            }
            "makePoint" => {
                if args.len() != 2 {
                    return Err(format!(
                        "makePoint() expects 2 arguments, got {}",
                        args.len()
                    ));
                }
                if let (Ok(x), Ok(y)) = (eval_u32(&args[0], empty), eval_u32(&args[1], empty)) {
                    Ok(MacroStmt::MakePoint(x, y))
                } else {
                    Ok(MacroStmt::AutomationLine(s.to_owned()))
                }
            }
            "selectWindow" | "selectImage" => {
                if args.len() != 1 {
                    return Err(format!("{name}() expects 1 argument, got {}", args.len()));
                }
                if let Some(title) = unquote_string_literal(&args[0]) {
                    Ok(MacroStmt::SelectWindow(title))
                } else {
                    Ok(MacroStmt::AutomationLine(s.to_owned()))
                }
            }
            "setThreshold" => {
                if args.len() != 2 && args.len() != 3 {
                    return Err(format!(
                        "setThreshold() expects 2 or 3 arguments, got {}",
                        args.len()
                    ));
                }
                if let (Ok(lo), Ok(hi)) = (eval_f64(&args[0], empty), eval_f64(&args[1], empty)) {
                    Ok(MacroStmt::SetThreshold(lo, hi))
                } else {
                    Ok(MacroStmt::AutomationLine(s.to_owned()))
                }
            }
            "setMinAndMax" => {
                if args.len() != 2 {
                    return Err(format!(
                        "setMinAndMax() expects 2 arguments, got {}",
                        args.len()
                    ));
                }
                if let (Ok(lo), Ok(hi)) = (eval_f64(&args[0], empty), eval_f64(&args[1], empty)) {
                    Ok(MacroStmt::SetMinAndMax(lo, hi))
                } else {
                    Ok(MacroStmt::AutomationLine(s.to_owned()))
                }
            }
            "print" => {
                if args.len() != 1 {
                    return Err(format!("print() expects 1 argument, got {}", args.len()));
                }
                let val = unquote_string_literal(&args[0]).unwrap_or_else(|| args[0].clone());
                Ok(MacroStmt::Print(val))
            }
            "close" => {
                if !args.is_empty() {
                    return Err(format!("close() expects 0 arguments, got {}", args.len()));
                }
                Ok(MacroStmt::Close)
            }
            _ => Ok(MacroStmt::AutomationLine(s.to_owned())),
        };
    }

    if let Some((lhs, rhs)) = split_assignment(s)
        && let Ok(var) = validate_ident(lhs.trim())
    {
        let rhs = rhs.trim();
        if rhs.is_empty() {
            return Err(format!("Missing expression in assignment to '{var}'"));
        }
        return Ok(MacroStmt::Assign {
            var: var.to_owned(),
            expr: rhs.to_owned(),
        });
    }

    Ok(MacroStmt::AutomationLine(s.to_owned()))
}

fn split_function_call(s: &str) -> Option<(&str, &str)> {
    let trimmed = s.trim();
    if !trimmed.ends_with(')') {
        return None;
    }
    let open_idx = trimmed.find('(')?;
    let name = trimmed[..open_idx].trim();
    validate_ident(name).ok()?;
    let inner = &trimmed[open_idx + 1..trimmed.len() - 1];
    // Verify the first '(' matches the final ')'.
    let mut depth = 1usize;
    let mut quote: Option<char> = None;
    let mut chars = inner.chars().peekable();
    while let Some(ch) = chars.next() {
        if let Some(q) = quote {
            if ch == '\\' {
                let _ = chars.next();
                continue;
            }
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return None;
                }
            }
            _ => {}
        }
    }
    Some((name, inner))
}

fn split_top_level_args(raw: &str) -> Result<Vec<String>, String> {
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    split_top_level_char(raw, ',')
}

fn split_top_level_char(raw: &str, sep: char) -> Result<Vec<String>, String> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut start = 0usize;
    let mut iter = raw.char_indices().peekable();
    while let Some((idx, ch)) = iter.next() {
        if let Some(q) = quote {
            if ch == '\\' {
                let _ = iter.next();
                continue;
            }
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            c if c == sep && depth == 0 => {
                parts.push(raw[start..idx].trim().to_owned());
                start = idx + ch.len_utf8();
            }
            _ => {}
        }
    }
    if quote.is_some() {
        return Err("Unterminated string literal in macro arguments".to_owned());
    }
    parts.push(raw[start..].trim().to_owned());
    Ok(parts)
}

fn unquote_string_literal(s: &str) -> Option<String> {
    let t = s.trim();
    let bytes = t.as_bytes();
    if bytes.len() < 2 {
        return None;
    }
    let quote = bytes[0];
    if (quote != b'"' && quote != b'\'') || bytes[bytes.len() - 1] != quote {
        return None;
    }
    let inner = &t[1..t.len() - 1];
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next()? {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                '\'' => out.push('\''),
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
        } else if ch as u32 == u32::from(quote) {
            // Quote closed early (e.g. `"a" + "b"`), so not a single literal.
            return None;
        } else {
            out.push(ch);
        }
    }
    Some(out)
}

fn eval_u32(expr: &str, vars: &BTreeMap<String, f64>) -> Result<u32, String> {
    let val = eval_f64(expr, vars)?;
    if !val.is_finite() || val < 0.0 || val > f64::from(u32::MAX) {
        return Err(format!("Value {val} out of u32 range in '{expr}'"));
    }
    Ok(val.round() as u32)
}

fn eval_print_expr(expr: &str, vars: &BTreeMap<String, f64>) -> Result<String, String> {
    let trimmed = expr.trim();
    if let Some(lit) = unquote_string_literal(trimmed) {
        return Ok(lit);
    }
    if !trimmed.contains('+') && !trimmed.contains('"') && !trimmed.contains('\'') {
        if let Ok(val) = eval_f64(trimmed, vars) {
            return Ok(format_macro_number(val));
        }
        return Ok(trimmed.to_owned());
    }
    let terms = split_top_level_char(trimmed, '+')?;
    let mut out = String::new();
    for term in terms {
        if let Some(lit) = unquote_string_literal(&term) {
            out.push_str(&lit);
        } else {
            let val = eval_f64(&term, vars)?;
            out.push_str(&format_macro_number(val));
        }
    }
    Ok(out)
}

fn format_macro_number(val: f64) -> String {
    if val.is_finite() && (val - val.round()).abs() < 1e-12 && val.abs() < 1e15 {
        format!("{}", val.round() as i64)
    } else {
        format!("{val}")
    }
}

fn eval_cond(cond: &str, vars: &BTreeMap<String, f64>) -> Result<bool, String> {
    let mut parser = CondParser {
        src: cond,
        pos: 0,
        vars,
    };
    let val = parser.parse_or()?;
    parser.skip_ws();
    if parser.pos < parser.src.len() {
        return Err(format!(
            "Unexpected trailing condition token near '{}'",
            &parser.src[parser.pos..]
        ));
    }
    Ok(val)
}

struct CondParser<'a> {
    src: &'a str,
    pos: usize,
    vars: &'a BTreeMap<String, f64>,
}

impl<'a> CondParser<'a> {
    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn skip_ws(&mut self) {
        while let Some(ch) = self.rest().chars().next() {
            if ch.is_whitespace() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    fn parse_or(&mut self) -> Result<bool, String> {
        let mut lhs = self.parse_and()?;
        loop {
            self.skip_ws();
            if self.rest().starts_with("||") {
                self.pos += 2;
                let rhs = self.parse_and()?;
                lhs = lhs || rhs;
            } else {
                return Ok(lhs);
            }
        }
    }

    fn parse_and(&mut self) -> Result<bool, String> {
        let mut lhs = self.parse_not()?;
        loop {
            self.skip_ws();
            if self.rest().starts_with("&&") {
                self.pos += 2;
                let rhs = self.parse_not()?;
                lhs = lhs && rhs;
            } else {
                return Ok(lhs);
            }
        }
    }

    fn parse_not(&mut self) -> Result<bool, String> {
        self.skip_ws();
        if self.rest().starts_with('!') && !self.rest().starts_with("!=") {
            self.pos += 1;
            return Ok(!self.parse_not()?);
        }
        if self.rest().starts_with('(') {
            // Check if parenthesized subcondition vs parenthesized numeric expression.
            let saved = self.pos;
            self.pos += 1;
            if let Ok(inner) = self.parse_or() {
                self.skip_ws();
                if self.rest().starts_with(')') {
                    let close_pos = self.pos + 1;
                    let after = self.src[close_pos..].trim_start();
                    if after.is_empty()
                        || after.starts_with("&&")
                        || after.starts_with("||")
                        || after.starts_with(')')
                    {
                        self.pos = close_pos;
                        return Ok(inner);
                    }
                }
            }
            self.pos = saved;
        }
        self.parse_comparison()
    }

    fn parse_comparison(&mut self) -> Result<bool, String> {
        self.skip_ws();
        let start = self.pos;
        let mut depth = 0usize;
        let mut quote: Option<char> = None;
        let mut rel_pos: Option<(usize, &'static str)> = None;
        while self.pos < self.src.len() {
            let rest = self.rest();
            let ch = rest.chars().next().expect("non-empty rest");
            if let Some(q) = quote {
                if ch == '\\' {
                    self.pos += 1;
                    if let Some(n) = self.rest().chars().next() {
                        self.pos += n.len_utf8();
                    }
                    continue;
                }
                if ch == q {
                    quote = None;
                }
                self.pos += ch.len_utf8();
                continue;
            }
            match ch {
                '"' | '\'' => {
                    quote = Some(ch);
                    self.pos += 1;
                }
                '(' => {
                    depth += 1;
                    self.pos += 1;
                }
                ')' => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                    self.pos += 1;
                }
                _ if depth == 0 && (rest.starts_with("&&") || rest.starts_with("||")) => break,
                _ if depth == 0 && rel_pos.is_none() => {
                    if let Some(op) = ["==", "!=", "<=", ">=", "<", ">"]
                        .into_iter()
                        .find(|&op| rest.starts_with(op))
                    {
                        rel_pos = Some((self.pos, op));
                        self.pos += op.len();
                    } else {
                        self.pos += ch.len_utf8();
                    }
                }
                _ => self.pos += ch.len_utf8(),
            }
        }
        let slice = self.src[start..self.pos].trim();
        if let Some((op_idx, op)) = rel_pos {
            let lhs = self.src[start..op_idx].trim();
            let rhs = self.src[op_idx + op.len()..self.pos].trim();
            if let (Some(ls), Some(rs)) = (unquote_string_literal(lhs), unquote_string_literal(rhs))
            {
                return match op {
                    "==" => Ok(ls == rs),
                    "!=" => Ok(ls != rs),
                    "<" => Ok(ls < rs),
                    "<=" => Ok(ls <= rs),
                    ">" => Ok(ls > rs),
                    ">=" => Ok(ls >= rs),
                    _ => unreachable!(),
                };
            }
            let lv = eval_f64(lhs, self.vars)?;
            let rv = eval_f64(rhs, self.vars)?;
            Ok(match op {
                "==" => (lv - rv).abs() <= 1e-12,
                "!=" => (lv - rv).abs() > 1e-12,
                "<" => lv < rv,
                "<=" => lv <= rv,
                ">" => lv > rv,
                ">=" => lv >= rv,
                _ => unreachable!(),
            })
        } else {
            Ok(eval_f64(slice, self.vars)? != 0.0)
        }
    }
}

fn eval_f64(expr: &str, vars: &BTreeMap<String, f64>) -> Result<f64, String> {
    let mut p = ExprParser {
        src: expr.trim(),
        pos: 0,
        vars,
    };
    let val = p.parse_add_sub()?;
    p.skip_ws();
    if p.pos < p.src.len() {
        return Err(format!(
            "Unexpected token '{}' in expression '{}'",
            &p.src[p.pos..],
            expr
        ));
    }
    Ok(val)
}

struct ExprParser<'a> {
    src: &'a str,
    pos: usize,
    vars: &'a BTreeMap<String, f64>,
}

impl<'a> ExprParser<'a> {
    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn skip_ws(&mut self) {
        while let Some(ch) = self.rest().chars().next() {
            if ch.is_whitespace() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    fn parse_add_sub(&mut self) -> Result<f64, String> {
        let mut val = self.parse_mul_div()?;
        loop {
            self.skip_ws();
            match self.rest().chars().next() {
                Some('+') => {
                    self.pos += 1;
                    val += self.parse_mul_div()?;
                }
                Some('-') => {
                    self.pos += 1;
                    val -= self.parse_mul_div()?;
                }
                _ => return Ok(val),
            }
        }
    }

    fn parse_mul_div(&mut self) -> Result<f64, String> {
        let mut val = self.parse_unary()?;
        loop {
            self.skip_ws();
            match self.rest().chars().next() {
                Some('*') => {
                    self.pos += 1;
                    val *= self.parse_unary()?;
                }
                Some('/') => {
                    self.pos += 1;
                    let rhs = self.parse_unary()?;
                    if rhs == 0.0 {
                        return Err("Division by zero in macro expression".to_owned());
                    }
                    val /= rhs;
                }
                Some('%') => {
                    self.pos += 1;
                    let rhs = self.parse_unary()?;
                    if rhs == 0.0 {
                        return Err("Modulo by zero in macro expression".to_owned());
                    }
                    val %= rhs;
                }
                _ => return Ok(val),
            }
        }
    }

    fn parse_unary(&mut self) -> Result<f64, String> {
        self.skip_ws();
        match self.rest().chars().next() {
            Some('+') => {
                self.pos += 1;
                self.parse_unary()
            }
            Some('-') => {
                self.pos += 1;
                Ok(-self.parse_unary()?)
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Result<f64, String> {
        self.skip_ws();
        let rest = self.rest();
        if rest.is_empty() {
            return Err(format!("Unexpected end of expression '{}'", self.src));
        }
        if rest.starts_with('(') {
            self.pos += 1;
            let val = self.parse_add_sub()?;
            self.skip_ws();
            if !self.rest().starts_with(')') {
                return Err(format!("Expected ')' in expression '{}'", self.src));
            }
            self.pos += 1;
            return Ok(val);
        }

        if let Some(first) = rest.chars().next()
            && (first.is_ascii_digit() || first == '.')
        {
            let start = self.pos;
            while let Some(c) = self.rest().chars().next() {
                if c.is_ascii_digit() || c == '.' {
                    self.pos += 1;
                } else if (c == 'e' || c == 'E')
                    && self.src[self.pos + 1..]
                        .chars()
                        .next()
                        .is_some_and(|n| n.is_ascii_digit() || n == '+' || n == '-')
                {
                    self.pos += 1;
                    if self.rest().starts_with(['+', '-']) {
                        self.pos += 1;
                    }
                } else {
                    break;
                }
            }
            let num_str = &self.src[start..self.pos];
            return num_str
                .parse::<f64>()
                .map_err(|_| format!("Invalid number '{num_str}' in expression"));
        }

        if let Some(first) = rest.chars().next()
            && (first.is_ascii_alphabetic() || first == '_')
        {
            let start = self.pos;
            while let Some(c) = self.rest().chars().next() {
                if c.is_ascii_alphanumeric() || c == '_' {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            let ident = &self.src[start..self.pos];
            self.skip_ws();
            if self.rest().starts_with('(') {
                self.pos += 1;
                let mut args = Vec::new();
                self.skip_ws();
                if !self.rest().starts_with(')') {
                    loop {
                        args.push(self.parse_add_sub()?);
                        self.skip_ws();
                        if self.rest().starts_with(',') {
                            self.pos += 1;
                        } else {
                            break;
                        }
                    }
                }
                if !self.rest().starts_with(')') {
                    return Err(format!("Expected ')' after call to {ident}"));
                }
                self.pos += 1;
                return eval_math_builtin(ident, &args);
            }
            return match ident {
                "PI" => Ok(std::f64::consts::PI),
                "E" => Ok(std::f64::consts::E),
                "true" => Ok(1.0),
                "false" => Ok(0.0),
                _ => self
                    .vars
                    .get(ident)
                    .copied()
                    .ok_or_else(|| format!("Undefined macro variable '{ident}'")),
            };
        }

        Err(format!("Unexpected token '{}' in expression", rest))
    }
}

fn eval_math_builtin(name: &str, args: &[f64]) -> Result<f64, String> {
    let one = || -> Result<f64, String> {
        if args.len() != 1 {
            Err(format!("{name}() expects 1 argument, got {}", args.len()))
        } else {
            Ok(args[0])
        }
    };
    let two = || -> Result<(f64, f64), String> {
        if args.len() != 2 {
            Err(format!("{name}() expects 2 arguments, got {}", args.len()))
        } else {
            Ok((args[0], args[1]))
        }
    };
    match name {
        "abs" => Ok(one()?.abs()),
        "sqrt" => {
            let x = one()?;
            if x < 0.0 {
                Err("sqrt() domain error: negative input".to_owned())
            } else {
                Ok(x.sqrt())
            }
        }
        "sin" => Ok(one()?.sin()),
        "cos" => Ok(one()?.cos()),
        "tan" => Ok(one()?.tan()),
        "floor" => Ok(one()?.floor()),
        "ceil" => Ok(one()?.ceil()),
        "round" => Ok(one()?.round()),
        "log" => {
            let x = one()?;
            if x <= 0.0 {
                Err("log() domain error: non-positive input".to_owned())
            } else {
                Ok(x.ln())
            }
        }
        "exp" => Ok(one()?.exp()),
        "minOf" | "min" => {
            let (a, b) = two()?;
            Ok(a.min(b))
        }
        "maxOf" | "max" => {
            let (a, b) = two()?;
            Ok(a.max(b))
        }
        "pow" => {
            let (a, b) = two()?;
            Ok(a.powf(b))
        }
        _ => Err(format!("Unsupported macro math function '{name}'")),
    }
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Execute an `imagejrs-extensions` JSON manifest over the active selection (or whole plane).
pub fn run_extension_manifest_on_plane(
    manifest_json: &str,
    plane: &Plane,
    sel: Option<&Selection>,
) -> Result<String, String> {
    if manifest_json.trim().is_empty() {
        return Err("Extension manifest JSON cannot be empty".to_owned());
    }
    if plane.width() == 0 || plane.height() == 0 {
        return Err("Cannot run extension on an empty plane".to_owned());
    }

    let roi_measurement = match sel {
        Some(Selection::Rectangle(roi)) if plane.gray16().is_some() => {
            imagejrs_core::measure_rect(plane, *roi).map_err(|e| e.to_string())?
        }
        None if plane.gray16().is_some() => {
            let roi = RectRoi {
                x0: 0,
                y0: 0,
                x1: plane.width(),
                y1: plane.height(),
            };
            imagejrs_core::measure_rect(plane, roi).map_err(|e| e.to_string())?
        }
        _ => {
            let full_plane = Selection::Rectangle(RectRoi {
                x0: 0,
                y0: 0,
                x1: plane.width(),
                y1: plane.height(),
            });
            let active_sel = sel.unwrap_or(&full_plane);
            let measured =
                imagejrs_core::measure_selection(plane, active_sel).map_err(|e| e.to_string())?;
            let sum_u64 = if !measured.sum.is_finite() || measured.sum <= 0.0 {
                0
            } else if measured.sum >= u64::MAX as f64 {
                u64::MAX
            } else {
                measured.sum.round() as u64
            };
            RoiMeasurement {
                roi: measured.roi,
                count: measured.count,
                sum: sum_u64,
                mean: measured.mean,
            }
        }
    };

    let seq = TEMP_MANIFEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp_path = std::env::temp_dir().join(format!(
        "imagejrs_ext_manifest_{}_{}.json",
        std::process::id(),
        seq
    ));
    let _guard = TempFileGuard(temp_path.clone());
    fs::write(&temp_path, manifest_json.as_bytes())
        .map_err(|e| format!("Failed to stage extension manifest: {e}"))?;

    let output = imagejrs_extensions::run_manifest(&temp_path, &roi_measurement)
        .map_err(|diag| format!("[{}] {}", diag.code, diag.message))?;
    Ok(format!("{} = {}", output.id, output.value))
}

/// Built-in runnable example extension manifests and ImageJ macros (`Help > Examples`).
pub const EXAMPLES: &[(&str, &str)] = &[
    (
        "Normalized Mean (Extension JSON)",
        r#"{
  "version": 1,
  "protocol": "imagejrs.roi-measurement.v1",
  "id": "normalized-mean",
  "program": [
    { "op": "load", "field": "sum" },
    { "op": "load", "field": "count" },
    { "op": "divide" },
    { "op": "constant", "value": 65535 },
    { "op": "divide" }
  ]
}"#,
    ),
    (
        "Blobs Particle Workflow (Macro)",
        r#"// Blobs particle segmentation and measurement workflow
run("Blobs (25K)");
run("Otsu");
run("Convert to Mask");
run("Watershed");
run("Analyze Particles...", "min_area=20 exclude_edges");
print("Blobs particle workflow finished");"#,
    ),
    (
        "Batch Threshold & Measure (Macro)",
        r#"// Measure 3 tiled ROIs across the active image
for (i = 0; i < 3; i++) {
    makeRectangle(10 + i * 30, 10, 24, 24);
    run("Measure");
    print("Measured tile " + i);
}"#,
    ),
    (
        "Line Profile Demo (Macro)",
        r#"// Generate ramp and plot diagonal intensity profile
run("Ramp");
makeLine(0, 0, 255, 128);
run("Plot Profile");
print("Line profile plotted");"#,
    ),
];

/// Installed macro or sandbox extension discovered in a plugins folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledPlugin {
    pub name: String,
    pub path: PathBuf,
    pub is_extension: bool,
}

/// Scan `dir` for `.ijm`, `.txt`, and `.json` plugin/macro files (sorted deterministically).
pub fn scan_plugins_dir(dir: &Path) -> Vec<InstalledPlugin> {
    if !dir.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut plugins = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
            continue;
        };
        let is_extension = if ext.eq_ignore_ascii_case("json") {
            true
        } else if ext.eq_ignore_ascii_case("ijm") || ext.eq_ignore_ascii_case("txt") {
            false
        } else {
            continue;
        };
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Plugin")
            .to_owned();
        plugins.push(InstalledPlugin {
            name,
            path,
            is_extension,
        });
    }
    plugins.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.path.cmp(&b.path))
    });
    plugins
}

/// Compute cascaded positions for `count` image windows (`Window > Cascade`).
pub fn cascade_window_positions(
    count: usize,
    work_origin: [f32; 2],
    work_size: [f32; 2],
) -> Vec<[f32; 2]> {
    if count == 0 {
        return Vec::new();
    }
    let ox = if work_origin[0].is_finite() {
        work_origin[0]
    } else {
        0.0
    };
    let oy = if work_origin[1].is_finite() {
        work_origin[1]
    } else {
        0.0
    };
    let w = if work_size[0].is_finite() {
        work_size[0].max(160.0)
    } else {
        800.0
    };
    let h = if work_size[1].is_finite() {
        work_size[1].max(120.0)
    } else {
        600.0
    };
    let pad = 16.0_f32;
    let step = 28.0_f32;
    let max_per_col = (((h - 140.0).max(step)) / step).floor().max(1.0) as usize;
    let col_shift_cap = (w * 0.45).max(40.0);

    (0..count)
        .map(|i| {
            let col = i / max_per_col;
            let row = i % max_per_col;
            let x_shift = ((col as f32) * 44.0) % col_shift_cap;
            [
                ox + pad + row as f32 * step + x_shift,
                oy + pad + row as f32 * step,
            ]
        })
        .collect()
}

/// Compute non-overlapping `(pos, size)` grid rectangles for `count` windows (`Window > Tile`).
pub fn tile_window_rects(
    count: usize,
    work_origin: [f32; 2],
    work_size: [f32; 2],
) -> Vec<([f32; 2], [f32; 2])> {
    if count == 0 {
        return Vec::new();
    }
    let ox = if work_origin[0].is_finite() {
        work_origin[0]
    } else {
        0.0
    };
    let oy = if work_origin[1].is_finite() {
        work_origin[1]
    } else {
        0.0
    };
    let w = if work_size[0].is_finite() {
        work_size[0].max(1.0)
    } else {
        800.0
    };
    let h = if work_size[1].is_finite() {
        work_size[1].max(1.0)
    } else {
        600.0
    };

    let cols = (count as f32).sqrt().ceil().max(1.0) as usize;
    let rows = count.div_ceil(cols).max(1);
    let gap = if w >= (cols as f32) * 80.0 && h >= (rows as f32) * 80.0 {
        8.0_f32
    } else {
        0.0_f32
    };
    let cell_w = ((w - gap * (cols + 1) as f32) / cols as f32).max(1.0);
    let cell_h = ((h - gap * (rows + 1) as f32) / rows as f32).max(1.0);

    (0..count)
        .map(|i| {
            let r = i / cols;
            let c = i % cols;
            let x = ox + gap + c as f32 * (cell_w + gap);
            let y = oy + gap + r as f32 * (cell_h + gap);
            ([x, y], [cell_w, cell_h])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use imagejrs_core::{PixelType, Samples};
    use std::collections::HashSet;

    #[test]
    fn command_registry_coverage_and_search() {
        assert!(COMMAND_REGISTRY.len() >= 120);
        let ids: HashSet<&str> = COMMAND_REGISTRY.iter().map(|c| c.id).collect();
        assert_eq!(
            ids.len(),
            COMMAND_REGISTRY.len(),
            "command IDs must be unique"
        );

        for expected in [
            "Open...",
            "Gaussian Blur...",
            "Find Commands...",
            "Repeat Command",
            "Analyze Particles...",
            "ROI Manager...",
            "Cascade",
            "Tile",
            "Viridis",
        ] {
            assert!(
                COMMAND_REGISTRY.iter().any(|c| c.name == expected),
                "missing registry command {expected}"
            );
        }

        let gaussian = search_commands("gaussian");
        assert!(!gaussian.is_empty());
        assert_eq!(gaussian[0].name, "Gaussian Blur...");

        let shortcut_hit = search_commands("Ctrl+L");
        assert!(
            shortcut_hit
                .iter()
                .any(|c| c.id == "plugins.utilities.find_commands")
        );

        assert_eq!(search_commands("").len(), COMMAND_REGISTRY.len());
    }

    #[test]
    fn macro_parser_and_evaluator_handles_loops_ifs_comments_and_automation() {
        let src = r#"
            // Line comment
            /* Multi-line
               block comment */
            x = 2;
            for (i = 0; i < 4; i++) {
                if (i >= 2) {
                    makeRectangle(10 + i * 5, 20, 30, 40);
                    print("tile=" + i);
                } else {
                    run("Gaussian Blur...", "sigma=1");
                }
            }
            select_rect 1 2 3 4
            close();
        "#;
        let ast = parse_macro(src).expect("parse macro");
        let mut vars = BTreeMap::new();
        let mut prints = Vec::new();
        let actions = expand_macro_to_actions(&ast, &mut vars, &mut prints).expect("expand macro");

        assert_eq!(prints, vec!["tile=2", "tile=3"]);
        assert_eq!(
            actions,
            vec![
                MacroStmt::Run {
                    command: "Gaussian Blur...".into(),
                    args: "sigma=1".into(),
                },
                MacroStmt::Run {
                    command: "Gaussian Blur...".into(),
                    args: "sigma=1".into(),
                },
                MacroStmt::MakeRect(20, 20, 30, 40),
                MacroStmt::Print("tile=2".into()),
                MacroStmt::MakeRect(25, 20, 30, 40),
                MacroStmt::Print("tile=3".into()),
                MacroStmt::AutomationLine("select_rect 1 2 3 4".into()),
                MacroStmt::Close,
            ]
        );
    }

    #[test]
    fn macro_evaluator_enforces_iteration_cap() {
        let src = "for (i = 0; i < 20000; i++) { print(i); }";
        let ast = parse_macro(src).expect("parse loop");
        let mut vars = BTreeMap::new();
        let mut prints = Vec::new();
        let err = expand_macro_to_actions(&ast, &mut vars, &mut prints)
            .expect_err("must hit 10,000 step safety cap");
        assert!(err.contains("10000"));
    }

    #[test]
    fn extension_manifest_runs_on_plane_and_selection() {
        let plane = Plane::from_samples(
            4,
            4,
            Samples::Gray16(vec![
                1000, 1000, 2000, 2000, //
                1000, 65535, 65535, 2000, //
                1000, 65535, 65535, 2000, //
                1000, 1000, 2000, 2000, //
            ]),
        )
        .expect("valid plane");
        let manifest = EXAMPLES[0].1;
        let roi = Selection::Rectangle(RectRoi {
            x0: 1,
            y0: 1,
            x1: 3,
            y1: 3,
        });
        let result = run_extension_manifest_on_plane(manifest, &plane, Some(&roi))
            .expect("extension should succeed");
        assert_eq!(result, "normalized-mean = 1");

        let empty = Plane::blank(0, 0, PixelType::Gray8, 0);
        assert!(empty.is_err());

        let bad = run_extension_manifest_on_plane("{bad json", &plane, None);
        assert!(bad.is_err());
    }

    #[test]
    fn examples_all_validate_and_plugin_scanner_finds_scripts() {
        assert_eq!(EXAMPLES.len(), 4);
        for &(name, body) in &EXAMPLES[1..] {
            let stmts = parse_macro(body).unwrap_or_else(|e| panic!("{name} failed parse: {e}"));
            let mut vars = BTreeMap::new();
            let mut prints = Vec::new();
            let expanded = expand_macro_to_actions(&stmts, &mut vars, &mut prints)
                .unwrap_or_else(|e| panic!("{name} failed expand: {e}"));
            assert!(!expanded.is_empty());
        }

        let dir = std::env::temp_dir().join(format!(
            "imagejrs_plugins_scan_{}_{}",
            std::process::id(),
            TEMP_MANIFEST_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("create temp plugin dir");
        fs::write(dir.join("zebra.ijm"), "run(\"Invert\");").unwrap();
        fs::write(dir.join("alpha.txt"), "measure").unwrap();
        fs::write(dir.join("norm.json"), EXAMPLES[0].1).unwrap();
        fs::write(dir.join("ignore.md"), "ignored").unwrap();

        let scanned = scan_plugins_dir(&dir);
        let _ = fs::remove_dir_all(&dir);

        assert_eq!(scanned.len(), 3);
        assert_eq!(scanned[0].name, "alpha");
        assert!(!scanned[0].is_extension);
        assert_eq!(scanned[1].name, "norm");
        assert!(scanned[1].is_extension);
        assert_eq!(scanned[2].name, "zebra");
        assert!(!scanned[2].is_extension);
    }

    #[test]
    fn cascade_and_tile_layout_geometry_guards() {
        assert!(cascade_window_positions(0, [0.0, 0.0], [800.0, 600.0]).is_empty());
        assert!(tile_window_rects(0, [0.0, 0.0], [800.0, 600.0]).is_empty());

        let cascaded = cascade_window_positions(5, [10.0, 20.0], [800.0, 600.0]);
        assert_eq!(cascaded.len(), 5);
        assert!(cascaded[1][0] > cascaded[0][0] && cascaded[1][1] > cascaded[0][1]);

        let tiled = tile_window_rects(4, [0.0, 0.0], [800.0, 600.0]);
        assert_eq!(tiled.len(), 4);
        for (pos, size) in &tiled {
            assert!(size[0] > 100.0 && size[1] > 100.0);
            assert!(pos[0] >= 0.0 && pos[1] >= 0.0);
            assert!(pos[0] + size[0] <= 800.0);
            assert!(pos[1] + size[1] <= 600.0);
        }
    }
}
