// Run the ImageJ1 macro with an undisplayed ImagePlus.
var IJ = Java.type("ij.IJ");
var WindowManager = Java.type("ij.WindowManager");
var Calibration = Java.type("ij.measure.Calibration");
var ByteBuffer = Java.type("java.nio.ByteBuffer");
var ByteOrder = Java.type("java.nio.ByteOrder");
var Files = Java.type("java.nio.file.Files");
var Paths = Java.type("java.nio.file.Paths");

var macro = arguments[0];
var image = IJ.openImage(arguments[1]);
var slice = Number(arguments[2]);
var rawPath = arguments[3];
var roi = arguments[4];
if (image === null || slice < 1 || slice > image.getStackSize()) {
    throw new Error("ImageJ could not open the requested image and slice");
}
image.setSlice(slice);
var calibration = image.getCalibration();
print(JSON.stringify({
    version: String(IJ.getFullVersion()),
    width: image.getWidth(),
    height: image.getHeight(),
    slices: image.getStackSize(),
    bitDepth: image.getBitDepth(),
    densityCalibrated: calibration.calibrated(),
    valueUnit: String(calibration.getValueUnit()),
    spatialUnit: String(calibration.getUnit()),
    pixelWidth: calibration.pixelWidth,
    pixelHeight: calibration.pixelHeight,
    pixelDepth: calibration.pixelDepth
}));

if (rawPath !== "-") {
    if (image.getBitDepth() !== 16 || calibration.isSigned16Bit()) {
        throw new Error("Expected unsigned 16-bit samples");
    }
    var pixels = image.getProcessor().getPixels();
    var bytes = ByteBuffer.allocate(2 * pixels.length).order(ByteOrder.LITTLE_ENDIAN);
    bytes.asShortBuffer().put(pixels);
    Files.write(Paths.get(rawPath), bytes.array());
}

WindowManager.setTempCurrentImage(image);
function measure(label, macroArgs) {
    var result = IJ.runMacroFile(macro, macroArgs);
    if (result === null) {
        throw new Error("ROI macro did not return a result");
    }
    print(label + "," + result);
}

try {
    measure("source", roi);
    if (rawPath !== "-") {
        measure("display", roi + ",100,350");
        calibration.setFunction(Calibration.STRAIGHT_LINE, Java.to([100, 2], "double[]"), "m4-control");
        measure("calibrated", roi);
    }
} finally {
    WindowManager.setTempCurrentImage(null);
}
