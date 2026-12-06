# M3 准入评审

**2026-11-27，M2 测量工作流通过验收，项目准予进入 M3。**

本轮验证 Windows 上的单页灰度 u16 TIFF 矩形测量工作流。M2-01 提供共享测量命令，M2-02 从桌面画布选取源像素并呈现读数。M2-03 的直方图、阈值、裁剪及投影均在已确认的首版范围之外。范围与数值语义分别见 [ADR-001](adr/ADR-001-product-scope.md) 和 [ADR-003](adr/ADR-003-command-contract.md)。

## 验收基准

在 5×4 参考 TIFF 上，从列 1 至 3、行 1 至 2 选取六个像素。程序化入口使用半开边界 `[1,4) × [1,3)`，预期源值依次为 300、1024、4096、5000、16384、32773。像素数应为 6，整数总和应为 59577，平均强度应为 9929.5。窗口改变显示对比度、缩放或平移后，选中区域仍绑定这组源坐标。[参考图与像素表](../testdata/README.md)

## 实测结果

| 检查 | 规划对话复核的证据 |
|---|---|
| 共享测量命令 | GUI 与程序化调用均使用 `measure_rect(&Plane, RectRoi)`。返回源坐标边界、u64 计数、经溢出检查的 u64 总和与 f64 均值。集成测试覆盖超过 u32 上限的强度总和。 |
| 独立数值核对 | 外部 Rust 调用者以独立像素表核对全部 150 个合法矩形，包括每个单像素与整幅图。整图得到 20 / 371153 / 18557.65。另检查 2986 组无效边界均产生错误。处理前后的源像素一致。 |
| 真实窗口测量 | 规划对话复跑仓库内 Windows 冒烟脚本。在 144 DPI 测试窗口以 eframe 指针事件驱动正式查看器代码，并通过 UI Automation 读取。正向拖选得到 6 / 59577 / 9929.5。缩放、平移、白点降到 25000 后，从另一方向重新框选同一源矩形，得到完全相同的边界与结果。 |
| 单像素与文档状态 | 点击右下边缘像素得到 1 / 12345 / 12345。加载失败或尚未结束时保留已选 ROI，成功替换图像后清除旧选区和读数。独立 QA 另从右下逆向拖选整图，均值为 18557.65。 |
| M1 回归与工程检查 | 正式 EXE 的文件路径、命令行打开、坏文件恢复及 32768×1 长轴图像通过。Windows GNU 的锁定离线全目标构建、12 项 core 测试、5 项 viewer 测试、Clippy 与格式检查通过。三平台 CI 已配置，本轮平台实测为 Windows。 |

复验使用 `cargo build --workspace --all-targets --locked`、`cargo test --workspace --locked` 和 `pwsh -NoProfile -File crates/imagejrs-viewer/tests/windows-smoke.ps1`。[核心实现](../crates/imagejrs-core/src/measure.rs) · [窗口验收脚本](../crates/imagejrs-viewer/tests/windows-smoke.ps1) · [桌面验证记录](gui-validation.md)

本轮通过原有两个 GPT-6.2 Sol high 执行会话派发任务。SuperARIS 为核心与桌面分别生成 engineer/0003 和 viewer/0002 恢复包。原生 owner 绑定仍为空，执行回执通过 Codex Desktop 取得。

## M3 的输入

已确认的持久化清单将导出、会话、ROI 与测量跨重启保存列为延后。M3-01 可以按当前 TIFF profile 和真实样本评估下一项读取需求。M3-02 和 M3-03 涉及新增保存承诺时，先确定要保存的字段、重开后的预期结果与独立读回方法。当前的格式支持矩阵见 [IO 验证记录](io-validation.md)。
