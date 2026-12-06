import ij.IJ
import ij.ImagePlus
import ij.ImageStack
import ij.gui.*
import ij.io.FileSaver
import ij.io.RoiDecoder
import ij.io.RoiEncoder
import ij.measure.ResultsTable
import ij.plugin.filter.ParticleAnalyzer
import ij.process.*
import java.awt.Color
import java.util.zip.ZipFile
import java.util.zip.ZipOutputStream
import java.util.zip.ZipEntry
import groovy.json.JsonOutput

File output = new File(System.getenv("IMAGEJRS_R0_OUTPUT"))
File rust = System.getenv("IMAGEJRS_R0_FIJI_OUTPUT")?.with { new File(it) }
File inputs = new File(System.getenv("IMAGEJRS_R0_INPUTS"))
def emit = { File file, Object data -> file.text = JsonOutput.prettyPrint(JsonOutput.toJson(data)) + "\n" }

def fixtures = {
    def fire = ij.plugin.LutLoader.getLut("fire")
    assert fire.mapSize == 256
    byte[] palette = new byte[768]
    for (int index = 0; index < 256; index++) {
        palette[3 * index] = (byte) fire.getRed(index)
        palette[3 * index + 1] = (byte) fire.getGreen(index)
        palette[3 * index + 2] = (byte) fire.getBlue(index)
    }
    new File(output, "fire.rgb").bytes = palette
    short[] pixels = new short[64 * 48]
    for (y in 4..11) for (x in 6..15) pixels[y * 64 + x] = 205
    for (y in 25..36) for (x in 40..52) pixels[y * 64 + x] = 210
    def source = new ImagePlus("two particles", new ShortProcessor(64, 48, pixels, null))
    source.calibration.pixelWidth = 0.5d
    source.calibration.pixelHeight = 0.5d
    source.calibration.setUnit("mm")
    assert IJ.saveAsTiff(source, new File(output, "two-particles.tif").path)
    def particleStack = new ImageStack(64, 48)
    particleStack.addSlice(source.getProcessor().duplicate())
    particleStack.addSlice(source.getProcessor().duplicate())
    def both = new ImagePlus("two particles per slice", particleStack)
    both.calibration = source.calibration.copy()
    assert IJ.saveAsTiff(both, new File(output, "two-particles-stack.tif").path)
    def gaussian = source.duplicate()
    new ij.plugin.filter.GaussianBlur().blurGaussian(gaussian.getProcessor(), 2.0d, 2.0d, 0.0002d)
    assert IJ.saveAsTiff(gaussian, new File(output, "fiji-gaussian.tif").path)
    def median = source.duplicate()
    new ij.plugin.filter.RankFilters().rank(median.getProcessor(), 2.0d, ij.plugin.filter.RankFilters.MEDIAN)
    assert IJ.saveAsTiff(median, new File(output, "fiji-median.tif").path)
    def addition = source.duplicate()
    addition.getProcessor().add(35.0d)
    assert IJ.saveAsTiff(addition, new File(output, "fiji-add.tif").path)
    def subtraction = source.duplicate()
    subtraction.getProcessor().subtract(35.0d)
    assert IJ.saveAsTiff(subtraction, new File(output, "fiji-subtract.tif").path)
    source.getProcessor().setThreshold(200, 220, ImageProcessor.NO_LUT_UPDATE)
    def binary = ij.plugin.Thresholder.createMask(source)
    def mask = new ImagePlus("mask", binary)
    mask.calibration = source.calibration.copy()
    binary.setThreshold(255, 255, ImageProcessor.NO_LUT_UPDATE)
    def results = new ResultsTable()
    def analyzer = new ParticleAnalyzer(0, ij.measure.Measurements.AREA, results, 0, Double.POSITIVE_INFINITY)
    assert analyzer.analyze(mask)
    assert results.size() == 2
    assert [results.getValue("Area",0),results.getValue("Area",1)] == [20.0d,39.0d]
    assert IJ.saveAsTiff(mask, new File(output, "fiji-mask.tif").path)
    def eroded = mask.duplicate()
    eroded.getProcessor().erode(1, 0)
    assert IJ.saveAsTiff(eroded, new File(output,"fiji-erode.tif").path)
    def dilated = mask.duplicate()
    dilated.getProcessor().dilate(1, 0)
    assert IJ.saveAsTiff(dilated, new File(output,"fiji-dilate.tif").path)
    results.save(new File(output, "fiji-particles.csv").path)
    def rgb = new ImagePlus("RGB", new ColorProcessor(4, 3,
        [0xff0000,0x00ff00,0x0000ff,0xffffff,0x000000,0x808080,0x336699,0x66aacc,0x114477,0x778899,0x11cc44,0x332211] as int[]))
    def gray8 = new ImagePlus("gray 8", new ByteProcessor(4,3,[0,1,127,255,2,3,4,5,7,64,99,100] as byte[], null))
    def gray16 = new ImagePlus("gray 16", new ShortProcessor(4,3,[0,1,127,65535,300,400,1024,4096,7,16384,40960,200] as short[], null))
    def gray32 = new ImagePlus("gray 32", new FloatProcessor(4,3,[-1.5,0,0.25,0.5,1,2,3.125,4,16,-7,2e4,0.003] as float[]))
    [gray8,gray16,gray32,rgb].eachWithIndex { image, index ->
        String name = ["gray8","gray16","gray32","rgb"][index]
        assert IJ.saveAsTiff(image, new File(output, name + ".tif").path)
        if (index != 2) new FileSaver(image).saveAsPng(new File(output, name + ".png").path)
    }
    def nonfinite = new ImagePlus("nonfinite", new FloatProcessor(4, 3,
        [Float.NaN, 1, 2, Float.POSITIVE_INFINITY, 3, Float.NaN, 6, 8,
         9, 10, 11, Float.NEGATIVE_INFINITY] as float[]))
    assert IJ.saveAsTiff(nonfinite, new File(output, "nonfinite.tif").path)
    def number = { value -> Double.isFinite(value as double) ? value : value.toString() }
    def histEntry = { ImagePlus image, Roi roi, int bins, double min, double max ->
        if (roi != null) image.setRoi(roi) else image.deleteRoi()
        def stats = image.getStatistics(ij.measure.Measurements.AREA | ij.measure.Measurements.MEAN |
            ij.measure.Measurements.STD_DEV | ij.measure.Measurements.MIN_MAX, bins, min, max)
        [bins: bins, range: (min == 0d && max == 0d) ? null : [min, max],
            histMin: number(stats.histMin), histMax: number(stats.histMax), binSize: number(stats.binSize),
            counts: stats.histogram.toList(), count: stats.pixelCount, mean: number(stats.mean),
            min: number(stats.min), max: number(stats.max), stdDev: number(stats.stdDev)]
    }
    def analysis = [:]
    def customHistograms = [:]
    def sampleNames = ["gray8","gray16","gray32","rgb","nonfinite"]
    [gray8, gray16, gray32, rgb, nonfinite].eachWithIndex { image, index ->
        def data = [:]
        [whole: null, rectangle: new Roi(1,0,3,2), oval: new OvalRoi(0,0,4,3)].each { key, roi ->
            data[key] = histEntry(image, roi, 256, 0d, 0d)
        }
        String sampleName = sampleNames[index]
        def customCases = [:]
        if (sampleName == "gray8") {
            customCases["auto_16"] = histEntry(image, null, 16, 0d, 0d)
            customCases["explicit_16"] = histEntry(image, null, 16, 2d, 100d)
            customCases["rect_16"] = histEntry(image, new Roi(1,0,3,2), 16, 2d, 100d)
        } else if (sampleName == "gray16") {
            customCases["auto_10"] = histEntry(image, null, 10, 0d, 0d)
            customCases["explicit_10"] = histEntry(image, null, 10, 100d, 10000d)
            customCases["oval_10"] = histEntry(image, new OvalRoi(0,0,4,3), 10, 100d, 10000d)
        } else if (sampleName == "gray32") {
            customCases["auto_10"] = histEntry(image, null, 10, 0d, 0d)
            customCases["explicit_10"] = histEntry(image, null, 10, 0d, 10d)
            customCases["rect_10"] = histEntry(image, new Roi(1,0,3,2), 10, 0d, 10d)
        } else if (sampleName == "rgb") {
            customCases["auto_16"] = histEntry(image, null, 16, 0d, 0d)
            customCases["explicit_16"] = histEntry(image, null, 16, 10d, 200d)
        } else if (sampleName == "nonfinite") {
            customCases["auto_8"] = histEntry(image, null, 8, 0d, 0d)
            customCases["explicit_8"] = histEntry(image, null, 8, 1d, 10d)
            customCases["oval_8"] = histEntry(image, new OvalRoi(0,0,4,3), 8, 1d, 10d)
        }
        customHistograms[sampleName] = customCases
        image.calibration.pixelWidth = 0.5d
        image.calibration.pixelHeight = 1.5d
        [columns: new Roi(0,0,4,3), diagonal: new Line(0,0,3,2), reversed: new Line(3,2,0,0)].each { key, roi ->
            image.setRoi(roi)
            def profile = new ProfilePlot(image)
            data[key] = [values: profile.getProfile().collect(number), x: profile.getPlot().getXValues().toList()]
        }
        image.deleteRoi()
        analysis[sampleName] = data
    }
    def edges = new ImagePlus("edge particles", new ByteProcessor(9, 7))
    for (y in 0..3) for (x in 0..3) edges.getProcessor().set(x, y, 255)
    for (y in 3..5) for (x in 5..7) edges.getProcessor().set(x, y, 255)
    assert IJ.saveAsTiff(edges, new File(output, "edge-mask.tif").path)
    short[] polyPixels = new short[8 * 8]
    for (y in 0..<8) for (x in 0..<8) polyPixels[y * 8 + x] = (short)(10 + y * 20 + x * 5)
    def poly16 = new ImagePlus("poly 16", new ShortProcessor(8, 8, polyPixels, null))
    assert IJ.saveAsTiff(poly16, new File(output, "poly16.tif").path)
    def lineProfiles = [:]
    def calSpecs = [
        "1x1": [1.0d, 1.0d, "pixel"],
        "0.5x1.5mm": [0.5d, 1.5d, "mm"],
    ]
    def lineShapesFor = { String imageName ->
        imageName == "poly16" ? [
            poly3: new PolygonRoi([1,4,6] as int[], [1,3,2] as int[], 3, PolygonRoi.POLYLINE),
            poly2: new PolygonRoi([1,4] as int[], [1,3] as int[], 2, PolygonRoi.POLYLINE),
            free5: new PolygonRoi([1,2,4,5,6] as int[], [1,2,2,4,3] as int[], 5, PolygonRoi.FREELINE),
        ] : [
            polyline: new PolygonRoi([0,2,3] as int[], [0,2,1] as int[], 3, PolygonRoi.POLYLINE),
            freeline: new PolygonRoi([0,1,2,3] as int[], [2,1,2,0] as int[], 4, PolygonRoi.FREELINE),
        ]
    }
    [["poly16", poly16], ["gray8", gray8], ["gray16", gray16], ["gray32", gray32], ["rgb", rgb], ["nonfinite", nonfinite]].each { entry ->
        def (imgName, img) = entry
        def byCal = [:]
        calSpecs.each { calName, spec ->
            img.calibration.pixelWidth = spec[0]
            img.calibration.pixelHeight = spec[1]
            img.calibration.setUnit(spec[2])
            def byShape = [:]
            lineShapesFor(imgName).each { shapeName, roi ->
                img.setRoi(roi)
                def profile = new ProfilePlot(img)
                byShape[shapeName] = [values: profile.getProfile().collect(number), x: profile.getPlot().getXValues().toList()]
            }
            img.deleteRoi()
            byCal[calName] = byShape
        }
        img.calibration.pixelWidth = 1.0d
        img.calibration.pixelHeight = 1.0d
        img.calibration.setUnit("pixel")
        lineProfiles[imgName] = byCal
    }
    def poly16Roi = new PolygonRoi([1,5,6,2] as int[], [1,2,6,7] as int[], 4, Roi.POLYGON)
    def edgePolyRoi = new PolygonRoi([1,5,6,2] as int[], [1,2,4,5] as int[], 4, Roi.POLYGON)
    def processing = [:]
    [["gray16", gray16], ["gray32", gray32], ["nonfinite", nonfinite], ["poly16", poly16], ["edge-mask", edges]].each { entry ->
        def (name, image) = entry
        def ops = name == "edge-mask" ? [
            erode: { p -> p.erode(1, 0) },
            dilate: { p -> p.dilate(1, 0) },
        ] : [
            add: { p -> p.add(35.0d) },
            subtract: { p -> p.subtract(35.0d) },
            median: { p -> new ij.plugin.filter.RankFilters().rank(p, 2.0d, ij.plugin.filter.RankFilters.MEDIAN) },
            gaussian: { p -> new ij.plugin.filter.GaussianBlur().blurGaussian(p, 2.0d, 2.0d, 0.0002d) },
        ]
        def roisForImage = name == "poly16" ? [
            oval: new OvalRoi(1, 1, 6, 5),
            polygon: poly16Roi,
        ] : name == "edge-mask" ? [
            whole: null,
            rectangle: new Roi(1, 0, 3, 2),
            oval: new OvalRoi(1, 1, 6, 5),
            polygon: edgePolyRoi,
        ] : [
            whole: null,
            rectangle: new Roi(1, 0, 3, 2),
            oval: new OvalRoi(0, 0, 4, 3),
        ]
        ops.each { operation, apply ->
            roisForImage.each { range, roi ->
                def processor = image.getProcessor().duplicate()
                if (roi != null) {
                    if (roi.getMask() != null) processor.snapshot()
                    processor.setRoi(roi)
                }
                apply(processor)
                if (roi != null && roi.getMask() != null) processor.reset(roi.getMask())
                def values = (0..<(image.width * image.height)).collect { number(processor.getf(it)) }
                processing["${name}/${operation}/${range}"] = values
            }
        }
    }
    emit(new File(output, "fiji-processing.json"), processing)
    gray16.getProcessor().setMinAndMax(200, 4096)
    gray32.getProcessor().setMinAndMax(-2, 16)
    def conversions = [
        "u16-to-u8": gray16.getProcessor().convertToByte(true),
        "f32-to-u8": gray32.getProcessor().convertToByte(true),
        "f32-to-u16": gray32.getProcessor().convertToShort(true),
        "u8-to-u16": gray8.getProcessor().convertToShort(true),
        "u16-to-f32": gray16.getProcessor().convertToFloat(),
        "rgb-to-u8": rgb.getProcessor().convertToByte(true),
    ]
    conversions.each { name, processor ->
        assert IJ.saveAsTiff(new ImagePlus(name, processor), new File(output, name + ".tif").path)
    }
    def czt = new ImageStack(4, 3)
    for (t in 0..1) for (z in 0..2) for (c in 0..1)
        czt.addSlice(new ShortProcessor(4, 3, ([100*t+10*z+c] * 12) as short[], null))
    def hyper = new ImagePlus("CZT", czt)
    hyper.setDimensions(2,3,2)
    hyper.setOpenAsHyperStack(true)
    assert IJ.saveAsTiff(hyper, new File(output, "czt.tif").path)
    def gray8Stack = new ImageStack(4, 3)
    gray8Stack.addSlice(new ByteProcessor(4, 3, [10,12,14,16,18,20,22,24,26,28,30,40] as byte[], null))
    gray8Stack.addSlice(new ByteProcessor(4, 3, [50,55,60,65,70,75,80,85,90,100,110,120] as byte[], null))
    def gray8StackImp = new ImagePlus("gray8-stack", gray8Stack)
    assert IJ.saveAsTiff(gray8StackImp, new File(output, "gray8-stack.tif").path)
    def nonfiniteStack = new ImageStack(4, 3)
    nonfiniteStack.addSlice(new FloatProcessor(4, 3, [Float.NaN, -5, 0, Float.POSITIVE_INFINITY, 1, 2, 3, 4, 5, 6, 7, Float.NEGATIVE_INFINITY] as float[]))
    nonfiniteStack.addSlice(new FloatProcessor(4, 3, [10, 12, Float.NaN, 15, 20, Float.NEGATIVE_INFINITY, 25, 30, 35, 40, Float.POSITIVE_INFINITY, 50] as float[]))
    def nonfiniteStackImp = new ImagePlus("nonfinite-stack", nonfiniteStack)
    assert IJ.saveAsTiff(nonfiniteStackImp, new File(output, "nonfinite-stack.tif").path)
    def rgbStack = new ImageStack(4, 3)
    rgbStack.addSlice(rgb.getProcessor().duplicate())
    rgbStack.addSlice(new ColorProcessor(4, 3,
        [0x101010,0x202020,0x303030,0x404040,0x505050,0x606060,0x707070,0x808080,0x909090,0xa0a0a0,0xb0b0b0,0xc0c0c0] as int[]))
    def rgbStackImp = new ImagePlus("rgb-stack", rgbStack)
    assert IJ.saveAsTiff(rgbStackImp, new File(output, "rgb-stack.tif").path)
    def stackHistEntry = { ImagePlus image, Roi roi, int bins, double min, double max ->
        if (roi != null) image.setRoi(roi) else image.deleteRoi()
        def stats = new ij.process.StackStatistics(image, bins, min, max)
        [bins: bins, range: (min == 0d && max == 0d) ? null : [min, max],
            histMin: number(stats.histMin), histMax: number(stats.histMax), binSize: number(stats.binSize),
            counts: stats.histogram.toList(), count: stats.pixelCount]
    }
    def stackHistograms = [
        "gray8-stack": [
            whole_256: stackHistEntry(gray8StackImp, null, 256, 0d, 0d),
            auto_16: stackHistEntry(gray8StackImp, null, 16, 0d, 0d),
            explicit_16: stackHistEntry(gray8StackImp, null, 16, 20d, 90d),
        ],
        "czt": [
            auto_12: stackHistEntry(hyper, null, 12, 0d, 0d),
            rect_10: stackHistEntry(hyper, new Roi(1,0,3,2), 10, 0d, 0d),
            oval_8: stackHistEntry(hyper, new OvalRoi(0,0,4,3), 8, 10d, 110d),
        ],
        "nonfinite-stack": [
            auto_10: stackHistEntry(nonfiniteStackImp, null, 10, 0d, 0d),
            explicit_10: stackHistEntry(nonfiniteStackImp, null, 10, 0d, 30d),
        ],
        "rgb-stack": [
            auto_16: stackHistEntry(rgbStackImp, null, 16, 0d, 0d),
            explicit_16: stackHistEntry(rgbStackImp, null, 16, 10d, 200d),
        ],
    ]
    emit(new File(output, "fiji-analysis.json"), [
        interpolate: PlotWindow.interpolate,
        samples: analysis,
        customHistograms: customHistograms,
        stackHistograms: stackHistograms,
        lineProfiles: lineProfiles,
    ])
    def t1 = IJ.openImage(new File(inputs, "t1-head.tif").path)
    assert t1.stackSize == 129 && t1.calibration.pixelDepth == 1.5d
    [1, 65, 129].each { layer ->
        def plane = new ImagePlus("T1 " + layer, t1.getStack().getProcessor(layer).duplicate())
        assert IJ.saveAsTiff(plane, new File(output, "t1-layer-" + layer + ".tif").path)
    }
    assert new FileSaver(rgb).saveAsJpeg(new File(output, "rgb.jpg").path)
    assert new FileSaver(rgb).saveAsBmp(new File(output, "rgb.bmp").path)
    def rois = [
        new Roi(1,2,3,4), new OvalRoi(5,6,7,8),
        new PolygonRoi([4,15,6] as int[], [4,7,18] as int[], 3, Roi.POLYGON),
        new PolygonRoi([5,10,14,7] as int[], [6,5,14,16] as int[], 4, Roi.FREEROI),
        new Line(1,2,4,6), new PointRoi(7,9),
        new PolygonRoi([1,4,6] as int[], [1,3,2] as int[], 3, PolygonRoi.POLYLINE),
        new PolygonRoi([1,2,4,5,6] as int[], [1,2,2,4,3] as int[], 5, PolygonRoi.FREELINE),
    ]
    def stream = new ZipOutputStream(new FileOutputStream(new File(output,"Fiji-RoiSet.zip")))
    try {
        rois.eachWithIndex { roi, index ->
            roi.setName("shape-" + (index + 1))
            roi.setPosition(1, index + 1, 1)
            stream.putNextEntry(new ZipEntry(roi.name + ".roi"))
            stream.write(RoiEncoder.saveAsByteArray(roi))
            stream.closeEntry()
        }
    } finally { stream.close() }
    new RoiEncoder(new File(output,"Fiji-rectangle.roi").path).write(rois[0])
    new RoiEncoder(new File(output,"Fiji-polyline.roi").path).write(rois[6])
    new RoiEncoder(new File(output,"Fiji-freeline.roi").path).write(rois[7])
    emit(new File(output, "fiji-particles.json"), [count: results.size(),
        area: (0..<results.size()).collect { results.getValue("Area",it) }, unit: "mm^2"])
}

