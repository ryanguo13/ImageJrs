# M3 桌面测量导出与会话恢复

## 桌面操作

在 `TIFF path` 输入单页灰度 u16 TIFF 的路径，点 `Open`。用 `Rectangle ROI` 框选源像素，在 `CSV path` 输入输出文件路径，点 `Export CSV`。调整 `Black` 和 `White` 后，在 `Session path` 输入 JSON 文件路径，点 `Save Session`。保存会话也支持未选矩形的图像。

重启查看器，在 `Session path` 输入已保存的文件，点 `Open Session`。查看器重读并核对会话引用的 TIFF，恢复 ROI 和黑白点，按源像素重新计算读数，并将画布设为 `Fit`。打开失败时，窗口显示出错路径和原因，并保留当前图像、选区和对比度。保存和导出在后台执行，使用点击按钮时的选区和显示设置。文件操作结束后，状态行显示结果。[共享 CSV 与会话格式](m3-document-format.md)

CSV 和会话均接受直接输入的路径。写出时可替换已有的 CSV 或 JSON 文件。桌面入口拒绝 `.tif` 和 `.tiff` 输出路径，共享库还按文件身份保护当前源 TIFF。[写出与覆盖契约](m3-document-format.md#写出与覆盖)

## Windows 验证

2026-11-27，独立测试子代理在 Windows 上运行两个先后启动的原生进程，分别在 96 和 144 DPI 下完成实测。第一个进程在复用正式查看器的测试窗口中注入指针事件，选择 ROI、调整黑白点、缩放、导出并保存。第一个进程退出后，第二个进程通过正式 `imagejrs-viewer.exe` 的 `Open Session` 控件恢复。PowerShell 独立解析 CSV 和会话，Windows UI Automation 读取窗口显示的源图、选区、测量值、黑白点和缩放。[Windows M3 冒烟脚本](../crates/imagejrs-viewer/tests/windows-m3-smoke.ps1)

| 检查 | 观测结果 |
|---|---|
| CSV 独立读回 | 含逗号的源文件名读回正确。固定 XY 平面为 5×4，半开 ROI 为 `[1,4) × [1,3)`，计数 6，总和 59577，均值 9929.5。以参考像素独立计算的平面摘要与导出一致。 |
| 正式 EXE 恢复 | 源文件名、选区轮廓及测量结果在新进程恢复，黑白点为 10000 和 31000。144 DPI 测试中，保存时的缩放为 13372.4%，恢复后为 11169.5%，与 `Fit` 基线一致。 |
| 打开失败与再恢复 | 无效 JSON、会话版本 0、缺失的源路径和尺寸相同但像素被修改的源图均显示各自的错误。每次均保留当前图像、ROI、读数和黑白点。重新打开有效会话后清除错误。 |
| 输出失败与源图 | 拒绝向当前源 `.tif` 导出，也拒绝将会话保存到另一份 `.TIFF`。目标目录不存在时报告写出失败。已有 CSV 被 Windows 占用时，替换失败且该文件的字节摘要保持原值。解锁后重试成功，输出与首次导出逐字节一致。原始参考 TIFF 及用于正常操作的临时副本前后字节 SHA-256 一致。 |
| 无 ROI 会话 | 保存时 JSON 的 `roi` 为 `null`。打开后恢复对应图像与黑白点，界面显示 `No rectangle selected`，选区轮廓清除。 |

参考 TIFF 的字节 SHA-256 为 `fd134a39ca58d4fd2554ab90c19032b6cc16e2d40e5d0764db22ce4669b6dc69`。CSV 与会话采用的解码平面摘要为 `c965c4cbb25875d37e544a6f75d95372b7da3331e704b33b953ff4f6a122cfb8`。[参考 TIFF 的像素表](../testdata/README.md#known-pixels-and-roi)

同一实现的 M1/M2 Windows 冒烟、锁定构建、格式检查、Clippy 及 31 项工作区测试均通过。本记录的桌面实测平台为 Windows。[M1/M2 冒烟脚本](../crates/imagejrs-viewer/tests/windows-smoke.ps1)

## 复验命令

在仓库根目录、配置 GNU binutils 的交互式 Windows PowerShell 7 会话中运行。示例中的 `PATH` 条目对应本机工具目录。两个冒烟脚本依次启动本地窗口，通过 UI Automation 读取控件，测试产物写入临时目录。

```powershell
$env:Path = "$(Join-Path $env:TEMP 'imagejrs-gui-m0-20261126/ucrt64/bin');$env:Path"
cargo +stable-x86_64-pc-windows-gnu fmt --all -- --check
cargo +stable-x86_64-pc-windows-gnu build --workspace --all-targets --locked --offline
cargo +stable-x86_64-pc-windows-gnu test --workspace --locked --offline
cargo +stable-x86_64-pc-windows-gnu clippy --workspace --all-targets --locked --offline -- -D warnings
pwsh -NoProfile -File crates/imagejrs-viewer/tests/windows-smoke.ps1
pwsh -NoProfile -File crates/imagejrs-viewer/tests/windows-m3-smoke.ps1
```
