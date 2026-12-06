import ij.IJ

File output = new File(System.getenv("IMAGEJRS_R0_OUTPUT"))
File fijiOutput = new File(System.getenv("IMAGEJRS_R0_FIJI_OUTPUT"))
File alternate = new File(output, "alternating.csv")
if (alternate.isFile()) {
    for (trial in 0..10) {
        def fiji = IJ.openImage(new File(output, trial + "-projection-Fiji/projection-output.tif").path)
        def rust = IJ.openImage(new File(output, trial + "-projection-Rust/projection-output.tif").path)
        assert fiji != null && rust != null
        assert [fiji.width, fiji.height, fiji.bitDepth] == [2048, 2048, 16]
        assert [fiji.width, fiji.height, fiji.bitDepth] == [rust.width, rust.height, rust.bitDepth]
        assert Arrays.equals((short[]) fiji.getProcessor().pixels, (short[]) rust.getProcessor().pixels)
        def readRows = { String app ->
            def lines = new File(output, trial + "-batch-" + app + "/batch.csv").readLines("UTF-8")
            assert lines[0] == "file,x,y,width,height,count,sum,mean"
            lines.drop(1).collect { line ->
                def fields = line.split(",")
                fields[0..6] + Double.parseDouble(fields[7])
            }
        }
        def fijiRows = readRows("Fiji")
        assert fijiRows.size() == 64 && fijiRows == readRows("Rust")
    }
    new File(output, "projection-verified.txt").text =
        "11 projection pairs matched every one of 4194304 u16 pixels. 11 batch pairs matched all 64 rows.\n"
    System.exit(0)
}
def fiji = IJ.openImage(new File(fijiOutput, "projection-output.tif").path)
def rust = IJ.openImage(new File(output, "rust-projection.tif").path)
assert fiji != null && rust != null
assert [fiji.width, fiji.height, fiji.bitDepth] == [2048, 2048, 16]
assert [fiji.width, fiji.height, fiji.bitDepth] == [rust.width, rust.height, rust.bitDepth]
assert Arrays.equals((short[]) fiji.getProcessor().pixels, (short[]) rust.getProcessor().pixels)
new File(output, "projection-verified.txt").text = "Fiji read both unsigned 16-bit TIFFs and matched all 4194304 pixels.\n"
System.exit(0)
