# Fiji 桌面对照与 Windows 试用

2026-11-28 在同一台 Windows 11 Pro（26300）执行。机器为 i5-12600KF、10 核 16 线程、约 32 GiB 内存、GeForce RTX 5060，Windows 桌面缩放 150%（144 DPI）。安装、输入和输出均位于 XPG GAMMIX S70Q NVMe 的 C 盘。

## R0　固定参考安装

采用官方 Fiji Latest Windows x64 归档 `20261123-0817`，ZIP 大小 706,137,361 字节，实测 SHA-256 为 `c13ec091cd0bb0ecd9c48273eece5cc087e3b196b45af160c5cdbc503cebeb4b`。归档内 Fiji 构件为 2.18.1-SNAPSHOT，主窗显示 ImageJ2 2.18.0 和 ImageJ1 1.54p。运行时报告 ImageJ1 1.54p99 与 Azul Zulu Java 21.0.13.1+2-LTS。归档数据库配置一个官方 Fiji-Latest 更新站点，时间戳 `20261123132758`。采集时禁止启动自动更新检查，保留发行包自带插件、StartupMacros 和默认矩形工具。`StartupMacros.fiji.ijm` 的 SHA-256 为 `c8b9406a7d1d0be7186b216af396407dcca1751594fcd504a42f4835a6987ae9`。脚本设 4 GiB Java 堆上限，Fiji 报告 16 个处理线程，Results 默认显示三位小数。实际快捷键映射与运行配置见原始 JSON。 [官方归档](https://downloads.imagej.net/fiji/archive/latest/20261123-0817/) · [运行配置](../target/fiji-r0/results/configuration.json)

同机保留了六个状态的物理像素截图。参考脚本打开原图窗口，设置矩形，并明确指定执行 Measure 的目标图，避免自动化窗口激活时序干扰参考读数。截图按窗口位置合成，保留窗口尺寸。 [空工具栏](../target/fiji-r0/results/01-toolbar.png) · [双图](../target/fiji-r0/results/02-two-images.png) · [亮度与对比度](../target/fiji-r0/results/03-brightness-contrast.png) · [Results](../target/fiji-r0/results/04-results.png) · [ROI Manager](../target/fiji-r0/results/05-roi-manager.png) · [原始栈第 65 层](../target/fiji-r0/results/06-stack.png)

| 输入和矩形（零起点 X、Y、宽、高） | 像素数 | 源像素总和 | 精确均值 | Fiji Results 显示 |
|---|---:|---:|---:|---:|
| 5 × 4 校验图 (1, 1, 3, 2) | 6 | 59577 | 9929.5 | 9929.500 |
| T1 第 65 层单页 (65, 91, 32, 16) | 512 | 60110 | 117.40234375 | 117.402 |
| T1 原始栈第 65 层，同上 | 512 | 60110 | 117.40234375 | 117.402 |

T1 原始栈为 256 × 256 × 129，层距 1.5 mm。第 65 层矩形的面积为 1152.0023040034562 mm²。投影输入为 2048 × 2048 × 64 u16，无压缩。批处理有 32 个 2048 × 2048 u16 文件，矩形为 (65, 91, 32, 16) 与 (960, 960, 128, 96)。生成器固定 Python MT19937 种子 20261128。 [输入大小与哈希](../target/fiji-r0/inputs/inputs.json) · [Fiji 测量 JSON](../target/fiji-r0/results/measurements.json) · [Fiji Results CSV](../target/fiji-r0/results/Results.csv)

| Fiji 场景 | 首次 ms | 后十次中位数 ms | P95 ms |
|---|---:|---:|---:|
| 启动至工具栏可见且响应 | 5993.09 | 4810.47 | |
| 打开 T1 至首层显示 | 325.80 | 156.36 | |
| 遍历并等待绘制 129 层 | 1977.19 | 1880.77 | |
| 打开、最大强度投影、保存 | 911.01 | 757.56 | |
| 批量读取、测量、写表及退出 | 12167.58 | 12227.57 | |
| 切层至画面更新 | | | 7.84 |
| 缩放至画面更新 | | | 28.44 |
| 灰度范围调整至画面更新 | | | 13.73 |

Fiji 启动、桌面和批量进程观测峰值工作集依次为 601,735,168、2,273,128,448 和 660,029,440 字节。每种交互采样 100 次，起点为脚本向 AWT 提交操作，终点为屏幕区域像素变化。首轮指当前测试会话的首次运行，操作系统文件缓存没有清空。 [桌面原始耗时](../target/fiji-r0/perf/fiji-timing.csv) · [进程耗时及内存](../target/fiji-r0/perf/fiji-process-timing.csv)

## R1　Windows 便携试用

本机试用包为 [ImageJRS-R1-Windows-x64.zip](../target/fiji-r1/ImageJRS-R1-Windows-x64.zip)。其中的构建版本为 0.1.0，工具链为 Rust 1.100.0 Windows x86_64 GNU，ZIP SHA-256 为 `087b3ac90ff06d06b62ef690c5af1ad11ec6c44b5c7e837a851771127d2e1b81`。包内含源码哈希清单与依赖许可材料。

1. 解压 ZIP 并启动 `ImageJRS-0.1.0/imagejrs-viewer.exe`。便携包中有校验图，T1 第 65 层单页位于 [本机固定输入目录](../target/fiji-r0/inputs/t1-head-slice065-u16.tif)。
2. 在紧凑主窗通过 **File › Open** 分别选择 `calibration-slide-16bit.tif` 和 `t1-head-slice065-u16.tif`。单击第一张图，选矩形工具，从像素 (1, 1) 中心拖到 (3, 2) 中心，选择 **Analyze › Measure**。
3. 用 **Window** 菜单切到 T1，在 (65, 91) 至 (96, 106) 之间拖选。用 **Image › Adjust › Brightness/Contrast** 或 **Shift+C** 调显示范围。回到 T1 图像窗按 **Ctrl+M**。图像底部显示选区坐标与尺寸。
4. 用 **Window** 菜单或鼠标切回校验图，核对第一张图选区和 Results 的两行。在 Results 中选行，可用 **Shift** 扩展范围，按 **Ctrl+C** 复制。用 Results 的 **File › Save As** 保存 CSV，并重读 Mean 列。把图像窗关闭一张，确认剩余图仍可测。

Windows 自动化在解压后的包上经过了两个原生打开对话框、两个独立图像窗、鼠标矩形、Window 菜单切换、Analyze 菜单和 Ctrl+M、B&C、Results 保存与重读、关闭及再次测量。两行精确均值分别为 **9929.5** 和 **117.40234375**，总和分别为 59577 和 60110。旧单 ROI CSV 和会话通过旧界面的跨进程回归，旧 JSON 批处理和扩展依照工作区测试回归。 [保存并重读的 CSV](../target/fiji-r1/portable-smoke/Results.csv) · [同一 DPI 的并排截图](../target/fiji-r1/Fiji-ImageJRS-Results.png) · [关闭后第三次 Measure](../target/fiji-r1/portable-smoke/05-repeat-after-close.png)

熟悉 Fiji 的独立试用者需记录入口是否容易找到、窗口焦点是否稳定以及复制和保存是否符合预期。当前预览的工具栏只有矩形、放大和拖动三项，Process、Plugins 尚无 R1 可用命令。长文件名在小窗口标题栏会截断。菜单展开会临时加高主工具窗。校验图默认放大以便选中逐像素坐标。R1 的三个独立面板和工具窗密度仍有视觉差异。人工验收和发布决定由试用者与项目负责人记录。

## R2　基础命令与科学输出

R1 ZIP 使用单页读取路径。现有源码新增 16 位灰度 TIFF 栈、C/Z/T 导航、当前通道和时点的最大强度 Z 投影、当前平面另存 TIFF，及 ImageJ TIFF 的 XY 标定和 Z 层距读取。T1 原始 TIFF 的 Windows 桌面测试从 File 打开并以 `]` 导航至第 65 层，框选后实测 512 像素、总和 60110、均值 117.40234375、面积 1152.002304003456 mm²。Fiji 重读 Rust 的合成投影 TIFF，2048 × 2048 的 4,194,304 个 u16 像素全部与 Fiji 投影相等。 [栈测量 CSV](../target/fiji-r2/stack-smoke/Results.csv) · [栈截图](../target/fiji-r2/stack-smoke/06-stack-results.png) · [投影读回](../target/fiji-r3/projection-verified.txt)

| 命令与入口 | 已执行的对照 | 剩余差异和验收 |
|---|---|---|
| File › New（Ctrl+N）、Open（Ctrl+O）、Save As | Windows 新建和打开已回放。Fiji 重读 Rust 另存的 8/16 位灰度、float32 灰度和 RGB8 TIFF，逐像素相等。8/16 位灰度和 RGB8 PNG 互读通过。读取 RGB PNG/JPEG/BMP 得 4 × 3 RGB，Gel GIF 同 ROI 为 512 / 73116 / 142.8046875。Wave 2 新增多帧 GIF 栈解码及快速多页 TIFF 解码，与既有解码器逐样本一致。 | PNG 目前输出像素，标定往返用 TIFF。透明、16 位 RGB 及厂商格式尚待覆盖。 |
| Image › Stacks、Lookup Tables，Image › Adjust › Brightness/Contrast（Shift+C） | T1 第 1、65、129 层与 Fiji 逐样本相等。C/Z/T 样本为 2 × 3 × 2，12 个平面按 C 最快。Windows 使用三个滑块依次得到 0、1、11、111，C2/T2 投影得到 121。Fire 色表 256 项与固定 Fiji 完全一致。T1 桌面实测第 65 层及 1.5 mm 层距。Wave 2 新增多通道 `Composite` 合成显示（饱和加性 RGB 混合）及 6 种 LUT（`Red`、`Green`、`Blue`、`Cyan`、`Magenta`、`Yellow`）。 | 多通道 `Composite` 与新 LUT 的真机桌面截图对照仍待补采。 |
| 矩形、椭圆、多边形、自由手绘、直线、点、折线（Polyline）、自由线（Freeline），Analyze › Tools › ROI Manager（T 添加） | Fiji 与 Rust 双向读取单矩形/折线/自由线 `.roi` 及八种形状 ZIP（含 `PolygonRoi.POLYLINE` 与 `PolygonRoi.FREELINE`），保持类型、边界、名称、顺序、顶点坐标及 C/Z/T 位置，`R2Verify` 通过。Windows 验证添加、恢复矩形并测量，直线手柄编辑前后实测长度符合预期。 | 整数坐标。复合、样条和亚像素轮廓留待覆盖。椭圆、点、多边形及折线/自由线手柄仍需逐项桌面对照。 |
| Analyze › Set Scale、Set Measurements、Measure（Ctrl+M）、Histogram（Ctrl+H）、Plot Profile（Ctrl+K） | T1 标定面积与 Fiji 相差约 2.3×10⁻¹³ mm²。校验矩形的样本标准差为 12600.404402240429。Set Scale 设置 0.5 单位/像素后，桌面斜线测得 1.8027756377319946。灰度 8/16/32 位、RGB、含 NaN/±∞ 的 float32 及 `poly16` 样本对照全图、矩形、椭圆、自定义分箱、整栈直方图与 `Polyline`/`Freeline` 剖面，共计 **80 组**分析对照全部通过（30 组基础直方图与剖面、14 组自定义分箱、10 组整栈/带选区栈直方图、26 组 `1×1` 与 `0.5×1.5 mm` 标定下的 `Polyline`/`Freeline` 剖面）。剖面距离与强度在 `10⁻¹⁰` 内一致，非有限值的位置和符号一致。Windows 核对了两种图表复制出的可读数据。 | 折线/自由线桌面 `Plot Profile` 剪贴板复制仍待真机回放对照。 |
| Edit › Undo/Copy/Paste，Image › Duplicate、Crop、Transform、Type | Windows 回放 Duplicate、Copy/Paste、Flip Horizontally 和 Undo，复制图与恢复后的原图均测得 9929.5。用 Crop、顺时针旋转、Type 和 Save As 输出 16 位 TIFF、float32 TIFF 与 8 位 PNG，Fiji 读回三份输出，与自身生成的像素相等。六种类型转换与 Fiji 逐像素相等，u16 转 u8 的显示范围固定为 200–4096，float32 转 u8、u16 固定为 −2–16。 | 剪贴板限应用内同类型图像。Duplicate 复制当前层或选区包围框。 |
| Image › Adjust › Threshold，Process › Binary，Process › Filters / Math，Analyze › Analyze Particles | 以 Sigma 2、Median 半径 2、常数 ±35 对照全图、矩形、椭圆（Oval）与多边形（Polygon）选区，含非有限值（NaN/±∞）float32 与贴边掩膜，共计 52 组处理对照全部通过。Wave 2 接入并行 Gaussian、Median 与 Max-Z 投影，单测验证 512×512 与串行位一致。u16 样本 Gaussian 选区内最大误差 0，float32 最大绝对误差 0.000244140625；Median、加减及贴边 Erode/Dilate 选区内逐像素相等。桌面 Threshold 面板支持整栈应用选项（`desktop_plot_and_threshold_stack_panel_initialize` 单测覆盖）；阈值 200–220 白色前景掩膜每层得 2 个对象（20 与 39 mm²），单层及两层整栈回放均通过。Fiji 重开桌面另存 TIFF，3,072 像素及 0.5 mm 标定匹配。 | 更多参数及其余整栈命令仍待逐项验收。Analyze Particles 当前验证二值掩膜和面积范围。 |

双粒子源 TIFF SHA-256 为 `0c1794df352371215e4a978ac7abe3a93c175339738d2c06fea10ddb30c4c8a7`，C/Z/T 对照图为 `23b88a37a9765b75c6a19f98c56953e3dc5e6c74b3c34f147955b5c6509864e2`。R2 已验证代表工作流，完整逐命令准入仍按表中剩余差异跟踪。 [Fiji 读回与 ROI 明细](../target/fiji-r2/output/fiji-readback.json) · [双粒子桌面 CSV](../target/fiji-r2/output/Results.csv) · [双粒子桌面截图](../target/fiji-r2/output/particles-results.png) · [两层整栈测量](../target/fiji-r2/particles-stack/Results.csv) · [编辑回归 CSV](../target/fiji-r2/commands/Results.csv) · [C/Z/T 桌面记录](../target/fiji-r2/hyperstack/Results.csv)

固定 Fiji 的 16 位分箱步长为 `(max - min + 1) / 256`。RGB 默认统计的整图均值为 102.75，按像素先将三通道平均值取整。剖面采用 Fiji 默认的双线性采样，直线距离受 X/Y 标定影响，`Polyline`/`Freeline` 按 ImageJ1 `getIrregularProfile` 以 0.01 px 步进与 `cal.pixelWidth` 导出步长。0.5 × 1.5 mm 对照样本的斜线采样距离步长为 0.9302605094 mm。含非有限值的浮点图保留 8 个有效统计样本，均值为 6.25。矩形剖面按列忽略 NaN，斜线及折线/自由线剖面保留与 Fiji 相同的非有限结果。Wave 2 将分析对照报告由 54 组扩展至 80 组（含 26 组 `Polyline`/`Freeline` 剖面）。 [Fiji 原始测值](../target/fiji-r2/fixtures/fiji-analysis.json) · [Rust 对照报告（80 组）](../target/fiji-r2/output/analysis-verified.txt) · [桌面直方图数据](../target/fiji-r2/analysis-desktop/histogram.tsv) · [桌面剖面数据](../target/fiji-r2/analysis-desktop/profile.tsv) · [ImageJ ProfilePlot 接口](https://imagej.net/ij/developer/api/ij/ij/gui/ProfilePlot.html)

贴边白色目标的腐蚀按图像外侧为黑色背景处理。多边形（`Selection::Polygon`）以像素中心 `(x + 0.5, y + 0.5)` 判定选区内像素；Fiji 1.54p 在 `poly16/gaussian/oval`（8 像素）、`poly16/gaussian/polygon`（16 像素）与 `edge-mask/dilate/oval`（3 像素）上改写了选区外像素，而 ImageJRS 保持选区外像素不变并在选区内满足容差（float32 Gaussian 回归绝对容差 0.0005、8/16 位 Gaussian 为 1 灰度级，其余滤波和形态学对照要求像素完全相等）。 [Fiji 像素输出](../target/fiji-r2/fixtures/fiji-processing.json) · [52 组处理对照](../target/fiji-r2/output/processing-comparison.txt)

## R3　Windows 同机复验

每端运行 11 次，每对调换运行先后顺序。投影从读输入到写完输出计时，Fiji 预先启动 Java，Rust 流式读取 IFD 并原子写出。批处理从独立进程启动计至退出，固定同样的 32 张图与两个矩形。Fiji 进程会初始化 JVM 和 SciJava，Rust 进程直接执行，批量数字包括这段启动开销。工作集是 Windows 观测到的进程峰值。

| 场景 | Fiji 首次 / 热中位数 ms | ImageJRS 首次 / 热中位数 ms | Fiji / ImageJRS 峰值 MiB |
|---|---:|---:|---:|
| 工具栏可操作 | 5270.00 / 4259.59 | 332.56 / 325.73 | 574.3 / 71.4 |
| T1 首层窗口 | 285.50 / 204.55 | 108.91 / 123.27 | 540.3 / 156.4 |
| T1 遍历 129 层 | 1839.93 / 1798.71 | 2721.27 / 2753.02 | 540.3 / 156.4 |
| 全栈最大值投影 | 874.08 / 746.20 | 261.12 / 253.06 | 1005.9 / 21.4 |
| 32 图批量分析 | 11062.23 / 11436.31 | 260.34 / 250.33 | 644.2 / 12.8 |

投影约 **2.95×**，批量约 **45.68×**。投影的 11 对输出均有 4,194,304 个精确匹配像素，批处理的 11 对表均有 64 行精确匹配。整栈遍历本次耗时约为 Fiji 的 1.53 倍。Fiji 采样在 AWT 队列内驱动切层，再等待绘制，Rust 回放从外部发送按键并等待屏幕区域变化，遍历耗时包含两种驱动开销。对照保持解码模式、采集起止事件与原始样本可追溯。 [交替跑分](../target/fiji-r3/final-alternate/alternating.csv) · [投影和批表读回](../target/fiji-r3/final-alternate/projection-verified.txt) · [桌面交替原始记录](../target/fiji-r3/desktop-paired/desktop-paired.csv)

最终 Windows 复盘包的滚轮切层、缩放、灰度范围 P95 分别为 **41.55、41.85、14.90 ms**，各 100 次，均达到 50 ms 目标。Fiji 基线从 AWT 动作计时，Rust 从 Windows 外部输入计时。灰度范围采样在 T1 原图上交替调整两个显示黑点。R3 性能数据是本机工程测量，独立试用、其他平台以及发布签核仍由项目负责人安排。 [交互的 300 个采样](../target/fiji-r3/windows-20261128-r2-interaction/interaction.csv)

Windows 复盘包附源码哈希清单、构建环境、依赖许可和归档哈希。上一轮复盘包 SHA-256 为 `1f92c1894eaed945acfb9b62fae04a6f362ab877e04655ca18c79bac0b4ca920`。其解压查看器通过双图、单层与整栈粒子工作流。 [上一轮复盘包](../target/fiji-r3/ImageJRS-Windows-x64-20261128-r2.zip) · [上一轮双图测量 CSV](../target/fiji-r3/windows-20261128-r2-r1/Results.csv)

2026-11-28 最新 Windows x64 复盘包 SHA-256 为 `5eeccd8dfa2b22dbe762c3c77b5befbe9222bed5658d1c7661ac011cd313576d`。启动 `ImageJRS-0.1.0/imagejrs-viewer.exe`，按上文 R1 步骤打开两张图。压缩包清单和源码哈希核对通过，包内 CLI、独立扩展和双图桌面已复跑。此包包含更新后的试用说明，查看器可执行文件与完成图表、粒子及交互复测的分析包逐字节相同。 [最新 Windows 复盘包](../target/fiji-r3/ImageJRS-Windows-x64-20261128-review.zip) · [哈希文件](../target/fiji-r3/ImageJRS-Windows-x64-20261128-review.zip.sha256) · [同 DPI 双图对照截图](../target/fiji-r3/Fiji-ImageJRS-Results-20261128.png) · [双图测量 CSV](../target/fiji-r3/windows-20261128-review-r1/Results.csv) · [图表桌面数据](../target/fiji-r3/windows-20261128-analysis-charts/profile.tsv) · [整栈粒子 CSV](../target/fiji-r3/windows-20261128-analysis-particles/Results.csv) · [Fiji 重读](../target/fiji-r3/final-fiji-readback/fiji-readback.json)

分析改动后的 11 对交替运行继续得到精确输出，投影各匹配 4,194,304 个像素，批量分析各匹配 64 行。Fiji / Rust 的热中位数为投影 772.34 / 265.09 ms（2.91×），批量 11,143.76 / 256.11 ms（43.51×）。首次耗时为投影 818.43 / 259.34 ms、批量 11,278.25 / 253.79 ms。进程峰值工作集为投影 882.7 / 20.9 MiB、批量 659.9 / 12.7 MiB。 [交替采样](../target/fiji-r3/analysis-alternate/alternating.csv) · [Fiji 重读与批表验证](../target/fiji-r3/analysis-alternate/projection-verified.txt)

最新构建用 Windows 外部事件到可见像素变化计时。T1 的滚轮切层、缩放和灰度范围 P95 分别为 35.02、41.50、8.82 ms，各采样 100 次。 [最新交互原始记录](../target/fiji-r3/windows-20261128-analysis-interaction/interaction.csv)

同一外部回放再交替执行 11 次。两端用 Ctrl+O，确认选中文件后计至首层窗口。遍历每层使用相同 Windows 滚轮事件，并等待 96 × 96 画面采样区域变化后才发下一次事件。ImageJRS 热启动约 263 ms，Fiji 约 4.17 s。首层打开耗时接近，Rust 全栈遍历仍耗时约 1.72 倍，峰值工作集约为 Fiji 的 29%。 [同驱动逐轮记录](../target/fiji-r3/desktop-wheel-verified/desktop-replay.csv)

| Windows 同驱动场景 | Fiji 首次 / 热中位数 ms | ImageJRS 首次 / 热中位数 ms | Fiji / ImageJRS 峰值 MiB |
|---|---:|---:|---:|
| 工具栏可响应 | 4131.19 / 4169.26 | 265.08 / 262.83 | 497.6 / 71.0 |
| T1 首层窗口 | 141.46 / 140.12 | 144.17 / 143.47 | 547.3 / 157.3 |
| T1 遍历 129 层 | 1826.51 / 1835.68 | 3160.68 / 3151.87 | 547.3 / 157.3 |

2026-12-06 渲染与切层优化后（保持历史记录不变），桌面栈回归、交互实测与同驱动回放如下：

- **PowerShell 5.1 桌面栈回归**：`windows-r1-smoke.ps1 -Stack` 在 Windows PowerShell 5.1 下通过，T1 第 65 层实测 `Count = 512`、`Sum = 60110`、`Mean = 117.40234375`、`Area = 1152.002304003456 mm²`。 [PS 5.1 栈测量 CSV](../target/fiji-r3/opt-stack-smoke/Results.csv)
- **外部交互 P95**（100 次采样，`open_confirmation_to_window` 155.46 ms）：滚轮切层 P95 **7.41 ms**（P50 6.98 ms，较此前 35.02 ms 提速 **4.73×**），缩放 P95 **41.88 ms**（此前 41.50 ms），灰度范围 P95 **8.36 ms**（较此前 8.82 ms 进一步降低）。 [优化后交互采样](../target/fiji-r3/opt-interaction-final/interaction.csv)
- **同驱动桌面回放（7 轮配对部分对比 `0..6`，待补全 11 轮）**：首轮 4 轮部分对比（Rust 第 5 轮即 `trial 4` 于第 84 层超时）后再次执行 `DesktopReplay`，完成 **7 轮完整配对对比（`0..6`）**，第 8 轮 Rust（`trial 7`）于第 113 层超时。7 轮中，Rust 129 层遍历耗时 **1820.80–1861.58 ms**（首次 1824.87 ms，中位数 **1824.87 ms**），较此前 `3151.87 ms` 提速 **1.73×**，并在 **7 轮中的 6 轮**快于 Fiji（**1838.82–1855.83 ms**，首次 1850.48 ms，中位数 **1846.60 ms**）；Rust 启动 **290.97–313.79 ms**（中位数 303.87 ms，峰值 **71.40–71.48 MiB**，中位数 71.43 MiB）对比 Fiji **4813.45–5217.45 ms**（中位数 5002.55 ms，峰值 **423.48–488.54 MiB**，中位数 454.85 MiB）；T1 首层打开 Rust **186.74–232.68 ms**（中位数 204.27 ms）对比 Fiji **139.12–173.83 ms**（中位数 156.08 ms）；浏览峰值工作集 Rust **155.57–157.59 MiB**（中位数 **156.91 MiB**）对比 Fiji **454.61–512.81 MiB**（中位数 **487.54 MiB**）。 [4 轮初始回放](../target/fiji-r3/desktop-wheel-opt/desktop-replay.csv) · [7 轮配对回放](../target/fiji-r3/desktop-wheel-opt-11/desktop-replay.csv)

### 2026-12-06 Wave 2 功能扩展与无头交替对照

- **工作区验证与 `fiji_parity` 扩展**：`cargo test --workspace --locked` **64 项**测试全部通过（`imagejrs-core` 32、`imagejrs-viewer` 14、`imagejrs-document` 10、`imagejrs-cli` 4、`imagejrs-extensions` 4），`fmt` 与 `clippy -- -D warnings` 均零警告通过。Wave 2 覆盖：
  - **`Polyline` & `Freeline` Fiji 对照**：`r2-reference.groovy` 与 `fiji_parity` 新增 `PolygonRoi.POLYLINE` 与 `PolygonRoi.FREELINE` 单 `.roi`、8 形状 `Fiji-RoiSet.zip` 双向读写（`R2Verify` 由 Fiji 重读验证通过），以及 `1×1` 与 `0.5 × 1.5 mm` 标定下的 26 组 `Plot Profile` 对照（距离与强度误差均 `≤ 1e-10`）。`fiji_parity` 全量通过（退出码 0）：**80 组**分析对照、**52 组**处理对照、**8 形状** ROI ZIP + **3 份**单 `.roi`、**6 组**类型转换、**3 层** T1 像素对照、**1 组** C/Z/T 超栈、**1 组** Gel GIF、**4 种** TIFF / **3 种** PNG / **3 种** RGB 格式读回与 **2 颗**粒子面积测量。
  - **栈、显示与并行优化**：新增多帧 GIF 栈解码、多通道 `Composite` 合成显示与 6 种 LUT（`Red`、`Green`、`Blue`、`Cyan`、`Magenta`、`Yellow`），以及并行 Gaussian / Median / Max-Z 投影和快速多页 TIFF 解码（512×512 并行与串行位一致、快速 TIFF 解码与既有解码器逐样本一致）。
- **Wave 2 无头 `Alternate` / `Compare` 基准对照**：`run.ps1 -Phase Alternate` 当时在 Windows PowerShell 5.1（本机未安装 `pwsh`）下因 `Start-Process -PassThru` 未访问 `$process.Handle` / 调用无参 `WaitForExit()` 而使 `$process.ExitCode` 为 `$null` 报错（后续已修复 `run.ps1`）；因此在同机按完全相同的 11 轮交替 `benchmark.groovy` / `fiji_benchmark.exe` 协议采集 `alternating.csv` 并经 `run.ps1 -Phase Compare` 完成 Fiji 像素与表格逐项比对。

| Wave 2 无头交替场景 | Fiji 首次 / 热中位数 ms | ImageJRS 首次 / 热中位数 ms | 加速比（中位数） | Fiji / ImageJRS 峰值 MiB |
|---|---:|---:|---:|---:|
| Max-Z Projection（2048×2048×64） | 854.81 / 863.75 | 320.43 / 322.58 | **2.68×** | 970.8 / 22.4 |
| 32-image Batch（2048×2048） | 11949.42 / 12007.56 | 293.73 / 304.25 | **39.47×** | 657.6 / 13.3 |

`projection-verified.txt` 确认 11 对投影的 **4,194,304** 个 u16 像素与 11 对批表的 **64** 行全部精确匹配。与 Wave 1（ImageJRS 投影 `253.06 ms` / 批量 `250.33 ms`，Fiji `746.20 ms` / `11436.31 ms`）相比，本次会话双方绝对耗时均略有上升（投影 Fiji +15.7% / Rust +27.5%，批量 Fiji +5.0% / Rust +21.5%），峰值工作集维持在 **22.4 MiB** 与 **13.3 MiB**。 [Wave 2 交替跑分](../target/fiji-r3/wave2-alternate/alternating.csv) · [Wave 2 投影与批表核验](../target/fiji-r3/wave2-alternate/projection-verified.txt)

- **Wave 2 外部交互 P95**（`target/fiji-r3/wave2-interaction/interaction.csv` 与 `timing.txt`，100 次采样，`viewer_startup_ms = 395.44 ms`、`open_confirmation_to_window = 158.04 ms`、初始峰值工作集 `163.66 MiB`）：
  - 滚轮切层 `slice`：P50 `6.77 ms`、**P95 `7.20 ms`**（min `6.23 ms`，max `11.81 ms`；较 Wave 1 `35.02 ms` 提速 **4.86×**，快于 Fiji 基线 `7.84 ms`）。
  - 缩放 `zoom`：P50 `6.91 ms`、**P95 `7.62 ms`**（min `6.38 ms`，max `41.64 ms`；较优化前 `41.88 ms` 提速 **5.50×**，较 Fiji 基线 `28.44 ms` 快 **3.73×**）。
  - 灰度范围 `contrast`：P50 `7.97 ms`、**P95 `8.53 ms`**（min `7.54 ms`，max `14.76 ms`；较 Fiji 基线 `13.73 ms` 快 **1.61×**）。
  - 三项交互 P95 均低于 `9 ms` 并全面优于 Fiji 基线。
- **Wave 2 同驱动 11 轮完整配对桌面回放（`0..10`，零重试失败）**（`target/fiji-r3/wave2-desktop/desktop-replay.csv`）：

| Wave 2 同驱动桌面场景 | Fiji 首次 / 热中位数 ms | ImageJRS 首次 / 热中位数 ms | Fiji / ImageJRS 热中位数峰值 MiB |
|---|---:|---:|---:|
| 工具栏可响应 | 5167.12 / 4341.12 | 269.33 / 271.29 | 456.69 / 71.43 |
| T1 首层窗口 | 139.63 / 138.97 | 171.72 / 175.01 | 514.88 / 158.10 |
| T1 遍历 129 层 | 1862.29 / 1853.20 | 4530.63 / 1859.59 | 514.88 / 158.10 |

启动耗时热中位数 **16.00×** 快于 Fiji，启动与浏览峰值工作集热中位数分别为 `71.43 MiB`（最高 `71.52 MiB`）对比 Fiji `456.69 MiB`（最高 `508.41 MiB`）、`158.10 MiB`（最高 `158.92 MiB`，约为 Fiji 的 30.7%）对比 Fiji `514.88 MiB`（最高 `559.93 MiB`）；`T1` 首层打开中位数较此前 `desktop-wheel-opt-11`（`204.27 ms`）缩短约 29 ms，仍略高于 Fiji 约 36 ms；129 层遍历热中位数基本追平 Fiji（较 Wave 1 `3151.87 ms` 提速 **1.69×**），其中 10 轮热运行有 8 轮在 `1813.85–2050.85 ms` 完成（5 轮严格快于配对 Fiji），而 `trial 4`（`4303.33 ms`）、`trial 7`（`4428.78 ms`）及预热轮 `trial 0`（`4530.63 ms`）出现约 `2.4×` 的逐层节奏放慢（约 `34 ms/slice` 对比 `~14.4 ms/slice`），留待后续排查。 [Wave 2 交互采样](../target/fiji-r3/wave2-interaction/interaction.csv) · [Wave 2 11 轮同驱动回放](../target/fiji-r3/wave2-desktop/desktop-replay.csv)

## 复跑

从仓库根目录使用 PowerShell 7（`pwsh`）或 Windows PowerShell 5.1（`powershell.exe`，`windows-smoke.ps1` 已兼容 C# 5 语法，`windows-r1-smoke.ps1` 已将省略号 `U+2026` 替换为 `$([char]0x2026)` 以避免 ANSI 解码偏差），并在已解锁的交互式桌面下运行 GUI 回放。路径变量使用本机的 M4 样本与既有 GNU binutils。

```powershell
$env:Path = "$env:TEMP/imagejrs-gui-m0-20261126/ucrt64/bin;$env:Path"
python -B testdata/fiji-r0/prepare.py (Join-Path $env:USERPROFILE Downloads/ImageJRS-M4) target/fiji-r0/inputs
$fiji = 'target/fiji-r0/Fiji/fiji-windows-x64.exe'
pwsh -NoProfile -File testdata/fiji-r0/run.ps1 -Launcher $fiji
pwsh -NoProfile -File testdata/fiji-r0/run.ps1 -Launcher $fiji -Output target/fiji-r0/perf -Phase Performance
cargo +stable-x86_64-pc-windows-gnu fmt --all -- --check
cargo +stable-x86_64-pc-windows-gnu clippy --workspace --all-targets --locked -- -D warnings
cargo +stable-x86_64-pc-windows-gnu test --workspace --locked
cargo +stable-x86_64-pc-windows-gnu build --workspace --release --locked --all-targets
pwsh -NoProfile -File crates/imagejrs-viewer/tests/windows-r1-smoke.ps1 -Viewer target/fiji-r1/portable/ImageJRS-0.1.0/imagejrs-viewer.exe -Output target/fiji-r1/portable-smoke
pwsh -NoProfile -File crates/imagejrs-viewer/tests/windows-r1-smoke.ps1 -Stack -Output target/fiji-r2/stack-smoke
pwsh -NoProfile -File testdata/fiji-r0/run.ps1 -Launcher $fiji -Output target/fiji-r2/fixtures -Phase R2Fixtures
cargo +stable-x86_64-pc-windows-gnu run --release --locked -p imagejrs-cli --example fiji_parity -- target/fiji-r2/fixtures target/fiji-r2/output target/fiji-r0/inputs/gel.gif
pwsh -NoProfile -File crates/imagejrs-viewer/tests/windows-r1-smoke.ps1 -Particles -Inputs target/fiji-r2/fixtures -Output target/fiji-r2/output
pwsh -NoProfile -File crates/imagejrs-viewer/tests/windows-r1-smoke.ps1 -ParticleStack -Inputs target/fiji-r2/fixtures -Output target/fiji-r2/particles-stack
pwsh -NoProfile -File crates/imagejrs-viewer/tests/windows-r1-smoke.ps1 -Transforms -Output target/fiji-r2/output
pwsh -NoProfile -File crates/imagejrs-viewer/tests/windows-r1-smoke.ps1 -Particles -Inputs target/fiji-r2/fixtures -Output target/fiji-r2/output
pwsh -NoProfile -File testdata/fiji-r0/run.ps1 -Launcher $fiji -Phase R2Verify -FijiOutput target/fiji-r2/fixtures -Output target/fiji-r2/output
pwsh -NoProfile -File crates/imagejrs-viewer/tests/windows-r1-smoke.ps1 -Commands -Output target/fiji-r2/commands
pwsh -NoProfile -STA -File crates/imagejrs-viewer/tests/windows-r1-smoke.ps1 -Analysis -Inputs target/fiji-r2/fixtures -Output target/fiji-r2/analysis-desktop
pwsh -NoProfile -File crates/imagejrs-viewer/tests/windows-r1-smoke.ps1 -Hyperstack -Inputs target/fiji-r2/fixtures -Output target/fiji-r2/hyperstack
pwsh -NoProfile -File testdata/fiji-r0/run.ps1 -Launcher $fiji -Output target/fiji-r3/final-alternate -Phase Alternate
pwsh -NoProfile -File testdata/fiji-r0/run.ps1 -Launcher $fiji -Output target/fiji-r3/final-alternate -Phase Compare
pwsh -NoProfile -File testdata/fiji-r0/run.ps1 -Launcher $fiji -Output target/fiji-r3/desktop-paired -Phase DesktopPaired
pwsh -NoProfile -File testdata/fiji-r0/run.ps1 -Launcher $fiji -Output target/fiji-r3/desktop-wheel-verified -Phase DesktopReplay
pwsh -NoProfile -File crates/imagejrs-viewer/tests/windows-r1-smoke.ps1 -Performance -Output target/fiji-r3/final-interaction
```
