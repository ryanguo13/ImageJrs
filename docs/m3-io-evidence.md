# M3-01 TIFF 独立验收

2026-11-27，Windows 上通过。仓库公开的 `open_tiff` 和 `measure_rect` 验证了经典 TIFF 两种字节序、单 strip 和多 strip 的源像素与矩形测量。这里记录读取工作包的 M4 准入证据。

## 样本与互操作

| 新样本 | 预期布局及来源 | 字节数 | SHA-256 |
|---|---|---:|---|
| [u16-be.tif](../testdata/u16-be.tif) | 项目自制 5×4 教学网格的全部 20 个值。经典大端 TIFF，单页、BlackIsZero、未压缩 u16 单 strip，offset 8、40 字节。 | 198 | `68a1bd36002a94762da0cbba4326f841432fe32ddf9a583fa839b90e3ca18a52` |
| [u16-be-multistrip.tif](../testdata/u16-be-multistrip.tif) | 与小端 5×5 多 strip 样本相同的 25 个值。每 strip 最多 2 行，逻辑顺序中的物理 offsets 为 (38, 18, 8)，byte counts 为 (20, 20, 10)，两张外置 LONG 表分别位于 58 和 70。 | 232 | `f262ecd85cd8e4282c7f1aa7201a75674cdab1f839a3a3eab8968e44c94b34ef` |

两件样本沿用项目自制的像素数据和 CC0 1.0。按样本清单重建六件小样本，SHA-256 与各自记录相符。[像素表、许可和重建命令](../testdata/README.md)

Pillow 12.2.0 和 tifffile 2026.3.3（NumPy 2.4.4）分别解码了两件大端样本及其小端对照。四件样本逐像素符合预期，均为单页 u16，strip offsets、byte counts 和校准标签缺失也符合预期。全部解码结果在半开 ROI `[1,4) × [1,3)` 中得到 6 个像素、整数总和 59577、均值 9929.5。[外部解码脚本](../testdata/m3-io/verify_fixtures.py)

## 公开 API 验收

外部 Cargo probe 通过路径依赖编译仓库的 `imagejrs-core`。四件互操作样本及既有的缺省字段小端样本通过逐像素、探针 `(3,2) = 32773`、越界探针、未知物理间距和教学 ROI 校验。测量前后的源数组一致。`cargo +stable-x86_64-pc-windows-gnu test --offline --locked --workspace` 通过 31 项测试，其中 17 项为 core 集成测试。[外部 probe](../testdata/m3-io/probe.rs) · [core 集成测试](../crates/imagejrs-core/tests/open_tiff.rs)

| 控制组 | 观察到的结果 |
|---|---|
| 小端、大端 4096×4096 | 解码全部 16,777,216 个像素，物理间距未知。整图 ROI 得到计数 16777216、总和 503836573696、均值 30031。 |
| 大端 4096×4097 | 实际文件 33,563,046 字节，轴长和编码文件大小处于限额内。返回 `ResourceLimit`，诊断包含像素平面上限。 |
| 大端 32768×1 与 32769×1 | 轴长上限通过逐像素校验，整图 ROI 得到 32768 / 1055244288 / 32203.5。增加一列返回 `ResourceLimit`。 |
| 大端文件 67,108,864 与 67,108,865 字节 | 将有效 5×4 图像尾部用零填充。64 MiB 文件通过逐像素及教学 ROI 校验。增加一字节返回编码文件大小的 `ResourceLimit`。 |
| ImageDescription、XResolution、LZW、额外 IFD、大端与小端 BigTIFF 签名 | 均返回 `Unsupported`，诊断指出对应的元数据、压缩或容器限制。LZW 对照由 Pillow 实际压缩。 |
| Orientation 字段数错误、外置表重叠、外置表越过文件末尾、IFD 截断 | 均返回 `Corrupt`，诊断指出对应的结构错误。 |

