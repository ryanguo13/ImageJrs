# ImageJRS M0 首包执行记录

2026-11-26，Windows PowerShell，ImageJRS 仓库根目录。采用 ADR-001 的单平面检查与测量场景作为实验假设。

## 交付与样本自检

- [ADR-002 草案](adr/ADR-002-scientific-image-data-model.md)定义了轴、像素类型、存储与显示的边界，以及矩形 ROI 取样规则。
- [TIFF 样本](../testdata/calibration-slide-16bit.tif)、[生成与自检程序](../testdata/u16_tiff_fixture.py)和[样本说明](../testdata/README.md)给出来源、再分发说明、复验命令、像素表和手算值。

| 项目 | 结果 | 本机证据 |
|---|---|---|
| 标准库生成与重复生成 | 通过 | Python 3.13.14 生成 198 字节，重建与交付件的 SHA-256 均为 `fd134a39ca58d4fd2554ab90c19032b6cc16e2d40e5d0764db22ce4669b6dc69`。 |
| TIFF 结构与元数据自检 | 通过 | classic TIFF 小端签名、单 IFD、5 × 4、单通道 unsigned 16-bit、单未压缩 strip、左上原点。分辨率与 ImageDescription 标签缺失符合预期。 |
| 独立解码与 ROI 自检 | 通过 | Pillow 12.2.0 在预期 X/Y 坐标解码出全部 20 个值。按左闭右开索引取 `[1,4) × [1,3)`，得到 `(300, 1024, 4096, 5000, 16384, 32773)`，计数 6、总和 59577、均值 9929.5，与手算一致。 |
| Rust reader、轴映射及数据访问 | 未验证 | M0-04 要用候选 Rust reader 核对同一像素表、IFD/轴解释、物理校准缺失及 ROI 期望值。多页与位深范围按 M0 决策单独取证。 |
| 实际显示、对比度、ROI 交互 | 未验证 | 后续 GUI 与测量集成需核对同一 ROI 在调整对比度前后的源值均值，以及屏幕坐标转换和边界。 |

## SuperARIS 本机上下文

| 命令 | 退出码和观测结果 |
|---|---|
| `superaris board .` | 0。项目为 ImageJRS，收件记录为 `unknown`。 |
| `superaris board . --json` | 0。准备前后均显示 `host=herdr`、`roles=[]`、`tasks=[]`。`launch.json`、`bridge.json`、`receiver.json`、`receiver-control.json` 均缺失。 |
| `superaris context . --role codex --task 'ImageJRS M0-02 数据模型 ADR 草案与 M0-03 自制 u16 TIFF 样本和本地复验'` | 1。原始报错为 `No recorded owner for role 'codex'; start or explicitly adopt that role first`。该命令要求项目已有角色绑定。 |
| `superaris start . --plan --preset codex --only-role engineer --no-attach --no-receiver --no-install` | 0。预览确认角色为 `engineer`、harness 为 `codex`、技能为 `project-agent`、`will_mutate=false`。 |
| `& C:/Users/jguo121/AppData/Local/Programs/herdr-core/hc.exe ls --json` | Herdr Core 列出项目下两个现有 `pi` 终端。当前对话没有可核实的 Herdr Codex 终端绑定。 |
| `superaris context . --role engineer --task 'ImageJRS M0-02 数据模型 ADR 草案与 M0-03 自制 u16 TIFF 样本和本地复验'` | 1。生成本地文件后复查，原始报错为 `No recorded owner for role 'engineer'; start or explicitly adopt that role first`。 |

为在当前对话继续，使用已安装的 SuperARIS 0.1.0 context 模块准备文件。这个本机替代命令首次运行时下载了固定版本 ARIS `8f493923f28c3f991dcca1287db97aa780d0969b` 到该工具的用户缓存。

```powershell
$superarisPython = 'C:/Users/jguo121/AppData/Local/pipx/pipx/venvs/superaris/Scripts/python.exe'
@'
import json
from pathlib import Path
from superaris.context import prepare_context

result = prepare_context(
    project=Path.cwd(),
    role="engineer",
    harness="codex",
    task="Complete only the first M0 package in the current Codex chat: M0-02 draft and M0-03 synthetic u16 TIFF fixture and self-check.",
    skills=["project-agent"],
    recovery=[
        "PROJECT_PLAN.md",
        "M0_BACKLOG.md",
        "docs/adr/ADR-001-product-scope.md",
        "docs/adr/ADR-001-decision-log.md",
    ],
    write_scope=["docs", "testdata"],
)
print(json.dumps(result, ensure_ascii=True, indent=2))
'@ | & $superarisPython -
```

模块命令退出 0，生成 `.aris/workbench/context/engineer/0001/packet.md`、导航、恢复指针和 `project-agent` 技能副本，并自动生成根目录 `AGENTS.md` 恢复入口。本对话已读取生成的导航及原始项目材料。原生角色绑定和任务投递仍未验证。恢复入口和 `.aris/` 是本机生成文件。

## 按 backlog 核对

| 票据 | 本包证据 | 尚缺 |
|---|---|---|
| M0-02 | ADR-002 草案覆盖文档、轴、像素、校准、元数据、ROI、来源、连续内存和 lazy plane/tile 访问。C 轴与 RGB 样本各有定义，显示状态独立于源强度，core 的依赖边界和 spike 待决项已列出。 | 草案已覆盖 backlog 的文档条目，待规划复核。存储接口、IFD/轴映射、校准政策、大 ROI 精度和其他类型的测量语义仍待相应 spike 或范围决议。 |
| M0-03 | 首个自制 TIFF 的生成、来源、版本、CC0 1.0 再分发说明与校验和齐备。Pillow 分别核对了像素与布局和元数据缺失。 | 完整 PNG/TIFF 样本清单和生成计划、带版本的 TIFF/OME-TIFF 支持 profile、每项 MVP Must-have 对应的测试矩阵，以及缺失、损坏、冲突元数据和不支持输入的政策与用例。若纳入 OME，还缺 `DimensionOrder`、`TiffData` 与重排等映射用例。 |

## 规划对话待裁决

1. 确认 ADR-001 的用户场景与 MVP 边界，决定 M0 是否同时要求 u16 与 float32，并将多页读取实验与 MVP 多页导航分别确认。
2. 复核 ADR-002 的 X/Y、C 与 RGB、半开 ROI、源值均值和错误约定，确认应携带的校准、元数据与跨重启状态。
3. 确认 TIFF/OME-TIFF profile 的 Must-have 项和对应样本，包括单样本的 CC0 1.0 记录。由规划对话按确认范围派发 M0-04。
