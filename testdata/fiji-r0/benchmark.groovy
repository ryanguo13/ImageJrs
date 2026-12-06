import ij.IJ
import ij.ImagePlus
import ij.Prefs
import ij.WindowManager
import ij.plugin.ZProjector

import java.awt.EventQueue
import java.awt.Rectangle
import java.awt.Robot
import java.awt.Toolkit

File inputs = new File(System.getenv("IMAGEJRS_R0_INPUTS"))
File output = new File(System.getenv("IMAGEJRS_R0_OUTPUT"))
String scenario = System.getenv("IMAGEJRS_R0_SCENARIO")
output.mkdirs()
int trials = 11

ImagePlus openImage(File file) {
    ImagePlus image = IJ.openImage(file.path)
    if (image == null) throw new IOException("Cannot open " + file)
    image
}

void onDesktop(Closure action) {
    EventQueue.invokeAndWait(action as Runnable)
    Toolkit.defaultToolkit.sync()
}

double elapsed(long start) {
    (System.nanoTime() - start) / 1_000_000.0d
}

int signature(Robot robot, Rectangle region) {
    def image = robot.createScreenCapture(region)
    int width = (int) region.width
    int height = (int) region.height
    Arrays.hashCode(image.getRGB(0, 0, width, height, null, 0, width))
}

double visibleUpdate(Robot robot, Rectangle region, Closure action) {
    int before = signature(robot, region)
    long start = System.nanoTime()
    onDesktop(action)
    while (signature(robot, region) == before) {
        if (elapsed(start) > 1500) throw new IllegalStateException("Canvas pixels did not change")
        Thread.sleep(1)
    }
    elapsed(start)
}

if (scenario == "batch") {
    def paths = new File(inputs, "batch").listFiles().findAll { it.name.endsWith(".tif") }.sort()
    assert paths.size() == 32
    long start = System.nanoTime()
    new File(output, "batch.csv").withWriter("UTF-8") { writer ->
        writer.writeLine("file,x,y,width,height,count,sum,mean")
        for (File path : paths) {
            def image = openImage(path)
            try {
                def processor = image.getProcessor()
                for (List bounds : [[65, 91, 32, 16], [960, 960, 128, 96]]) {
                    int x = bounds[0], y = bounds[1], width = bounds[2], height = bounds[3]
                    long sum = 0L
                    for (int row = y; row < y + height; row++) {
                        for (int col = x; col < x + width; col++) {
                            sum += processor.get(col, row)
                        }
                    }
                    image.setRoi(x, y, width, height)
                    def stats = image.getRawStatistics()
                    assert stats.pixelCount == width * height
                    assert stats.mean == sum / (double) stats.pixelCount
                    writer.writeLine([path.name, x, y, width, height, stats.pixelCount, sum, stats.mean].join(","))
                }
            } finally {
                image.close()
            }
        }
    }
    new File(output, "batch-inside-ms.txt").text = elapsed(start).toString() + "\n"
    System.exit(0)
}

if (scenario == "projection") {
    long start = System.nanoTime()
    def stack = openImage(new File(inputs, "projection-input.tif"))
    def result = ZProjector.run(stack, "max")
    def destination = new File(output, "projection-output.tif")
    IJ.saveAsTiff(result, destination.path)
    assert destination.length() >= 2048 * 2048 * 2
    new File(output, "projection-inside-ms.txt").text = elapsed(start).toString() + "\n"
    System.exit(0)
}

if (scenario == "browse") {
    def robot = new Robot()
    long start = System.nanoTime()
    def stack = openImage(new File(inputs, "t1-head.tif"))
    onDesktop { stack.show() }
    robot.waitForIdle()
    assert stack.window.showing && stack.currentSlice == 1 && stack.stackSize == 129
    double openMs = elapsed(start)
    start = System.nanoTime()
    for (int slice = 2; slice <= stack.stackSize; slice++) {
        int next = slice
        onDesktop { stack.setSlice(next) }
        robot.waitForIdle()
    }
    double traverseMs = elapsed(start)
    new File(output, "browse.txt").text = [openMs, traverseMs].join(",") + "\n"
    Thread.sleep(100)
    System.exit(0)
}

assert scenario == "desktop"
def timing = new File(output, "fiji-timing.csv")
timing.text = "scenario,trial,ms\n"
def log = { String name, int trial, double ms -> timing.append([name, trial, ms].join(",") + "\n") }
def source = new File(inputs, "t1-head.tif")
def projection = new File(inputs, "projection-input.tif")
def projected = new File(output, "projection-output.tif")
long maxHeap = Runtime.runtime.maxMemory()
new File(output, "fiji-benchmark-config.txt").text =
    "heap_bytes=" + maxHeap + "\nthreads=" + Prefs.getThreads() + "\n"

Robot robot = new Robot()
for (int trial = 0; trial < trials; trial++) {
    // File selection is already confirmed at the start of the measured interval.
    long start = System.nanoTime()
    def stack = openImage(source)
    onDesktop { stack.show() }
    robot.waitForIdle()
    assert stack.window.showing && stack.currentSlice == 1 && stack.stackSize == 129
    log("t1_open_and_show", trial, elapsed(start))

    start = System.nanoTime()
    for (int slice = 2; slice <= stack.stackSize; slice++) {
        int current = slice
        onDesktop { stack.setSlice(current) }
        robot.waitForIdle()
    }
    log("t1_traverse_and_paint", trial, elapsed(start))
    onDesktop { stack.close() }

    start = System.nanoTime()
    def large = openImage(projection)
    assert large.width == 2048 && large.height == 2048 && large.stackSize == 64
    def result = ZProjector.run(large, "max")
    IJ.saveAsTiff(result, projected.path)
    log("projection_open_max_save", trial, elapsed(start))
    assert projected.length() >= 2048 * 2048 * 2
    result.close()
    large.close()
}

def stack = openImage(source)
onDesktop {
    stack.show()
    stack.window.setLocation(60, 190)
    stack.window.toFront()
    WindowManager.setCurrentWindow(stack.window)
    stack.setSlice(65)
    stack.setDisplayRange(100, 350)
    stack.updateAndDraw()
}
robot.waitForIdle()
robot.delay(150)
def canvas = stack.canvas
def anchor = canvas.locationOnScreen
def region = new Rectangle((int) anchor.x + 110, (int) anchor.y + 110, 32, 32)
for (int trial = 0; trial < 100; trial++) {
    log("t1_slice_to_visible", trial, visibleUpdate(robot, region) {
        stack.setSlice(stack.currentSlice == 65 ? 66 : 65)
    })
    log("t1_zoom_to_visible", trial, visibleUpdate(robot, region) {
        if (canvas.magnification <= 1.0d) canvas.zoomIn(128, 128)
        else canvas.zoomOut(128, 128)
    })
    log("t1_contrast_to_visible", trial, visibleUpdate(robot, region) {
        double lower = stack.displayRangeMin == 100.0d ? 50.0d : 100.0d
        stack.setDisplayRange(lower, 350)
        stack.updateAndDraw()
    })
}
onDesktop { stack.close() }
new File(output, "benchmark-complete.txt").text = "OK\n"
System.exit(0)
