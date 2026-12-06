# M4-02 扩展预览

`imagejrs-extension-host` 接收一个源 TIFF、一个矩形 ROI 和一组显式指定的外部 JSON manifest。宿主用 `imagejrs-core` 读取源平面并测量一次，随后把同一份只读测量结果交给各扩展。外部文件中的算式决定每个扩展的输出。测量使用零起点、右边和下边排除的源像素坐标，接收核心读取得到的单页灰度 u16 TIFF。[TIFF 读取规范](io-validation.md) · [批处理测量字段](m4-batch.md)

## 运行样例

在仓库根目录用 PowerShell 执行。依赖已缓存时可离线构建。Windows GNU 在本机验证使用下列进程级工具链路径。

```powershell
$env:Path = (Join-Path $env:TEMP 'imagejrs-gui-m0-20261126/ucrt64/bin') + ';' + $env:Path
cargo +stable-x86_64-pc-windows-gnu build -p imagejrs-extensions --locked --offline
if ($LASTEXITCODE -ne 0) { throw 'Extension host build failed' }
$hostExe = './target/debug/imagejrs-extension-host.exe'
$source = 'testdata/calibration-slide-16bit.tif'
$sample = 'crates/imagejrs-extensions/examples/normalized-mean.json'
$trap = 'crates/imagejrs-extensions/examples/division-by-zero.json'
$before = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash
$report = & $hostExe run $source 1 1 4 3 $sample $trap $sample | ConvertFrom-Json
$status = $LASTEXITCODE
$after = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash
if ($status -ne 1 -or $before -ne $after) { throw 'Unexpected exit status or source digest' }
$report.measurement
$report.results | ConvertTo-Json -Depth 4
```

参考 ROI `[1,4) × [1,3)` 含 6 个像素，总和为 59577，均值为 9929.5。示例在 JSON 中计算 `sum / count / 65535`，得到无量纲的 `0.1515144579232471`。第二项故意除以零，返回 `extension_trap`。第三项在同一进程再次给出相同数值，源 TIFF 的 SHA-256 前后一致。只运行正常样例时退出码为 `0`。[参考像素](../testdata/README.md) · [正常 manifest](../crates/imagejrs-extensions/examples/normalized-mean.json) · [故障 manifest](../crates/imagejrs-extensions/examples/division-by-zero.json)

## Manifest v1

文件是 UTF-8 JSON 对象，包含以下四个必填字段。v1 对象和指令对象均拒绝未知字段。

| 字段 | 合同 |
|---|---|
| `version` | 整数 `1`，标识 manifest 编码版本 |
| `protocol` | 字符串 `imagejrs.roi-measurement.v1`，标识测量输入和指令语义 |
| `id` | 1–64 个 ASCII 字母、数字、点、下划线或连字符，用于标识成功输出 |
| `program` | 后缀顺序的指令数组，执行完成时栈中必须恰有一个数值 |

| `op` | 附加字段 | 语义 |
|---|---|---|
| `load` | `field` 为 `count`、`sum` 或 `mean` | 压入指定测量值。当前 TIFF 读取上限使计数和总和可精确转换为 `f64` |
| `constant` | `value` 为有限 JSON 数值 | 压入 `f64` 常量 |
| `add`、`subtract`、`multiply`、`divide` | 无 | 从栈顶依次弹出右、左操作数，执行 `f64` 运算并压入结果 |

指令线性执行，每条执行一次。manifest 文件最多 16,384 字节，程序最多 128 条指令，操作数栈最多 128 个 `f64`。每次调用最多指定 64 个 manifest。除零或计算得到非有限值会终止该扩展并返回算术陷阱。少于两个操作数或结束时栈中元素个数有误会返回程序错误。算术输出的单位和解释由各扩展定义。

## 报告与退出码

标准输出每次运行写一个 UTF-8 JSON 对象。报告含 `version: 1`、`source_path`、`measurement` 和有序 `results`。`measurement` 含 `roi` 对象（`x0`、`y0`、`x1`、`y1`）、`width`、`height`、`count`、`sum` 和 `mean`。每个结果含从零起的 `index`、调用时的 manifest `path`、`status`（`ok` 或 `error`）及 `output` 或 `diagnostic`。`output` 含扩展 `id` 和一个有限数值 `value`。`diagnostic` 含机器可读的 `code` 和供排查的 `message`。路径参数按进程工作目录解析，报告中的非 Unicode 路径使用有损显示。

| 退出码 | 行为 |
|---|---|
| `0` | 全部扩展成功 |
| `1` | 至少一个扩展失败。其余扩展仍依输入顺序处理，标准输出含所有结果 |
| `2` | 用法、源图、ROI 或报告写出错误。标准错误输出 `version` 和 `diagnostic` |

逐项诊断代码为 `manifest_io`、`invalid_manifest`、`unsupported_version`、`unsupported_protocol`、`resource_limit`、`invalid_program`、`extension_trap`。每条程序使用独立的栈。宿主只读打开源图与调用方指定的 manifest，扩展只能访问三个测量标量，产物由宿主写到标准输出。源 TIFF digest 与计划内的错误恢复由实测和集成测试核对。

## 部署与支持

预览由独立的宿主可执行文件和 JSON manifest 组成。指令白名单限定为上表的纯计算，且无跳转、循环、宿主导入或运行时扩展加载。它不提供系统命令、文件系统、网络、图像像素、会话、GUI 或持久化能力。v1 仅用于本地、调用期间稳定的普通输入文件，支持边界为本协议和核心 TIFF 读取规范。ImageJ 宏、Java 插件、Wasm 及桌面集成属于其他工作。平台证据覆盖 Windows GNU。

```powershell
cargo +stable-x86_64-pc-windows-gnu test -p imagejrs-extensions --locked --offline
```

集成测试在单个宿主进程混合多种失败，再执行正常扩展，并逐字节核对输入 TIFF。测试还检查字节上限、未知指令及字段、无效栈和任务级诊断。[宿主集成测试](../crates/imagejrs-extensions/tests/host.rs)

2026-11-27，独立验证在 Windows GNU 的临时源码副本中通过锁定离线构建和 4 项集成测试。验证者直接调用宿主，用独立编写的算式得到 29786.5，并核对 16,384 字节的合法 manifest 与 16,385 字节超限文件、128 条指令预算、64 个 manifest 的调用上限和失败后的正常输出。小端参考 TIFF 与大端多 strip TIFF 的字节在运行前后一致。验证由同模型家族的独立子代理执行。
