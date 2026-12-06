import groovy.json.JsonOutput
import ij.IJ
import ij.ImagePlus
import ij.Menus
import ij.Prefs
import ij.WindowManager
import ij.gui.Toolbar
import ij.measure.ResultsTable
import ij.process.ImageProcessor

import javax.imageio.ImageIO
import java.awt.Color
import java.awt.EventQueue
import java.awt.GraphicsEnvironment
import java.awt.Rectangle
import java.awt.Robot
import java.awt.Toolkit
import java.awt.Window
import java.awt.image.BufferedImage

File inputs = new File(System.getenv("IMAGEJRS_R0_INPUTS"))
File output = new File(System.getenv("IMAGEJRS_R0_OUTPUT"))
output.mkdirs()

ImagePlus openImage(String name) {
    ImagePlus image = IJ.openImage(new File(binding.getVariable("inputDirectory"), name).path)
    if (image == null) throw new IOException("Cannot open " + name)
    image
}

void writeJson(File file, Object value) {
    file.text = JsonOutput.prettyPrint(JsonOutput.toJson(value)) + "\n"
}

// Read exact raw samples as well as the actual Analyze > Measure row.
Map measure(ImagePlus image, int x, int y, int width, int height) {
    WindowManager.setCurrentWindow(image.window)
    image.setRoi(x, y, width, height)
    def stats = image.getRawStatistics()
    long sum = 0L
    ImageProcessor processor = image.getProcessor()
    for (int row = y; row < y + height; row++) {
        for (int column = x; column < x + width; column++) {
            sum += processor.get(column, row)
        }
    }
    IJ.run(image, "Measure", "")
    def table = ResultsTable.getResultsTable()
    int row = table.size() - 1
    [file: image.title, slice: image.currentSlice, roi: [x, y, width, height],
     count: stats.pixelCount, sum: sum, rawMean: stats.mean,
     measureMean: table.getValue("Mean", row), area: table.getValue("Area", row)]
}

// Composite only Fiji windows at their unscaled desktop positions on a neutral background.
void capture(File output, String state, Window... windows) {
    Robot robot = new Robot()
    Rectangle bounds = new Rectangle(windows[0].bounds)
    windows.each { bounds = bounds.union(it.bounds) }
    double scale = windows[0].graphicsConfiguration.defaultTransform.scaleX
    BufferedImage image = new BufferedImage((int) Math.ceil(bounds.width * scale),
        (int) Math.ceil(bounds.height * scale), BufferedImage.TYPE_INT_RGB)
    def graphics = image.createGraphics()
    try {
        graphics.color = Color.decode("#dce1e6")
        graphics.fillRect(0, 0, image.width, image.height)
        windows.each { Window window ->
            EventQueue.invokeAndWait({ window.toFront() } as Runnable)
            robot.waitForIdle()
            Toolkit.defaultToolkit.sync()
            robot.delay(130)
            Rectangle placed = window.bounds
            def pixels = robot.createMultiResolutionScreenCapture(placed).resolutionVariants.last()
            graphics.drawImage(pixels,
                (int) ((placed.x - bounds.x) * scale), (int) ((placed.y - bounds.y) * scale), null)
        }
    } finally {
        graphics.dispose()
    }
    ImageIO.write(image, "png", new File(output, state + ".png"))
}

void position(Window window, Rectangle screen, int x, int y) {
    EventQueue.invokeAndWait({ window.setLocation((int) screen.x + x, (int) screen.y + y) } as Runnable)
}

binding.setVariable("inputDirectory", inputs)
def toolbar = IJ.getInstance()
assert toolbar != null
def screen = GraphicsEnvironment.localGraphicsEnvironment.maximumWindowBounds
position(toolbar, screen, 24, 24)
def tool = Toolbar.getInstance()
writeJson(new File(output, "configuration.json"), [
    imageJ1: IJ.getFullVersion(), java: System.getProperty("java.runtime.version"),
    vendor: System.getProperty("java.vendor"), maxHeapBytes: Runtime.runtime.maxMemory(),
    threads: Prefs.getThreads(), processors: Runtime.runtime.availableProcessors(),
    defaultTool: tool.getToolName(), guiScale: Prefs.getGuiScale(),
    scaleX: toolbar.graphicsConfiguration.defaultTransform.scaleX,
    scaleY: toolbar.graphicsConfiguration.defaultTransform.scaleY,
    desktopDpi: Toolkit.defaultToolkit.screenResolution,
    visibleBounds: [screen.x, screen.y, screen.width, screen.height],
    shortcuts: Menus.getShortcuts().collectEntries { key, value -> [(key.toString()): value] },
    startupMacrosDir: IJ.getDirectory("macros"),
    resultsPrecision: Prefs.getInt("precision", 3),
])
capture(output, "01-toolbar", toolbar)

def first = openImage("calibration-slide-16bit.tif")
def second = openImage("t1-head-slice065-u16.tif")
first.show()
second.show()
def stackY = screen.height >= 800 ? 440 : 162
position(first.window, screen, 24, 162)
position(second.window, screen, 280, 162)
capture(output, "02-two-images", toolbar, first.window, second.window)

IJ.run(second, "Brightness/Contrast...", "")
def contrast = WindowManager.getWindow("B&C")
assert contrast != null
position(contrast, screen, 600, 162)
second.setDisplayRange(100, 350)
second.updateAndDraw()
capture(output, "03-brightness-contrast", toolbar, first.window, second.window, contrast)
contrast.dispose()

def firstRow = measure(first, 1, 1, 3, 2)
def secondRow = measure(second, 65, 91, 32, 16)
assert [firstRow.count, firstRow.sum, firstRow.rawMean] == [6, 59577, 9929.5d]
assert [secondRow.count, secondRow.sum, secondRow.rawMean] == [512, 60110, 117.40234375d]
assert firstRow.measureMean == firstRow.rawMean && firstRow.area == 6.0d
assert secondRow.measureMean == secondRow.rawMean && secondRow.area == 512.0d
def results = WindowManager.getWindow("Results")
assert results != null
position(results, screen, 600, 162)
capture(output, "04-results", toolbar, first.window, second.window, results)
ResultsTable.getResultsTable().save(new File(output, "Results.csv").path)

IJ.run("ROI Manager...")
def manager = ij.plugin.frame.RoiManager.getInstance()
manager.addRoi(second.roi)
position(manager, screen, 600, 162)
capture(output, "05-roi-manager", toolbar, first.window, second.window, manager)
manager.close()
results.dispose()
first.close()
second.close()

def stack = openImage("t1-head.tif")
stack.show()
position(stack.window, screen, 24, 162)
stack.setSlice(65)
capture(output, "06-stack", toolbar, stack.window)
def stackRow = measure(stack, 65, 91, 32, 16)
assert stackRow.rawMean == secondRow.rawMean
def depth = stack.stackSize
def calibration = stack.calibration
writeJson(new File(output, "measurements.json"), [
    singlePage: [firstRow, secondRow], sourceStack: stackRow,
    stackShape: [stack.width, stack.height, depth], zSpacing: calibration.pixelDepth,
    zUnit: calibration.getZUnit(),
])
stack.close()
new File(output, "reference-complete.txt").text = "OK\n"
System.exit(0)
