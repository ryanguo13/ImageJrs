# ImageJRS 项目规划

> 状态：规划草案 v0.1（2026-11-26）。目标是用 Rust 构建科学图像分析桌面应用，借鉴 ImageJ1/ImageJ2 的用户工作流与可扩展思想；不是承诺逐行移植或兼容所有旧插件。

## 1. 愿景与成功定义

交付一个跨平台、可复现、可扩展的科学图像工作台，覆盖打开/检查/显示、基础分析与处理、宏/命令自动化、插件扩展及常见显微镜数据工作流。核心算法与数据模型应可脱离 GUI 使用，支持测试、批处理和未来替换 UI。

首个可发布版本（MVP）的成功标准：

- Windows、Linux、macOS 至少完成持续集成构建；优先先打通 Windows 开发体验。
- 可打开常用 PNG/JPEG/BMP 与多页 TIFF；正确显示灰度、RGB、16-bit 和 float32 数据，不把科学像素值默默压成 8-bit。
- 支持 2D 图像及带 Z/C/T 轴的 stack/hyperstack 导航；轴、类型、像素尺寸与单位元数据有明确模型。
- 提供缩放/平移、亮度对比度、通道/切片选择、像素探针、直方图、ROI、基础测量及非破坏性显示变换。
- 至少提供一组基础处理命令（裁剪、翻转/旋转、阈值、投影、算术/滤波中的首批子集），并在测试数据上有数值回归测试。
- 命令可由 UI 调用，也可由批处理入口调用；用户可查看命令参数、进度、日志和错误。
- 有可重复的测试样本、架构说明、构建说明、版本化发布计划和明确的格式/插件兼容声明。

非目标（MVP）：完整复刻 ImageJ1 全部菜单；直接加载 Java `.jar` 插件或承诺宏源码完全兼容；替代 Fiji/Bio-Formats 的全部厂商格式；首版实现任意维度、任意后端的通用分布式数组；临床诊断用途。

## 2. 参考项目与可复用边界

### ImageJ1

参考 ImageJ1 的直接、可发现的菜单命令、当前图像工作流、宏记录/回放、插件生态和轻量桌面交互。ImageJ1 的传统模型常以 `ImagePlus` 包装由 slices 构成的 `ImageStack`；这适合用户理解，但不应限制新核心的数据表示。ImageJ1 仓库代码和发行物有独立许可/版权声明，任何复制代码、算法实现或测试资产都必须逐项确认来源、许可和归属；仅参考行为和公开接口思想，不复制代码。

### ImageJ2 / SciJava / ImgLib2 / SCIFIO / ImageJ Ops

借鉴模块化分层：N 维数据及轴语义、格式 IO、可复用 Ops、命令执行、插件注册、UI 分离。特别是把像素代数、坐标遍历和存储方式分开，将命令输入/算法执行/UI 表单解耦。具体 Rust 结构应尽量简单，避免照搬 Java 服务容器的复杂度。

### rust-anything

`rust-anything`（`https://github.com/erkamyaman/rust-anything`，官网 `https://rust-anything.com`）是增量迁移与行为差分工具：对原程序运行记录输入输出，再对 Rust 实现重放比较；它不是自动翻译器、图像库、GUI 框架或 ImageJ 插件运行时。注意不要与同名的 `https://github.com/x-cmd-install/rust-anything` 混淆；后者是自动收集的项目元数据仓库，不是应用运行时库，且调研时未见声明许可证。ImageJRS 从空目录起步，并没有可供录制的现有 Rust/Java 应用接口，因此它不是项目初始化的必需依赖。可以在未来复用其“记录真实行为、差分回归、逐单元迁移”的思想，或对一个清晰定义的旧行为适配器做评估；录制/重放必须在隔离测试数据和无生产凭据环境进行。项目的主要质量门应是本仓库自己的黄金样本、性质测试、格式一致性测试和基准。

## 3. 建议架构

Rust workspace 按职责拆 crate，先少量 crate，随着 API 稳定再拆分：

```text
imagejrs/
  crates/
    imagejrs-core/       图像、轴、像素类型、校准、元数据、ROI、文档状态
    imagejrs-ops/        纯算法/可组合操作、参数与结果类型
    imagejrs-io/         格式探测、导入/导出适配器、元数据映射
    imagejrs-runtime/    命令目录、执行上下文、取消/进度/日志、插件边界
    imagejrs-ui/         桌面 UI、视图状态、交互和绘制
    imagejrs-app/        二进制入口、配置、启动与打包
  plugins/               外部插件样例（后续阶段）
  testdata/              小型合成/可再分发样本和来源说明
  docs/                  ADR、格式支持矩阵、用户/开发者文档
```

