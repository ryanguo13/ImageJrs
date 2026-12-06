# ImageJRS Windows GUI 验证

## M0-05 候选比较

2026-11-27。在仓库外建立两个独立 Cargo harness，使用同一自制 TIFF 和 `tiff 0.11.3`。两个程序均核对 5×4 平面的全部 20 个源样本，并在原生 Windows 窗口中绘制该平面。渲染器读回首行两端为 0、255，运行时 DPI 为 144（比例 1.5）。[样本及 SHA-256](../testdata/README.md)

| 候选 | Windows 单平面 | 绘制路径 | 直接依赖许可证与 Rust 要求 |
|---|---|---|---|
| eframe 0.37.0 | 通过 | Glow/OpenGL，最近邻纹理取样，读回 framebuffer | MIT 或 Apache-2.0，Rust 1.95。[发布元数据](https://docs.rs/crate/eframe/0.37.0) |
| Slint 1.19.1 | 通过 | winit 软件 renderer，pixelated 图像取样，snapshot 读回 | GPL-3.0-only、Slint Royalty-free 2.0 或 Slint Software 3.0，Rust 1.95。[发布元数据](https://docs.rs/crate/slint/1.19.1) |

后台负载在单个工作线程上重复打开、完整解码和求和一个 2048×2048 的自制 u16 TIFF，至少运行 3 秒。每次核对总和 137436856320。两次测试串行运行，使用普通文件缓存，未清空缓存。命令通过 Windows UI Automation 触发原型窗口的 `Run workload` 和 `Zoom`。

| 原型观测 | eframe | Slint |
|---|---:|---:|
| 后台加载中收到缩放事件 | 18 ms | 31 ms |
| 工作线程完整解码次数和总时长 | 219 次，3005 ms | 219 次，3002 ms |
| 加载期间进程工作集单次采样 | 93,192,192 字节 | 44,851,200 字节 |
| Windows 未剥离 debug EXE | 64,488,011 字节 | 73,699,581 字节 |

两种原型均由 Windows UI Automation 枚举并触发按钮。尝试在后台定向发送拖动消息没有得到可靠结果，候选平移、快捷键和原生菜单均未实测。多显示器 DPI 切换、屏幕阅读器、发布包大小、Linux/macOS 运行和打包均未验证。工作集是单次采样，不能用于推断峰值或比较 GPU 与软件渲染的性能。

本轮采用 eframe 0.37.0。原型验证了 Glow/OpenGL 最近邻显示和加载期间的 UI 响应，直接依赖条款为 MIT 或 Apache-2.0，Rust 画布实现能复用同一套坐标与交互逻辑。Slint 软件 renderer 同样显示成功，分发前需选定并核对适用条款。正式 viewer 启用 AccessKit、剪贴板、默认字体、Glow、Wayland 和 X11，核心 crate 没有 GUI 依赖。

本机原型源码、生成脚本和日志位于 `$env:TEMP/imagejrs-gui-m0-20261126`，最后一次对照输出为 `egui-final.log` 和 `slint-final.log`。正式 Windows GNU EXE 的 PE 导入表仅列出 Windows 系统 DLL，含 OpenGL 和 UI Automation。本轮没有独立目标机部署或完整传递许可证审计。

## M1-02 与 M1-03 Windows 验收

本机为 Windows 11 Pro 版本 10.0.26300、i5-12600KF、32 GiB RAM、RTX 5060 驱动 32.0.16.1692。Rust 1.100.0，`x86_64-pc-windows-gnu`，窗口 DPI 144。工作区锁定构建、rustfmt、Clippy（`-D warnings`）和 11 个测试通过，其中查看器测试覆盖坐标半开边界、亮度端点和纹理分块。

- 正式 EXE 从空窗口通过可输入路径依次打开 5×4 有效样本、截断 TIFF、另一份有效样本。损坏提示含路径和 `Corrupt TIFF: strip samples extends past end of file`，原图仍可查看。后一次成功打开清除了错误。另一次直接传入路径启动也显示 5×4 样本。原生窗口正常退出。
- 正式 EXE 打开 32768×1 平面并显示正确尺寸。验收会话另外复验了 1×32768。显示端按渲染器报告的最大纹理边长分块，源坐标和源值仍来自完整平面。
- 独立测试程序使用正式查看器模块和真实原生窗口。它从 UI Automation 图像边界定位源点，将鼠标事件送入 eframe `raw_input_hook`，再经 UI Automation 读取探针。缩放从 13858.6% 到 16591.8% 后，(3,2) 仍为 32773。平移后旧位置读到 (4,2)=50000，新位置的 (3,2) 仍为 32773。白点从 65535 降至 25000 后再次读到 32773。
- 测试程序在后台读取线程加一道可释放的等待。窗口已显示 `Loading` 时，路径输入框接受下一路径，原加载仍在进行。释放后，原请求成功显示。这验证了打开请求与 UI 交互并行。独立 QA 的 4096×4096 调试构建测试在 3.5 秒内测得三次超过 110 ms 的消息响应，首次纹理生成和提交仍可能占用 UI 线程。[项目准入评审](m2-admission.md)

子代理独立审查了源坐标、按钮模式和窗口消息定位，发现 PowerShell P/Invoke 需要显式的空类名。QA 随后定位了后台测试的探针丢失原因。物理鼠标留在窗外会使 Win32 追加鼠标离开事件，正式程序照常清空探针。持久化的测试程序将合成事件送到 eframe 输入层，脚本只对自身进程做 UI Automation 和窗口关闭。实测中 UI Automation 调用可能由 Windows 激活其目标窗口，鼠标事件仅在目标后台时注入，脚本不会移动系统鼠标或发送全局键盘输入。

## 复验

在仓库根目录用已配置 GNU binutils 的 Windows PowerShell 7 运行。GNU 工具链需要能从进程 `PATH` 调用的 `dlltool.exe` 和 `as.exe`。本机使用临时目录的 MSYS2 binutils（2.47）和进程级 `PATH`，Rust 默认工具链设定未更改。当 shell 解析到 Git 的同名 `link.exe` 而本机又缺 MSVC SDK 时，应显式使用下面的 GNU 工具链。

```powershell
cargo +stable-x86_64-pc-windows-gnu fmt --all -- --check
cargo +stable-x86_64-pc-windows-gnu clippy --workspace --all-targets --locked -- -D warnings
cargo +stable-x86_64-pc-windows-gnu test --workspace --locked
cargo +stable-x86_64-pc-windows-gnu build --workspace --all-targets --locked
pwsh -NoProfile -File crates/imagejrs-viewer/tests/windows-smoke.ps1
```

手动打开时可用以下命令。省略样本参数可启动空窗口。在 `TIFF path` 填入路径并点 `Open`，或用 Windows 的 Ctrl+O 聚焦路径框后输入。滚轮以指针为缩放中心，主键拖动画布，`Fit` 还原视图。黑白滑块调显示范围，底部读数采用零基源坐标。冒烟脚本和独立测试程序在 viewer crate 内。脚本生成并清理临时 TIFF，需要交互式 Windows 会话，默认使用 `target/debug`，可通过 `-Viewer` 和 `-Harness` 覆盖 EXE 路径。[Windows 冒烟脚本](../crates/imagejrs-viewer/tests/windows-smoke.ps1) · [窗口测试程序](../crates/imagejrs-viewer/examples/window_smoke.rs)

```powershell
cargo +stable-x86_64-pc-windows-gnu run --locked -p imagejrs-viewer -- testdata/calibration-slide-16bit.tif
```

## M2-02 矩形 ROI

打开 5×4 的参考 TIFF，在画布上方选 `Rectangle ROI`，从源像素 (1,1) 拖到 (3,2) 后松开。两个端点像素均纳入选择，底部显示半开边界 `[1, 4) × [1, 3)`、像素数、总和与原始强度单位下的均值。文件名、XY 尺寸、采样类型和物理间距状态显示在画布上方。单击一个像素可测量单点，反向拖选得到相同边界，从图像内拖向图像外时端点限制到可见画布内的图像边缘。

选 `Pan` 可拖动视图，滚轮在两种工具下都可缩放。已提交矩形使用源坐标，并随图像一起移动缩放。拖动过程中仅绘制预览，松开时对有变化的选区调用一次核心 `measure_rect`。后续重绘、平移、缩放和对比度调整使用保存在当前图像中的结果。打开失败或待读取时保留原图和选区，成功替换图像时清空。

参考 TIFF 的 SHA-256 为 `fd134a39ca58d4fd2554ab90c19032b6cc16e2d40e5d0764db22ce4669b6dc69`。使用上一节的锁定构建命令和 Windows 冒烟脚本复验。脚本在真实 eframe 窗口向正式画布的输入层发送指针按下、移动和松开，用同一窗口的 UI Automation 核对探针、轮廓和测量结果。正式 EXE 另外复验打开、错误恢复和超宽平面。 [样本与源值表](../testdata/README.md) · [Windows 冒烟脚本](../crates/imagejrs-viewer/tests/windows-smoke.ps1)

2026-11-27，Windows GNU，144 DPI。子代理扩展冒烟脚本并执行通过。程序化核心测试与窗口读回均得到如下结果。

| 操作 | 源矩形 | 像素数 | 总和 | 均值 |
|---|---|---:|---:|---:|
| 单击右下角像素 (4,3) | `[4,5) × [3,4)` | 1 | 12345 | 12345 |
| 从 (1,1) 正向拖到 (3,2) | `[1,4) × [1,3)` | 6 | 59577 | 9929.5 |
| 缩放、平移、白点降到 25000 后核对选区 | `[1,4) × [1,3)` | 6 | 59577 | 9929.5 |
| 单击 (3,2) 替换原矩形 | `[3,4) × [2,3)` | 1 | 32773 | 32773 |
| 从 (3,2) 反向拖到 (1,1) | `[1,4) × [1,3)` | 6 | 59577 | 9929.5 |

冒烟还核对选区轮廓、坏文件和等待加载期间的选区保留，以及成功换图后的结果和轮廓清空。原查看器的打开、探针、视图变换及加载响应均通过回归。锁定构建、rustfmt、Clippy 和 17 项工作区测试通过。

## 工作台记录

已实际读取本次 `viewer` 的恢复指针、角色包、导航、原始任务和 `project-agent` 资源。恢复包中的 Codex 会话与派发一致。本机 `superaris board . --json` 显示无已登记角色或任务，收件状态为 `unknown`，`launch.json` 缺失。Codex 原生会话的派发与读取记录已有证据，SuperARIS 原生 owner 绑定仍由规划会话负责。

M2 执行时另实际读取了 `viewer/0002` 的导航、任务包、角色范围及所需资源，并核对原有派发会话。
