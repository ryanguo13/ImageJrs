# M4-03　ImageJ 官方样图对照

2026-11-27 在 Windows 上用 ImageJ1 1.54g99 打开原图，并用 ImageJRS 的读取库、CLI 和桌面视图核对矩形选区的原始强度。原文件和单层副本保存在本机 `C:\Users\jguo121\Downloads\ImageJRS-M4`。仓库保存复验脚本、宏及包含来源、字节数、SHA-256 和预期读数的清单。官方样图和运行包由复验脚本从上游取得。[官方下载页](https://imagej.net/ij/download.html) · [ImageJ 1.54g 样图菜单配置](https://raw.githubusercontent.com/imagej/ImageJ/v1.54g/IJ_Props.txt) · [版本和校验清单](../testdata/imagej-reference/manifest.json)

## 实测结果

两张图使用相同的零起点矩形 `[65,97) × [91,107)`。左上角为 (65, 91)，宽 32、高 16，包含右下角像素 (96, 106)。对照宏由本项目编写，在官方 ImageJ1 中运行，调用 `makeRectangle` 和 `getRawStatistics`，并用原始强度直方图求和。ImageJRS 直接对源像素求和。[实际执行的宏](../testdata/imagej-reference/roi.ijm) · [ImageJ 宏函数说明](https://imagej.net/ij/developer/macro/functions.html)

| 样本 | ImageJ1 参考结果（像素数 / 总和 / 均值） | ImageJRS 实测 |
|---|---|---|
| [T1 Head 原始栈](https://imagej.net/ij/images/t1-head.zip)，256 × 256 × 129，16 位，第 65 层（从 1 起算） | 512 / 60110 / 117.40234375 | 直接读原始多页 TIFF 报告 additional IFD。抽出的单页 u16 TIFF 在 CLI 和 Windows 矩形拖选中均得到完全相同的三项读数 |
| [Gel 原始 GIF](https://imagej.net/ij/images/gel.gif)，276 × 467，8 位 | 512 / 73116 / 142.8046875 | 原始 GIF 返回 Unrecognized TIFF signature。混合批任务记录这项失败后继续测量下一张受支持的图 |

下载的 `t1-head.zip` 内含大端经典 TIFF `t1-head.tif`。派生文件 `t1-head-slice065-u16.tif` 以小端经典 TIFF 保存第 65 层，采用一页一条带、无压缩、BlackIsZero 灰度和单通道 u16。适配保留该层全部 65,536 个原始像素及其 XY 顺序，逐像素比对通过。选层舍弃其余层，重编码省略原图的描述和空间标定，其中原图层间距为 1.5 mm。ImageJRS 显示 Physical spacing unknown。Gel 原件的签名为 GIF89a。[取层与编码脚本](../testdata/imagej-reference/replay.py) · [逐像素与会话校验](../testdata/imagej-reference/probe.rs)

T1 原图带空间标定，ImageJ1 读取到的强度标定状态为关闭。将显示范围从 3–521 调至 100–350 后，原始测量仍为表中数值。再在内存中施加 `100 + 2 × 原始强度` 的测试标定时，`getStatistics` 的均值为 334.8046875，`getRawStatistics` 的均值仍为 117.40234375。ImageJRS 恢复两个显示范围下的会话后均返回相同的源像素测量。Beta 的兼容声明限于上述原始强度行为，测试宏由上游 ImageJ 执行。此证据支持延后通用宏兼容层，后续可依据具体工作流重新评估。[参考运行器](../testdata/imagej-reference/reference.js)

混合批次按 T1 原件、Gel、T1 单页的顺序返回 `unsupported_tiff`、`unrecognized_format` 和成功测量，退出码为 1。独立复核从官方源重新下载，经 tifffile 解码后与单页逐点比对，并另编译 Windows GNU harness 实测核心库的数值与格式拒绝。ImageJ1 参考宏也用独立下载的原件重跑成功。复核者与主执行同属 Codex 模型系列。

## 在 Windows 复跑

在仓库根目录运行下列 PowerShell 命令。需要 Python 3、curl、Windows GNU Rust 工具链及其链接器。先构建 CLI 和查看器以备齐依赖，脚本的 Rust harness 使用离线构建。脚本校验下载的 ImageJ、样图和派生单页，再调用参考宏、Rust 库和 ImageJRS CLI。全部预期结果匹配时返回 0。[官方 Windows 运行包](https://wsr.imagej.net/distros/win/ij154-win-java8.zip)

```powershell
$samples = Join-Path $env:USERPROFILE 'Downloads/ImageJRS-M4'
$ucrt = Join-Path $env:TEMP 'imagejrs-gui-m0-20261126/ucrt64/bin'
if (Test-Path -LiteralPath $ucrt) { $env:Path = "$ucrt;$env:Path" }
cargo +stable-x86_64-pc-windows-gnu build --locked -p imagejrs-cli -p imagejrs-viewer
python -B testdata/imagej-reference/replay.py --samples "$samples" --cli target/debug/imagejrs-cli.exe
.\target\debug\imagejrs-viewer.exe "$samples/t1-head-slice065-u16.tif"
```

网络直连失败时，给 Python 命令加 `--proxy http://127.0.0.1:8890` 或 `--proxy http://127.0.0.1:7890`。已有官方运行包时可加 `--runtime-zip <文件路径>`。在桌面选 **Rectangle ROI**，从 (65, 91) 像素中心拖到 (96, 106) 像素中心，核对计数、总和和均值。
