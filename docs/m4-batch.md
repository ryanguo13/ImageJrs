# M4-01 批处理与回放

`imagejrs-cli run <job.json>` 从本地 TIFF 读取源像素，测量矩形 ROI，并在标准输出写一份 UTF-8 JSON 报告。以下任务会测量两张图，并为第一张图写出 CSV。

```json
{
  "version": 1,
  "command": { "type": "measure_rect", "roi": { "x0": 1, "y0": 1, "x1": 4, "y1": 3 } },
  "inputs": [
    { "path": "sample.tif", "csv": "measurement.csv" },
    { "path": "other.tif" }
  ]
}
```

`version` 为整数 `1`。`inputs` 是非空有序数组，每项必填字符串 `path`，可省略 `csv` 或将其设为 `null`。两种路径都可使用绝对路径，或相对调用时指定的任务文件所在目录。ROI 坐标为 `u32`，源平面左上为 `(0, 0)`，右、下边界排除。任务文件上限为 1 MiB。版本 1 拒绝未知字段。输入格式沿用 [TIFF 读取规范](io-validation.md)，测量使用原始强度值。

报告包含 `version` 和 `results`。结果与输入顺序一致，每项含从零起的 `index`、任务中原样给出的 `path` 和 `status`（`ok` 或 `error`）。测量成功时提供 `measurement`，其字段为 `roi`、`width`、`height`、`count`、`sum` 和 `mean`。CSV 成功时提供 `csv`，其值为任务中原样给出的目标路径。失败项包含 `diagnostic`，字段为 `code` 和 `message`。CSV 失败时仍返回已算出的 `measurement`。

退出码 `0` 表示全部成功，`1` 表示至少一项失败且报告完整，`2` 表示用法、任务级或报告写入错误。任务级错误在标准错误输出 JSON，含 `version` 和 `diagnostic`。

| 诊断代码 | 含义 |
| --- | --- |
| `input_path`, `input_io` | 路径无效或输入读失败 |
| `unrecognized_format`, `corrupt_tiff`, `unsupported_tiff`, `input_resource_limit` | 签名、结构、支持范围或读取预算错误 |
| `invalid_roi`, `measurement_overflow` | ROI 为空、反向或超界，或累加溢出 |
| `csv_path`, `csv_protected`, `csv_conflict`, `csv_export` | 目标路径无效、目标与受保护文件重合、多个条目共用目标，或写出失败 |
| `usage`, `job_io`, `job_too_large`, `invalid_job`, `unsupported_version`, `report_io` | 调用、读取任务、任务大小、JSON 契约、版本或报告写入错误 |

## CSV 写出

每个目标目录须已存在。CLI 在首次写出前对整批目标核对路径和文件身份，保护任务文件和所有输入，包括后续条目及缺失但已列出的文件。通过同一路径、目录别名、符号链接或硬链接指向同一个目标时，共用目标的条目均跳过写出。测量和其余条目继续执行。若一个条目同时出现多种问题，其诊断对应最先失败的阶段，顺序为读取、测量、写出。

正常 CSV 目标可以重复写出。仍由 `imagejrs-document` 按 [M3 CSV 契约](m3-document-format.md) 原子替换。对路径和内容相同的输入重跑，结果顺序与 CSV 内容保持一致。路径保护以预检时的目录和文件状态为准，运行期间需保持输入及目录链接稳定。Windows 使用常规文件路径，盘符相对路径、设备名、备用数据流及末尾带点或空格的路径组件会被拒绝。

## 复验

从仓库根目录执行。示例依次读取小端和大端参考 TIFF，每项应得到 `width=5`、`height=4`、`count=6`、`sum=59577`、`mean=9929.5`，并以退出码 0 结束。该示例只输出 JSON。[示例任务文件](../crates/imagejrs-cli/examples/reference-job.json)

```text
cargo run --locked -p imagejrs-cli -- run crates/imagejrs-cli/examples/reference-job.json
cargo test --locked -p imagejrs-cli
cargo install --locked --path crates/imagejrs-cli --root <installation-directory>
```

Windows GNU 环境使用 `cargo +stable-x86_64-pc-windows-gnu`，并在当前进程的 `PATH` 中加入 GNU 链接器所在的 UCRT64 `bin` 目录。

另一次验收在两个正常输入之间加入缺失文件。中间项报告 `input_io`，末项仍得到相同读数。两次运行的完整 JSON 报告逐字节相同，均返回 1。[官方 T1 Head 样图对照](m4-imagej-reference.md)

2026-11-27，Windows GNU 上通过 4 项 CLI 集成测试、Clippy 和离线锁定安装。独立的 Python 进程测试覆盖两种端序、CSV 解析与重跑、坏文件、退出码、硬链接、大小写路径和目录联接，13 个可执行场景全部通过。Windows 账户缺少创建文件符号链接的权限。在 Linux（WSL）运行的 5 项集成测试全部通过，包含符号链接和悬空目标保护。[集成测试](../crates/imagejrs-cli/tests/replay.rs)