def verify = {
    def samePixels = { File a, File b ->
        def first = IJ.openImage(a.path)
        def second = IJ.openImage(b.path)
        assert first != null && second != null : [a,b]
        assert [first.width,first.height,first.bitDepth] == [second.width,second.height,second.bitDepth] : [a,b]
        assert first.getProcessor().pixels == second.getProcessor().pixels : [a,b]
    }
    ["gray8","gray16","gray32","rgb"].each { name ->
        samePixels(new File(rust, name + ".tif"), new File(output, "rust-" + name + ".tif"))
    }
    ["gray8","gray16","rgb"].each { name ->
        samePixels(new File(rust, name + ".tif"), new File(output, "rust-" + name + ".png"))
    }
    samePixels(new File(rust, "fiji-mask.tif"), new File(output,"rust-mask.tif"))
    File desktopMask = new File(output,"desktop-mask.tif")
    if (desktopMask.exists()) samePixels(new File(rust, "fiji-mask.tif"), desktopMask)
    File rotatedPath = new File(output, "desktop-rotated.tif")
    if (rotatedPath.exists()) {
        def original = IJ.openImage(new File(inputs, "calibration-slide-16bit.tif").path)
        def processor = original.getProcessor()
        processor.setRoi(1, 1, 3, 2)
        def rotated = processor.crop().rotateRight()
        def rustRotated = IJ.openImage(rotatedPath.path)
        assert [rustRotated.width, rustRotated.height, rustRotated.bitDepth] == [2, 3, 16]
        assert rustRotated.getProcessor().pixels == rotated.pixels
        def expectedFloat = rotated.convertToFloat()
        def rustFloat = IJ.openImage(new File(output, "desktop-f32.tif").path)
        assert rustFloat.bitDepth == 32 && rustFloat.getProcessor().pixels == expectedFloat.pixels
        def expected8 = expectedFloat.convertToByte(true)
        def rust8 = IJ.openImage(new File(output, "desktop-u8.png").path)
        assert rust8.bitDepth == 8 && rust8.getProcessor().pixels == expected8.pixels
    }
    def mask = IJ.openImage(new File(output,"rust-mask.tif").path)
    assert mask.calibration.unit == "mm" && mask.calibration.pixelWidth == 0.5d && mask.calibration.pixelHeight == 0.5d
    def rect = new RoiDecoder(new File(output,"Rust-rectangle.roi").path).getRoi()
    assert [rect.bounds.x,rect.bounds.y,rect.bounds.width,rect.bounds.height] == [1,2,3,4]
    ["polyline", "freeline"].each { kind ->
        def fijiRoi = new RoiDecoder(new File(rust, "Fiji-${kind}.roi").path).getRoi()
        def rustRoi = new RoiDecoder(new File(output, "Rust-${kind}.roi").path).getRoi()
        assert rustRoi.typeAsString == fijiRoi.typeAsString
        assert rustRoi.bounds == fijiRoi.bounds
        assert rustRoi.polygon.xpoints[0..<rustRoi.polygon.npoints] == fijiRoi.polygon.xpoints[0..<fijiRoi.polygon.npoints]
        assert rustRoi.polygon.ypoints[0..<rustRoi.polygon.npoints] == fijiRoi.polygon.ypoints[0..<fijiRoi.polygon.npoints]
    }
    def zip = new ZipFile(new File(output, "Rust-RoiSet.zip"))
    def decoded = []
    try {
        zip.entries().each { entry ->
            def roi = new RoiDecoder(zip.getInputStream(entry).bytes, entry.name).getRoi()
            def bounds = roi.getBounds()
            decoded << [name:roi.name, type:roi.typeAsString, c:roi.getCPosition(), z:roi.getZPosition(), t:roi.getTPosition(),
                bounds:[bounds.x,bounds.y,bounds.width,bounds.height]]
        }
    } finally { zip.close() }
    assert decoded.size() == 8
    assert decoded.collect { it.name } == (1..8).collect { "shape-" + it }
    assert decoded.collect { it.z } == (1..8).toList()
    def originalZip = new ZipFile(new File(rust, "Fiji-RoiSet.zip"))
    try {
        originalZip.entries().eachWithIndex { entry, index ->
            def roi = new RoiDecoder(originalZip.getInputStream(entry).bytes, entry.name).getRoi()
            def bounds = roi.getBounds()
            assert decoded[index].bounds == [bounds.x,bounds.y,bounds.width,bounds.height]
            assert decoded[index].type == roi.typeAsString
        }
    } finally { originalZip.close() }
    emit(new File(output,"fiji-readback.json"), [tiffTypes:4, pngTypes:3, maskPixels:3072,
        desktopMask:desktopMask.exists(), desktopTransforms:rotatedPath.exists(),
        calibratedPixelWidth:mask.calibration.pixelWidth, unit:mask.calibration.unit, rois:decoded])
}

if (System.getenv("IMAGEJRS_R0_SCENARIO") == "r2-verify") verify()
else fixtures()
new File(output,"r2-complete.txt").text = "OK\n"
System.exit(0)