依赖方向：`core` 不依赖 GUI、文件格式实现或全局状态；`ops` 依赖 core；`io` 产出统一 Dataset；`runtime` 负责调用 ops/io 插件；UI 通过 runtime/core API 工作。长任务跑在线程池/后台任务中，以消息回报 UI；图像数据与视图状态分离。

### 核心数据契约

- `ImageDocument`：数据集、轴定义、物理校准、元数据、显示设置、ROI/标注和来源信息。
- 轴是有序的具名轴（至少 X/Y；可选 Z/C/T；可保留未知轴），明确索引/单位；不把 channel 与 RGB 样本混为一谈。
- 像素类型显式保留 `u8/i8/u16/i16/u32/i32/f32/f64` 等；色彩模型/样本布局与强度图像分开描述。
- 存储后端先支持内存连续数组和按平面/块访问的 lazy source；UI 只请求当前视口或 plane，避免大 hyperstack 全量解码。
- 操作默认返回新结果或显式编辑事务；显示 LUT/contrast 不修改原始像素。强度转换、量化和有损导出必须显式发生并可告知用户。
- 错误类型区分格式/损坏/不支持/资源不足/取消/算法参数，并带可展示的上下文。

## 4. 技术选型（候选，须用小型 spike 验证）

| 领域 | 候选 | 选择依据与验证点 |
|---|---|---|
| 数组与数值 | `ndarray`，按需评估自有 `ImageSource`/视图 trait | 生态成熟、易测试；需验证大数据 lazy/tiled 的抽象，不要强制所有格式全量落入 ndarray。 |
| 常规栅格 IO | `image` | PNG/JPEG 等常见格式；验证位深与元数据保留边界。 |
| TIFF | `tiff` crate 或专用 reader | 多页、BigTIFF、压缩、16/32-bit、增量读取、ImageJ/OME 元数据的覆盖矩阵必须实测。不要仅凭 crate 简介假设兼容。 |
| 生物显微镜 IO | `ndbioimage` 仅作候选对照；评估 OME-TIFF/OME-Zarr 生态 | 先定义所需格式，再验证维护状态、许可证、性能、完整性。其文档/feature 列表可能包含 Bio-Formats Java 与 GPL 格式相关功能；锁定版本前需审计默认/可选 feature、传递依赖和无 Java 构建。未完成该审计前不得作为默认核心依赖。Bio-Formats 可作为外部互操作/对照方案，非 Rust 核心依赖承诺。 |
| GUI | `egui`/`eframe` 作为首选 spike；比较 Slint | egui 迭代快且纯 Rust 体验较好；验证高 DPI、无障碍、菜单/快捷键、dock 面板、GPU 上传与跨平台打包。UI 不能泄漏到 core。 |
| 并行 | `rayon` 与异步 IO按需组合 | CPU 像素操作并行；取消、线程数控制和与 UI 的调度需验证，不默认把所有任务异步化。 |
| 插件 | 早期静态注册/内建命令；后期 WASM/WASI 或版本化 C ABI | Rust 原生 ABI 不稳定，不允许跨动态库直接暴露 Rust trait/类型。先界定沙箱、权限、版本兼容和许可证，再决定运行时。 |
| 脚本/宏 | 先稳定命令 schema 与 JSON/RON 批处理；后评估 Rhai 等嵌入式脚本 | 先让 UI 和自动化共享同一 command API；ImageJ1 Macro 兼容需要独立兼容层及测试集，不混入核心。 |
| 配置/日志 | serde + tracing 等常见生态候选 | 保留 schema 版本、可诊断日志与隐私边界。 |

所有候选 crate 在加入前检查活跃度、MSRV、许可证、依赖树、目标平台与格式实际覆盖。不得仅以 crates.io 搜索摘要作为采用证据。

## 5. 里程碑与验收

### M0：项目定义与技术验证（1-2 周）

产物：支持矩阵草案、术语/数据模型 ADR、UI 与数据 IO spike、样本/许可清单、CI 骨架建议。
验收：验证至少一个多页 TIFF 和一个 16-bit/float 数据读取路径；在 spike 中确认 GUI 能显示单 plane 且后台任务不冻结窗口；记录未支持能力及性能基线。

