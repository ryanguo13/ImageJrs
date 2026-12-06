# M2 准入工作中的 SuperARIS 上下文

2026-11-26，规划对话通过 Codex Desktop 向两个 GPT-6.2 Sol high 会话派发工作。SuperARIS 0.1.0 依据同一份项目计划、M0 backlog、ADR-001、ADR-002 和首包证据，为每个执行会话准备了恢复包。

| 执行会话 | SuperARIS 本机产物 | 写入范围 |
|---|---|---|
| 核心与 TIFF，`01a2187a-f848-7c33-87bb-5b29832360d4` | `.aris/workbench/context/engineer/0002/packet.md` | `crates/imagejrs-core/`、`testdata/`、`docs/io-validation.md` |
| 桌面查看器，`01a21888-685e-7bb3-9f1e-5838bfebe8ba` | `.aris/workbench/context/viewer/0001/packet.md` | `crates/imagejrs-viewer/`、`docs/gui-validation.md` |

生成入口为已安装 Python 包的 `superaris.context.prepare_context`，参数包括项目根目录、表中角色、`harness="codex"`、`skills=["project-agent"]`、原始恢复材料和角色写入范围。两个包都使用 ARIS 固定版本 `8f493923f28c3f991dcca1287db97aa780d0969b`。已核对实际写入的线程号、同目录的 `navigation.md` 和 `skills/project-agent/SKILL.md`。以下命令可在本工作区复核现状。

```powershell
superaris board . --json
Get-Content .aris/workbench/context/engineer/LATEST_PREPARED.md
Get-Content .aris/workbench/context/viewer/LATEST_PREPARED.md
Get-FileHash .aris/workbench/context/engineer/0002/packet.md
Get-FileHash .aris/workbench/context/viewer/0001/packet.md
```

核验时，两份包的 SHA-256 依次为 `10683ec5eea97bc72af5d5655564955744309bae86a6995fec9f5b4db52a9f43` 和 `73fc17a80dabbdc1be23b83b3214ba9fdd98cce6688642d993be0c6809663cdb`。当时 SuperARIS 看板返回空角色与任务数组，接收器状态为 `unknown`，项目缺少 `launch.json`。Herdr Core 针对该项目只列出两个 Pi 终端。实际派发与回报沿用已有 Codex 会话，由规划对话核对交付；恢复包与看板各自反映本地准备情况和已登记的原生绑定情况。

规划对话将上述路径分别发回原执行会话。核心会话回报已读取 engineer/0002 和 project-agent 指引，子代理提供多 strip 与异常输入测试矩阵。查看器会话回报已读取 viewer/0001 并核对会话编号，其子代理验证了定向窗口自动化的可行性。两条读取回执均来自 Codex Desktop。