独立子代理在新临时目录重建全部六件小样本，使用独立字段解析、Pillow 和公开 Rust API 复验两件大端样本。另从头编码了四件不同布局的小文件，覆盖两种字节序的内联和外置 SHORT strip 表及逆物理顺序。逐像素和教学 ROI 均通过。其独立大端文件也通过像素及轴长上限测试，并验证表重叠、截断和 ImageDescription 的拒绝分类。

## 实际文件读取基线

Windows 11 Pro build 26300 x64，Intel Core i5-12600KF（10 核、16 逻辑处理器），31.84 GiB 可见内存，临时目录位于本机 NTFS 的 C:。rustc 1.100.0、`stable-x86_64-pc-windows-gnu`、默认 Cargo release profile，离线锁定构建。probe 单线程调用 `open_tiff`。两个 4096×4096 文件各 33,554,854 字节，含 32 MiB 实际写入的源像素。逻辑上有 33 个 strip，前 32 个各 127 行，最后一个 32 行，物理布局逆序。像素值为 `(29*x + 123*(y mod 2)) mod 65536`。

每个输入先打开一次预热，再轮流用全新子进程各跑 9 次。表中为中位数 [最小值, 最大值]。各试次的实际工作集与当时的进程峰值工作集读数相等。

| 文件 | 读入墙钟 ms | 进程 CPU ms | 起始工作集 MiB | 返回时工作集及峰值 MiB |
|---|---:|---:|---:|---:|
| 4096×4096 小端 | 48.401 [42.634, 52.174] | 46.875 [31.250, 62.500] | 5.055 | 37.238 [37.207, 37.266] |
| 4096×4096 大端 | 46.820 [43.365, 51.662] | 46.875 [31.250, 46.875] | 5.055 | 37.238 [37.238, 37.273] |
| 4096×4097 像素超限 | 0.432 [0.374, 0.528] | 0 [0, 0] | 5.066 | 5.246 [5.211, 5.246] |
| 64 MiB + 1 字节文件超限 | 0.269 [0.211, 0.310] | 0 [0, 0] | 5.055 | 5.207 [5.203, 5.238] |

- 墙钟用 Rust `Instant` 包住 `open_tiff`，覆盖文件检查、打开、读入、解码和像素分配。编译、样本生成、进程启动、逐像素比较与 ROI 扫描均在计时区间外。
- 进程 CPU 使用两次同步间的 `TotalProcessorTime` 差值，包含用户态、内核态及少量同步与输出开销。实测会以约 15.625 ms 的步长变化。快速拒绝的读数低于该方法的分辨率。
- 进程仍持有已解码的平面时采集 `WorkingSet64` 与 `PeakWorkingSet64`。前者是该时点的驻留页，后者覆盖进程启动到本次采样期间的最高值。两者均包含程序和运行时的驻留页。证据范围是 Windows 热缓存 core 读入，冷盘、系统文件缓存占用、GUI 纹理和整个查看器进程的峰值未测。

## 复验

从仓库根目录运行。首次准备 Python 依赖缓存时，去掉第一条命令的 `--offline`。若 GNU 工具链需要外部 binutils，脚本会在可用时把本机临时目录的 `imagejrs-gui-m0-20261126/ucrt64/bin` 加入该进程的 PATH。

```powershell
uv run --offline --no-project --python 3.13 --with Pillow==12.2.0 --with tifffile==2026.3.3 --with numpy==2.4.4 -- python -B testdata/m3-io/verify_fixtures.py
$m3Scratch = Join-Path $env:TEMP ('imagejrs-m3-io-' + [guid]::NewGuid().ToString('N'))
pwsh -NoProfile -File testdata/m3-io/run.ps1 -ScratchDirectory $m3Scratch
Import-Csv -LiteralPath (Join-Path $m3Scratch baseline.csv)
```

复验需要约 230 MiB 临时空间。样本、外部 Cargo 工程及逐次读数 `baseline.csv` 都生成在 `$m3Scratch`，可在复核后删除。[样本及负例生成器](../testdata/m3_io_cases.py) · [Windows 执行脚本](../testdata/m3-io/run.ps1)