### M1：核心数据与最小查看器（2-4 周）

产物：core crate、错误与数据契约、打开 PNG/TIFF、plane 导航、zoom/pan、像素探针、对比度/LUT、基本 CI。
验收：合成 2D/Z/C/T fixture 的轴映射测试通过；原始数值不因显示转换变化；超出资源限制或损坏文件有受控错误。

### M2：图像科学基础（3-5 周）

产物：ROI 几何和测量、直方图、阈值、裁剪/翻转、投影或首批滤波、校准单位、命令参数 schema、进度/取消。
验收：数值算法以确定性 fixture 对比；ROI 坐标在 zoom/pan 与轴切换下正确；批处理与 UI 调用相同操作并得同结果。

### M3：格式与文档工作流（持续，首批 3-6 周）

产物：打开/保存与格式能力矩阵；多页 TIFF 元数据 round-trip；近期文件/会话；项目/宏记录格式。
验收：所有支持格式有正反向 fixture（若只读则声明）；未支持压缩/标签不会被静默丢弃；大文件读取有内存/时间基线。

### M4：扩展与自动化预览（3-6 周）

产物：稳定的 command/plugin manifest、示例第三方扩展、CLI/headless batch、脚本原型和 ImageJ1 兼容评估。
验收：扩展崩溃/错误可隔离并有版本不匹配提示；命令 schema 有版本；兼容性声明通过真实宏/插件测试集，而非推测。

### M5：Beta 与发布（持续）

产物：签名/打包评估、自动更新决策、用户文档、崩溃/日志策略、性能与内存基线、发布流程。
验收：三平台构建和关键路径 smoke test；升级/配置迁移可测；格式支持、许可和已知问题公开。

时间是顺序和工作量级别的起点，不是承诺；M0 的 spike 结果可能改变依赖与阶段边界。当前目标用户/首个科学工作流尚未由项目负责人确认，因此本节是候选范围而非承诺；M0 Exit Gate 必须选定一个端到端代表工作流和最小 Must-have 子集，并将未纳入能力标为 Deferred。未完成该决策不得以“可进入 M1”结项。

### MVP Exit Gate（M0 必须形成决策）

- 选择一个目标用户与代表工作流；用输入数据、操作序列、期望产物描述可端到端验收的场景。
- 发布带版本号的 TIFF/OME-TIFF 支持 profile：必需 sample layout、位深/有无符号、端序、strip/tile、压缩、IFD/series 规则、需要保留的校准与元数据；未知或冲突元数据如何降级/报错。每一条 Must-have 能力关联可复现、可合法分发的 fixture。
- 明确 M0 是否要求同时验证 16-bit 与 float32；目前表中“16-bit 和 float32”是候选目标，不等于两者已被验证。MVP 宣称范围必须有对应 fixture、期望像素值和映射测试。
- 对纳入 MVP 的每个测量/运算明确整数舍入、溢出、NaN/Inf、阈值边界、直方图 bins、ROI 边界是闭/开等语义；提供期望输出与精确/容差比较规则。显示 LUT/contrast 不得改变测量或导出的源像素值。
- 明确首个版本的持久化承诺：只读查看、导出、ROI/标注、派生图像和操作历史分别哪些必须跨重启保留；若有派生结果，记录输入来源、参数、校准和软件版本。
- 依赖 `ndbioimage` 前审查固定版本/功能集/传递依赖/许可证，验证是否可在符合产品部署约束的无 Java 构建中使用；不满足则回退到专用 reader 或外部互操作适配器，不把它当隐式核心依赖。

## 6. 工作流与工程质量门

- 每个命令定义输入、输出、参数 schema、单位/轴约束、线程/取消语义、是否变更原始数据及可重复性。
- 数据格式测试使用合成样本优先；第三方样本记录出处、许可、版本、校验和。避免提交未获再分发授权的数据。
- 算法测试：边界/空输入/NaN/溢出/轴映射/单位/ROI 覆盖；性质测试覆盖保持不变量；确定性输出使用黄金基准。
- IO 测试：像素值、轴顺序、校准、元数据与写回行为分开验证；unsupported 采用明确错误或显式有损路径。
- 性能测试在正确性通过后建立，记录机器、数据形状、算法、线程数、冷/热缓存；不把微基准结果宣传成端到端性能。
- PR 质量门：fmt、clippy、单元/集成测试、许可证与依赖审查；UI 变更做关键交互冒烟；不因追求兼容牺牲错误透明度。
- 采用 ADR 记录关键架构选择；公共 crate API 未稳定前保持 `0.x`，必要时进行明确版本迁移。

