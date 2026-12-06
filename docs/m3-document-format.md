# M3 ROI 测量导出与会话格式

`imagejrs-document` 提供 `export_roi_csv`、`save_session` 和 `load_session`。三者支持由核心 TIFF 读取器解码的单页灰度 u16 图像。程序化调用和桌面使用同一个矩形测量命令。坐标从 0 开始，X 向右、Y 向下。[核心数据模型](adr/ADR-002-scientific-image-data-model.md) · [命令契约](adr/ADR-003-command-contract.md)

## ROI CSV

CSV 使用 UTF-8、逗号分隔和 CRLF 行尾，包含表头和一条记录。含逗号、换行或双引号的字段用双引号包围，字段内的双引号写成两个。字段按下列顺序输出。

| 字段 | 含义 |
|---|---|
| `source_path`, `image_name` | 源 TIFF 的绝对路径与文件名 |
| `plane`, `width`, `height` | 单一 `XY` 平面和源尺寸，单位是像素 |
| `x0`, `y0`, `x1`, `y1` | 半开 ROI 边界 `[x0,x1) × [y0,y1)` |
| `count`, `sum`, `mean` | 像素数、整数源样本总和与浮点均值。小数点为 `.` |
| `intensity_unit` | 固定为 `source intensity units` |
| `source_sha256`, `software_version` | 源平面摘要与写出版本 |

5×4 参考图像上的 `[1,4) × [1,3)` 应得到 `count=6`、`sum=59577`、`mean=9929.5`。[参考 TIFF 与像素表](../testdata/README.md)

## 会话 JSON v1

会话以 UTF-8 编码，大小上限为 262144 字节。v1 要求下表中的所有字段。缺少 `roi` 会报告格式错误，无选区用显式 `null` 表示。

| 字段 | 含义 |
|---|---|
| `version` | 格式版本整数 `1` |
| `software_version` | 写出该文件的 `imagejrs-document` 版本 |
| `source` | 对象，含 `path`（绝对路径）、`width` 和 `height`（正整数像素数）、`sha256`（64 位小写十六进制字符） |
| `plane` | 固定为 `"XY"` |
| `roi` | 无选区时为 `null`，否则为含 `x0`、`y0`、`x1`、`y1` 四个 u32 整数的对象 |
| `black`, `white` | u16 显示黑白点，要求 `black < white` |

CSV 和会话的摘要采用相同的字节序列。SHA-256 的输入依次为 ASCII 字符串 `ImageJRS XY u16 v1`、一个 NUL 字节、两个小端 u32（宽、高）以及按行排列的全部小端 u16 样本，X 变动最快。摘要以解码结果为准，像素与尺寸相同的 TIFF 重编码仍能恢复。

保存和导出都会重读源 TIFF，并将它的尺寸与全部源像素和活动平面比较。绝对源路径保留名称中的 Unicode 字符，无法用 UTF-8 无损表达的源路径会得到错误。移动会话文件后仍按该绝对路径寻找源 TIFF。若源路径缺失或无法读取，加载会报告路径和原因。若源尺寸或像素发生变化，加载会报告源身份不符。

加载验证格式版本、编码、字段、ROI 边界及黑白点。它返回重读的源平面，并用保存的 ROI 重新计算计数、总和与均值。桌面调用者收到完整的恢复结果后将视图设为 Fit。会话保存图像引用、ROI 和黑白点。

## 写出与覆盖

保存与导出在目标目录创建临时文件，完整写入并同步文件内容后，按文件身份检查目标是否指向源 TIFF，再原子替换目标。同一路径、硬链接及指向源的符号链接都会触发保护。写入中断或替换失败时，旧目标和源 TIFF 的内容仍完整。进程被强制终止时可能遗留临时文件。同步覆盖了临时文件内容，目录项在断电后的持久性取决于文件系统。[tempfile 原子替换契约](https://docs.rs/tempfile/3.27.0/tempfile/struct.NamedTempFile.html#method.persist)

## 复验

在仓库根目录用 PowerShell 运行。

```powershell
$env:Path = "$(Join-Path $env:TEMP 'imagejrs-gui-m0-20261126/ucrt64/bin');$env:Path"
cargo +stable-x86_64-pc-windows-gnu test -p imagejrs-document --locked
```

2026-11-27 在 Windows GNU 上注入了写入中断，并用拒绝删除共享的文件句柄使原子替换失败。两次均核对旧目标与源文件的字节，并确认临时文件已清理。解除句柄限制后重试覆盖成功。[写出故障测试](../crates/imagejrs-document/src/output.rs)

独立 QA 用 Python 标准库读取 CSV 和 JSON，从参考像素重算摘要与测量值，并用另一个进程从不同工作目录重新打开会话。恢复得到 ROI `[1,4) × [1,3)`、测量 `6 / 59577 / 9929.5` 和黑白点 `300 / 25000`。回归测试同时覆盖缺少 `roi` 的诊断与显式 `null` 的恢复。[持久化集成测试](../crates/imagejrs-document/tests/persistence.rs)