## 7. 首批执行任务

1. 建立项目根说明、Cargo workspace、CI 矩阵和开发规范（在技术 spike 之后，避免过早锁定依赖）。
2. 建立 ADR-001：目标用户、MVP 范围和非目标。
3. 建立 ADR-002：`ImageDocument`、轴、像素类型、校准、元数据与 ROI 模型。
4. 做 ndarray/lazy source 表示和 TIFF reader 小型 spike；列出压缩/位深/元数据能力和实测差异。
5. 做 egui 与 Slint 的最小图像画布 spike，检查高 DPI、zoom/pan、交互响应和部署体积。
6. 为一组自制小型 TIFF/PNG 建立 fixture 与 golden tests，标明文件生成方式及 license。
7. 决定 command schema、错误/日志、线程/取消契约；将其作为 UI 和 headless 入口的共同 API。
8. 之后才创建第一版 core/io/ui crates 并实现 M1。

## 8. 风险与缓解

- **格式兼容范围过宽**：厂商格式和 TIFF 变体繁多。缓解：公开支持矩阵，按需求排序，优先 OME-TIFF/常用 TIFF；遇到不支持明确报错或通过可选互操作路径处理。
- **数据模型过度简化**：二维 `Vec<u8>` 无法表达科学图像。缓解：M0 固定轴/像素/校准契约，测试多类型、多轴和 lazy source。
- **插件 ABI 与安全**：Rust ABI 不稳定，原生插件可执行任意代码。缓解：初期内建/静态命令，后续版本化稳定 ABI 或 WASM 沙箱并做安全评审。
- **错误地宣称 ImageJ 兼容**：Java 插件与宏依赖 JVM 和历史行为。缓解：将互操作定义为独立分级目标，每一项都有兼容测试集；不称为完全兼容除非证据覆盖。
- **依赖许可证/维护风险**：格式库覆盖、许可证和维护状态变化。缓解：锁版本、SBOM/许可证扫描、备选方案和季度复核。
- **大数据资源耗尽**：整栈解码可能占满内存。缓解：lazy plane/tile 访问、解码限额、取消、内存压力测试。
- **rust-anything 测试边界误用**：记录通过只证明录制案例行为一致。缓解：仅作为差分补充，配合属性测试、格式标准 fixture、独立算法验证；绝不作为科学正确性的证明。

## 9. 参考来源

- ImageJ1 源码：<https://github.com/imagej/ImageJ>
- ImageJ 源码组织说明：<https://imagej.net/develop/source>
- ImageJ1 插件开发与旧 API 概览：<https://imagej.github.io/develop/ij1-plugins>
- ImageJ2 架构：<https://imagej.net/develop/architecture>
- SciJava 插件、Context 与服务：<https://imagej.net/libs/scijava>
- ImageJ2 插件：<https://imagej.net/develop/plugins>
- ImageJ Common：<https://imagej.github.io/libs/imagej-common>
- ImageJ2 论文：<https://doi.org/10.1186/s12859-017-1934-z>
- rust-anything 源码：<https://github.com/erkamyaman/rust-anything>
- rust-anything 项目定位：<https://rust-anything.com/docs/introduction/what-is-rust-anything>
- rust-anything 行为录制/差分限制与安全提示：<https://rust-anything.com/docs/introduction/quick-start>
- Rust TIFF crate：<https://github.com/image-rs/image-tiff>
- `ndarray`：<https://github.com/rust-ndarray/ndarray>
- `image`：<https://github.com/image-rs/image>
- egui/eframe：<https://github.com/emilk/egui>
- Slint（GUI 对照候选）：<https://github.com/slint-ui/slint>
- DICOM Rust ecosystem（后续格式候选）：<https://github.com/Enet4/dicom-rs>
- NIfTI Rust crate（后续格式候选）：<https://github.com/Enet4/nifti-rs>
- `ndbioimage` 文档和功能列表（风险审计候选，不代表已选型）：<https://docs.rs/ndbioimage/latest/ndbioimage/>；<https://docs.rs/crate/ndbioimage/latest/features>
- ImageJ1 Macro 参考：<https://imagej.net/ij/developer/macro/macros.html>

链接仅用于规划阶段来源追踪。正式依赖/许可决策应核验所选版本的仓库 LICENSE、维护状态、平台支持和实际测试覆盖。
