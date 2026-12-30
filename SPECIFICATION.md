# MorphCraft — 工程架构与全阶段开发规范 (SPECIFICATION.md)

## 0. 项目愿景、身份标识与开源协议准则
本项目（正式定名：**MorphCraft**）旨在构建一款面向中国大陆网络环境深度优化、兼具 **PCL2 级零门槛交互** 与 **Prism / XMCL 级底层工程能力** 的跨平台次世代 Minecraft 启动器。

* **项目正式标识（App Identity）**：
  * **产品名称**：`MorphCraft`
  * **应用包标识符（Bundle Identifier）**：`org.morphcraft.launcher`
  * **命令行可执行程序名（CLI Binary）**：`morphcraft`
  * **合规网络 User-Agent**：`MorphCraft/<Version> (Contact: https://github.com/Morphling0717/MorphCraft)`
* **开源协议**：`GPL-3.0-or-later`（若后续涉及自建开源联机信令/Web 服务端同步分发，相关服务端组件可采用 `AGPL-3.0-only`）。
* **上游许可证合规矩阵与净室红线（Clean-Room Boundary）**：
  1. **兼容开源项目的引用与归属边界**：参考学习 `GPL-3.0-only`（Modrinth App、Prism Launcher）、`GPL-3.0-or-later`（HMCL）、`MIT`（XMCL）、`LGPL-3.0`（EasyTier；依据 `LGPL-3.0` 第 2(b) 条允许直接组合进 `GPL-3.0` 工程）及 `CC0-1.0`（`Meloong-Git/PCLHelp`）的设计思路与算法时，MorphCraft 核心 Rust/TS 代码坚持独立编写以维持主仓库 `GPL-3.0-or-later` 授权弹性；凡借鉴或移植具体算法、规则表与独立桥接组件的，必须在对应源码文件头部及根目录 `THIRD_PARTY_NOTICES.md` 完整保留原作者版权声明、Commit 来源与修改记录（若后续在组合分发中直接引入 `GPL-3.0-only` 代码片段，则在整体二进制分发层面遵循 `GPL-3.0-only` 约束）。
  2. **非标准开源项目的净室边界（`Meloong-Git/PCL` 主仓库）**：`Meloong-Git/PCL` 主仓库采用自定义《PCL 分发有限许可 / 存储库合理使用指南》，与 `GPL-3.0` 不兼容。本项目对其严格执行**净室原则（Clean-Room / Idea-Only）**——不读取、不复制、不改写、不逐行转译其 VB.NET 源码或内置正则字符串字面量，MorphCraft 的命名、UI 视觉与主题体系完全独立设计；崩溃诊断规则库全部基于 `PCLHelp` (`CC0-1.0`)、真实 JVM/ModLoader 标准日志格式及 `HMCL` (`GPL-3.0-or-later`) 自主编写。
* **核心体验原则**：
  1. **渐进式披露（Progressive Disclosure）**：默认界面仅暴露“选版本/整合包、一键启动、搜资源”，避免将高阶 JVM 参数、Hooks、底层组件表直接展示给普通玩家；所有高阶控制统一收拢至「极客模式 / 专业面板」。
  2. **开箱即用（Zero-Config）**：国内镜像自动测速切换、Java 运行时按需静默托管、单目录绿色便携（Portable）优先。
  3. **UI 高响应度**：文件 I/O、Hash 计算、网络请求、压缩包解析全部下沉至 Rust 异步线程池，确保前端保持高帧率流畅响应。

---

## 1. 前置调研阶段（Pre-Phase）：逐项目、分切片（Staged）源码精读与增量归档规范

> **铁律（防上下文过载与细节遗漏）**：
> 1. **严禁一次性拉取或同时阅读多个参考项目！** 必须严格按下方 `Project 1 -> Project 5` 的顺序**逐个击破**。
> 2. **单项目内部分切片（Sub-Stage）推进**：每个参考项目内部已拆分为 3 个阅读切片。每次只聚焦 **1 个切片** 的源码目录，读透所有边缘分支（Edge Cases）、异常处理与 Hack 细节，严禁走马观花。
> 3. **即时增量落盘（Incremental Documentation）**：**每读完一个切片（Sub-Stage），必须立即将有价值的技术发现追加写入 `docs/research/` 下对应的独立 Markdown 文档中**，落盘保存后才允许进入下一个切片或下一个项目，绝不允许“全部读完再凭印象统一写总结”。

### 1.1 物理隔离区与调研归档目录规范
所有参考源码统一按需拉取至主仓库外部的平级目录 `../launcher-references/`（严禁混入主工程目录污染 IDE / Rust Analyzer / Agent 索引）；而每次阅读产出的技术笔记必须实时写入主仓库内的 `docs/research/` 目录：

```text
../launcher-references/               # [主仓库外部] 按需逐个 git clone --depth=1 拉取
MorphCraft/
└── docs/
    └── research/                     # [主仓库内部] 增量调研知识库（每读完一个 Stage 立即写入）
        ├── 01_modrinth_theseus.md    # Modrinth App 分阶段精读笔记 (GPL-3.0)
        ├── 02_xmcl.md                # XMCL 分阶段精读笔记 (MIT)
        ├── 03_prism_launcher.md      # Prism Launcher 分阶段精读笔记 (GPL-3.0)
        ├── 04_hmcl.md                # HMCL 分阶段精读笔记 (GPL-3.0)
        ├── 05_pcl2.md                # PCLHelp (CC0-1.0) 知识库精读 & PCL2 净室思想调研笔记
        └── 00_SYNTHESIS_PLAN.md      # 5 个项目全部读完后的跨项目架构融合与排期修订总表
```

### 1.2 单次切片落盘记录模板（每次发现有价值技术必须包含的要素）
在 `docs/research/0X_*.md` 中记录每一项发现时，禁止写空洞概括，必须精确到可复现级别：
* **上游源码定位**：具体文件路径、行号区间、核心结构体/类名与函数名（例如 `packages/app-lib/src/state/process.rs -> Metadata::fetch`；净室调研项仅标注模块职责与黑盒策略）。
* **核心机制拆解**：它的状态机是怎么流转的？并发原语与数据结构如何设计？解决了什么棘手问题？
* **魔鬼细节 / 隐藏防崩点（重点！）**：源码里有哪些针对奇葩系统、坏文件、网络抖动、并发锁的 `workaround` 或特殊判断？
* **本项目吸纳方案**：在 MorphCraft 的 Rust + Tauri 架构中，这一块可以直接在 `GPL-3.0` / `MIT` / `CC0-1.0` 下移植（注明 `THIRD_PARTY_NOTICES.md` 署名项），还是净室独立实现？对应落入哪个 Crate 和哪个 Phase？是否需要补充数据库 Schema？

---

### 1.3 五大标杆项目逐个分阶段（Sub-Stage）精读路线图

#### 【第 1 站】Modrinth App (`modrinth/code`, GPL-3.0) —— 夯实同构 Rust + Tauri 底座
* **拉取指令**：`git clone --depth=1 https://github.com/modrinth/code.git ../launcher-references/modrinth-code`
* **分阶段阅读与落盘任务（写入 `docs/research/01_modrinth_theseus.md`）**：
  * **Stage 1-A（状态引擎与并发互斥锁）**：精读 `packages/app-lib/src/state/`。重点摸清 SQLite 连接池管理、目录初始化，以及它是如何设计**实例级异步互斥锁（Instance Mutex / Profile Lock）**来防止“安装途中点启动”或“Windows 下游戏运行时增删文件触发文件占用锁死”的 -> *读完立即落盘*。
  * **Stage 1-B（异步任务树与 IPC 节流通信）**：精读 `packages/app-lib/src/event/` 与 `apps/app/` Tauri 桥接层。摸清后台高并发下载/解压进度如何聚合节流推送给前端而不卡爆 WebView，以及任务中途取消后的半成品回滚清理逻辑 -> *读完立即落盘*。
  * **Stage 1-C（游戏拉起与 `.mrpack` 规范）**：精读 `packages/app-lib/src/launcher/` 与整合包导入模块。记录其进程守护、标准输出捕获以及 `.mrpack` 解析的完整边界条件 -> *读完立即落盘，完成第 1 站*。

#### 【第 2 站】XMCL (`Voxelum/x-minecraft-launcher`, MIT) —— 吃透 CAS 硬链接池、容错解析与 P2P 房间同步
* **拉取指令**：`git clone --depth=1 https://github.com/Voxelum/x-minecraft-launcher.git ../launcher-references/xmcl`
* **分阶段阅读与落盘任务（写入 `docs/research/02_xmcl.md`）**：
  * **Stage 2-A（全局 CAS 资源池与跨盘链接降级）**：精读 `xmcl-runtime/resource/`。彻底摸清文件入库 Hash 计算、硬链接（Hardlink）映射、引用计数垃圾回收，以及跨磁盘分区（如 C 盘与 D 盘）硬链接失败时的降级策略 -> *读完立即落盘*。
  * **Stage 2-B（畸形文件嗅探与加载器安装器）**：精读 `packages/mod-parser/` 与 `packages/installer/`。重点挖掘它如何容错解析国内群文件/网盘常见的损坏 Zip 头、双重后缀（`.jar.zip`）、禁用后缀（`.jar.disabled`）及老旧非标 `mcmod.info` -> *读完立即落盘*。
  * **Stage 2-C（WebRTC P2P 联机与房间环境同步）**：精读联机穿透与 Peer 模块。拆解其局域网端口转发、NAT 穿透握手流程，以及房主向房客增量同步 Mod 清单与非公网配置文件的安全校验协议 -> *读完立即落盘，完成第 2 站*。

#### 【第 3 站】Prism Launcher (`PrismLauncher/PrismLauncher`, GPL-3.0) —— 攻克声明式 Meta 补丁、原地升级与极客控制
* **拉取指令**：`git clone --depth=1 https://github.com/PrismLauncher/PrismLauncher.git ../launcher-references/PrismLauncher`
* **分阶段阅读与落盘任务（写入 `docs/research/03_prism_launcher.md`）**：
  * **Stage 3-A（声明式 Meta 元数据解耦架构）**：精读 `launcher/meta/` 与 `launcher/minecraft/`。研究它如何将不同 MC 版本的特殊兼容补丁（如 LWJGL ARM64 替换、Log4j2 漏洞修复参数、老版本失效资源代理）抽离为静态 JSON 组件补丁，以及有序组件栈（Component Stack）如何合并参数与 Classpath -> *读完立即落盘*。
  * **Stage 3-B（整合包无损原地更新与 CurseForge 兜底）**：精读 `launcher/modplatform/`。重点提取**整合包原地升级（In-place Update）的三向差异合并算法**（如何精准保留玩家自加 Mod 和修改过的配置），以及 CurseForge 禁止第三方 API 下载时的**内置浏览器引导 + Downloads 目录文件自动捕获状态机** -> *读完立即落盘*。
  * **Stage 3-C（极客级控制链）**：精读 `Pre-launch` / `Wrapper` / `Post-exit` Hooks 执行器、实例级专属账号绑定、CLI 命令行直连参数以及日志脱敏上传 `mclo.gs` 的正则清洗规则 -> *读完立即落盘，完成第 3 站*。

#### 【第 4 站】HMCL (`HMCL-dev/HMCL`, GPL-3.0) —— 挖掘全版本奇葩兼容、国产系统填坑与开源 EasyTier 联机
* **拉取指令**：`git clone --depth=1 https://github.com/HMCL-dev/HMCL.git ../launcher-references/HMCL`
* **分阶段阅读与落盘任务（写入 `docs/research/04_hmcl.md`）**：
  * **Stage 4-A（远古与复合加载器深水区）**：精读 `HMCLCore/.../download/`。彻底拆解 1.7.10 ~ 1.12.2 远古 Forge、现代 Forge/NeoForge `Processors` 字节码修补流水线，以及 **Forge + OptiFine + LiteLoader 复合共存安装**的全部底层注入细节 -> *读完立即落盘*。
  * **Stage 4-B（Yggdrasil 外置登录体系）**：精读 `HMCLCore/.../auth/yggdrasil/`。完整记录 `authlib-injector` 自动更新、皮肤站 API 元数据嗅探、拖拽认证服务器添加及启动期 JVM 参数注入规范 -> *读完立即落盘*。
  * **Stage 4-C（中国玩家复杂系统环境防崩 Hack 与 Terracotta 开源联机协议）**：翻阅 `HMCLCore/.../util/`、平台相关代码及多人联机模块（Terracotta / EasyTier / Scaffolding 协议）。重点挖掘：**Windows 中文/空格/特殊符号用户名路径防崩方案**、**双显卡笔记本通过系统注册表/API 强制为 `javaw.exe` 绑定高性能独显的实现**、物理内存动态评估与 GC 参数生成公式，以及基于开源 `EasyTier` 的联机握手状态机 -> *读完立即落盘，完成第 4 站*。

#### 【第 5 站】PCLHelp (`CC0-1.0`) & PCL2 (`净室思想调研`) —— 汲取崩溃诊断知识库精髓与零门槛交互思想
* **拉取指令**：
  ```bash
  git clone --depth=1 https://github.com/Meloong-Git/PCLHelp.git ../launcher-references/PCLHelp
  git clone --depth=1 https://github.com/Meloong-Git/PCL.git ../launcher-references/PCL
  ```
* **分阶段阅读与落盘任务（写入 `docs/research/05_pcl2.md`，对 `PCL` 主库严格执行 Clean-Room 净室规范，禁止复制代码与正则字面量）**：
  * **Stage 5-A（`[Clean-Room]` 国内镜像并发竞速与防卡死调度思想）**：调研网络与下载调度策略。从架构思想层面拆解官方源与 BMCLAPI 多节点动态测速、慢速连接熔断重试、单文件分片阈值及防封禁限流策略，结合 HMCL/Prism 开源实现设计 MorphCraft 自有调度状态机 -> *读完立即落盘*。
  * **Stage 5-B（以 `CC0-1.0` `PCLHelp` 为核心的崩溃归因知识库与一键修复映射）**：深度精读 `PCLHelp` 公有领域知识库（辅以 HMCL GPLv3 崩溃分析器对照，对 PCL 主库仅做黑盒覆盖率校验）。将新手高频报错场景、中文大白话归因逻辑完整梳理成结构化规则表，并设计升级为 MorphCraft 的**“一键自动执行修复（`FixAction`）”**状态映射 -> *读完立即落盘*。
  * **Stage 5-C（`[Clean-Room]` 零门槛交互与微体验细节）**：从用户体验层面梳理中文输入法游戏内冲突规避、新手引导防呆提示、版本自动分类与环境变量密钥留空机制（`ModSecret` 模式）的交互与工程巧思 -> *读完立即落盘，完成第 5 站*。

---

### 1.4 Pre-Phase 总验收门槛（进入 Phase 0 编码前的唯一通行证）
当且仅当 `01` ~ `05` 五份调研文档全部按切片高质量落盘后，研发人员须编写 **`docs/research/00_SYNTHESIS_PLAN.md`**：
1. 汇总在精读过程中**额外挖出的所有隐藏关键技术与防崩机制**；
2. 明确指出哪些发现需要反向补充进本规范下方的数据库 Schema、Crate 接口或某个具体 Phase 任务中；
3. **提交项目负责人审阅批准后，方可正式启动 Phase 0 写代码。**

---

## 2. 技术栈选型规范

### 2.1 后端（Core Engine）
* **语言与运行时**：Rust (Stable, `edition = "2024"`, Workspace `resolver = "3"`) + `tokio` (多线程异步运行时)
* **桌面框架与自更新**：`Tauri v2` + `tauri-plugin-updater`（强制开启 Ed25519 公钥签名校验，支持国内 GitHub Release 镜像测速拉取与官方回退）
* **前后端强类型通信**：`specta` + `tauri-specta`（自动从 Rust `struct`/`#[tauri::command]` 生成前端 `bindings.ts`，禁止手写松散 JSON 契约；保持默认 `BigIntExportBehavior::Fail` 防裸 `u64`/`i64` 误入 DTO 引发精度截断或与 WebView `JSON.parse` 的 `bigint`/`number` 类型撕裂，`dev_id`/`ino` 锁死在 Rust 内部，跨 IPC 的 `seq`/字节数/毫秒时间戳统一封装为 `SafeJsUint` 导出为 TS `number`）
* **数据库**：`SQLite` + `sqlx`（开启自动 Migration，启用 `WAL` 模式与 `foreign_keys = ON` 提升并发读写性能与引用完整性）
* **网络与下载**：`reqwest` (`rustls-tls`，避免跨平台 OpenSSL 依赖问题) + `tokio::sync::Semaphore` 并发限流
* **压缩与归档**：`zip`、`flate2`、`tar`、`zstd`（流式解压与 `config/` 快照归档，严防 Zip Slip 路径穿越漏洞）
* **哈希校验**：`sha1`、`sha2`、`blake3`（大文件流式分块计算，避免一次性读入内存）
* **开源 P2P 组网内核**：`easytier` (`LGPL-3.0`，纯 Rust 异地组网与 UDP/QUIC 打洞引擎，兼容开源跨启动器联机协议)
* **日志与诊断**：`tracing` + `tracing-appender`（按天滚动落盘，支持一键导出脱敏诊断包）

### 2.2 前端（UI Layer）
* **包管理器**：`pnpm`（启用严格依赖隔离与锁文件校验）
* **核心框架**：React 19 + TypeScript (Strict Mode) + Vite
* **样式与动效**：Tailwind CSS + Framer Motion（或轻量 CSS View Transitions，兼顾低配核显机器流畅度，提供“关闭动效/性能模式”开关）
* **状态管理**：Zustand（全局轻量 UI 状态） + TanStack Query（包装 Tauri IPC 查询与缓存失效）
* **虚拟列表**：`@tanstack/react-virtual`（渲染数千个 Mod 列表、数万行实时彩色游戏日志时必须使用虚拟滚动，禁止直接裸渲染大量 DOM）

---

## 3. 代码仓库目录架构（Cargo Workspace + Monorepo）

```text
MorphCraft/
├── Cargo.toml                    # Rust Workspace 根配置 (edition = "2024", resolver = "3")
├── package.json                  # 前端工程配置 (pnpm)
├── pnpm-workspace.yaml           # pnpm 工作区定义
├── SPECIFICATION.md              # 本开发规范主文档
├── THIRD_PARTY_NOTICES.md        # GPLv3 / MIT / LGPLv3 / CC0 上游代码借鉴与版权声明归档
├── docs/
│   └── research/                 # [Pre-Phase 增量落盘区] 01~05 源码精读笔记与 00 综合方案
├── crates/                       # 【纯 Rust 核心业务层（与 Tauri UI 解耦，便于独立编写单元测试与 CLI）】
│   ├── core-types/               # 全局共享数据结构、错误枚举 (thiserror)、配置模型、AppSecrets 凭据门面
│   ├── core-db/                  # SQLite 连接池、Migrations 脚本、DAO 数据访问层
│   ├── core-net/                 # 多源测速路由、BMCLAPI/MCIM URL 重写器、断点续传下载池
│   ├── core-storage/             # CAS 只读全局资源池、同盘 Hardlink / 跨盘 Copy 降级器、实例秒级快照引擎
│   ├── core-java/                # 本地 Java 扫描器、国内镜像运行时拉取与解压、JVM 参数调优器、独显绑定
│   ├── core-auth/                # Microsoft OAuth2、Yggdrasil (authlib-injector)、离线账号、凭据加密
│   ├── core-installer/           # Vanilla、Forge、NeoForge (含 Processors)、Fabric、Quilt、OptiFine 复合状态机
│   ├── core-modplatform/         # Modrinth / CurseForge / MCIM API 客户端、MC百科中文映射、整合包解析与原地更新
│   ├── core-launcher/            # 实例并发互斥锁、进程拉起、Hooks 执行、实时日志管道、崩溃分析与一键修复引擎
│   └── core-p2p/                 # 基于 EasyTier (LGPLv3) 的 P2P 隧道、开源跨启动器握手与房间环境差分同步 (Phase 6)
├── src-tauri/                    # 【Tauri 壳层：仅负责窗口生命周期、自更新、IPC Command 暴露、Event 节流转发】
│   ├── Cargo.toml
│   ├── build.rs                  # 支持读取本地被忽略的 .env.local 转发编译期密钥环境变量
│   └── src/
│       ├── main.rs
│       ├── commands/             # 按模块拆分的 #[tauri::command] 包装函数
│       └── task_bus.rs           # 异步任务树状态聚合与 50ms (20Hz) 节流推送通道
└── src/                          # 【React + TS 前端视图层】
    ├── bindings.ts               # tauri-specta 自动生成的强类型 API（禁止手动修改）
    ├── stores/                   # Zustand 状态仓库 (任务进度、当前实例、极客模式开关)
    ├── components/               # 通用基础组件
    └── pages/                    # 核心视图 (主页启动台、实例管理、资源商城、联机大厅、设置面板)
```

---

## 4. 核心底层机制详细设计

### 4.1 便携模式（Portable Mode）、`bootstrap.json` 与运行目录规范
启动器初始化采用**“引导配置 -> 数据目录挂载”两阶段机制**：
1. **第一阶段（确定引导根目录）**：检查可执行文件（`.exe` / AppImage）所在目录是否存在 `portable.flag` 文件或已存在的 `launcher_data/` 目录；在 Windows 非 `Program Files` 受保护目录下，默认优先采用便携模式（引导目录为 `./launcher_data/`），否则回退至系统标准应用配置目录（Windows `%APPDATA%/MorphCraft`、macOS `~/Library/Application Support/MorphCraft`、Linux `~/.local/share/morphcraft`）。
2. **第二阶段（读取 `bootstrap.json` 挂载实际数据池）**：在引导目录读取极简原子配置文件 `bootstrap.json`（用于在连接 `db.sqlite` 之前解析自定义大容量磁盘路径 `custom_data_dir`、早期 HTTP/SOCKS5 代理及低配机器禁用 WebView GPU 加速/性能模式开关）。

**标准数据目录结构：**
```text
launcher_data/
├── bootstrap.json                # 早期引导配置（自定义数据目录重定向、早期代理、GPU/动效降级开关）
├── db.sqlite                     # 核心业务数据库（WAL 模式）
├── logs/                         # 启动器自身按天滚动运行日志
├── store/                        # 【全局共享物理池】
│   ├── blobs/                    # 只读内容寻址池：store/blobs/<sha256前2位>/<完整sha256> (存所有 Mod/材质/光影)
│   ├── assets/                   # MC 原版共享 Assets (indexes/ & objects/)
│   ├── libraries/                # MC 与加载器共享 Maven Libraries
│   ├── runtimes/                 # 自动托管的 Java 运行时 (temurin-8, temurin-17, temurin-21...)
│   └── caches/                   # 临时下载分片与元数据 HTTP 缓存
└── instances/                    # 【相互隔离的实例工作区】
    └── <instance_uuid>/
        ├── snapshots/            # 实例历史快照清单 (<id>.json) 与独立 config 压缩归档 (<id>_config.tar.zst)
        └── .minecraft/           # 实际游戏运行 GameDir（或通过 custom_game_dir 指向外部接管目录）
            ├── mods/             # 由 store/blobs 硬链接（跨盘为 Copy）映射而来，启停通过 .jar.disabled 切换
            ├── resourcepacks/    # 由 store/blobs 硬链接映射而来
            ├── shaderpacks/      # 由 store/blobs 硬链接映射而来
            ├── config/           # 独立可写配置文件（严禁入 CAS 硬链接池，由快照压缩归档独立追踪）
            └── saves/            # 玩家存档保护区（含 saves/、screenshots/、journeymap/、xaero/ 等：严禁回滚或升级覆盖）
```

**CAS 硬链接防污染、内核态只读解绑与 Windows 跨盘降级铁律：**
* **只读封存防篡改与 Win32 内核态解绑**：文件校验通过移入 `store/blobs/` 后，必须立即设置底层文件为 **只读属性（`readonly = true`）**，防止奇葩 Mod 或用户直接改写某实例文件导致全局 CAS 池哈希失配。解绑实例硬链接（`unlink_cas_hardlink`）在 Win10 1809+/Win11 NTFS 上**优先调用 Win32 `SetFileInformationByHandle(..., FileDispositionInfoEx, 0x13)`**（`DELETE | POSIX_SEMANTICS | IGNORE_READONLY_ATTRIBUTE`），直接在内核态移除目录项而全程零翻转共享 MFT 只读位；旧版系统或非 NTFS 卷回退至分片锁 + RAII `ReadonlyRestoreGuard`（`Drop` 无条件恢复只读）。若检测到极少数顽劣老旧 Mod 运行期向自身 `.jar` 写入报错，支持将其单文件解耦降级为可写 `copy`。
* **Windows 安全跨盘降级**：在 Windows 调用 `std::fs::hard_link` 遇到跨分区 `ERROR_NOT_SAME_DEVICE (os error 17)` 或单文件超出 NTFS 1023 硬链接上限 `ERROR_TOO_MANY_LINKS (os error 1142)`、或 exFAT/FAT32 `EPERM/EINVAL` 及 `1500ms` 杀软超时时，**默认直接无缝降级为流式物理复制（Copy）**，禁止默认调用需要管理员/开发者模式权限的 `symlink_file`，并在界面温和提示同盘存放更省空间。
* **路径安全边界（`!` 前置硬拦截 vs Junction 跳板）**：NTFS Directory Junction 仅用于消解 `-javaagent:` 含 `=` 切割及旧版 `java.library.path` 非 ASCII 兼容；由于现代 Forge `ModLauncher` / `SecureJarHandler` 调用 `Path.toRealPath()` 会穿透 Junction 还原真实物理路径，**对于真实物理路径含 `!` 的数据目录，以及压缩软件 `%TEMP%\Rar$*` 未解压双击与 OneDrive 云同步重解析点，必须在 Phase 0 `EnvironmentSafetyGuard` 极早期显式拦截并引导迁移**。

### 4.2 国内网络镜像合规调度引擎（`core-net`）与密钥凭据策略（`AppSecrets`）
1. **User-Agent 规范**：所有外部请求必须携带明确标识 `User-Agent: MorphCraft/<Version> (Contact: https://github.com/Morphling0717/MorphCraft)`，严禁伪造其他启动器或浏览器 UA（防止被镜像源封禁）。
2. **多源路由表与动态降级**：
   * **游戏本体 & 加载器**：默认优先调度 `BMCLAPI` (`https://bmclapi2.bangbang93.com`)，并发连接数控制在官方允许的合理范围（通常 16~32 并发，禁止单文件恶意高频切片轰炸）；遇到 `429 / 5xx / 连接超时 / SHA1 校验不匹配` 时，自动无缝回退至 Mojang / Forge / Fabric 官方源重试。
   * **Mod 平台元数据与下载**：默认通过 `MCIM` (`mod.mcimirror.top`) 加速请求 Modrinth / CurseForge 接口并获取中文译名映射；镜像不可达时自动回退至 `api.modrinth.com` / `api.curseforge.com`（若存在 CurseForge API Key）或触发浏览器下载捕获兜底。
   * **Java 运行时下载**：优先对接清华 TUNA / 阿里云等国内开源镜像站的 Adoptium / Azul 发行版直链，海外网络环境自动回退 Adoptium 官方 API。
3. **PCL 同款编译期/运行期双层 API 凭据注入机制（含桌面公开配置安全边界说明）**：
   * 公开 Git 仓库源码（`crates/core-types/src/secrets.rs`）**永远保持零凭据留空状态**，绝不硬编码 Microsoft Azure `Client ID` 或 CurseForge `x-api-key`。
   * **安全边界认知**：编译进公开桌面二进制的标识符可被逆向提取，不属于密码学意义上的服务端机密——Microsoft `Client ID` 本质上是 OAuth 公开客户端标识；CurseForge 官方 API 密钥不应依赖公开二进制保密，因此默认请求全程走免官方 Key 的 **`MCIM` 镜像**（配浏览器下载捕获兜底）是更合规稳妥的主路径。
   * **编译期注入**：CI 发布构建或本地 `.env.local`（被 `.gitignore` 忽略）通过 `MORPHCRAFT_MS_CLIENT_ID` 与 `MORPHCRAFT_CURSEFORGE_API_KEY` 经 `build.rs` + `option_env!` 注入；缺失时不阻断编译。
   * **运行期极客覆盖与免密兜底**：支持玩家或二开编译者在「极客模式 -> API 凭据」填入自有 Client ID / API Key（通过系统 Keyring / 加密凭据保存，不落明文配置与日志，优先级高于编译期默认值）。

### 4.3 数据库核心 Schema（`core-db` v2 终版基准 — 共 17 张表，强制 `WAL` + `foreign_keys = ON` + `BEGIN IMMEDIATE`）

```sql
-- 1. 全局只读 CAS 资源池主表
CREATE TABLE cas_blobs (
    sha256 TEXT PRIMARY KEY,
    sha1 TEXT NOT NULL,
    murmur2_fingerprint INTEGER,          -- 入池流式算出 CurseForge 4字节去空白指纹
    file_size INTEGER NOT NULL,
    resource_type TEXT NOT NULL,          -- 'mod' | 'resourcepack' | 'shader' | 'unknown'
    mod_id TEXT,                          -- 解析自 fabric.mod.json / neoforge.mods.toml / mods.toml / mcmod.info / .class
    mod_name TEXT,
    mod_version TEXT,
    loader_flags TEXT,                    -- JSON array: ["fabric", "neoforge"]
    provided_mod_ids_json TEXT,           -- JiJ / JarJar / provides 内嵌子包 ID 列表
    mixin_configs_json TEXT,              -- 包内 *.mixins.json 索引，支撑 <1ms 崩溃溯源
    max_class_major INTEGER,              -- 最高 .class 字节码主版本 (52/61/65...)，启动前预检 Java
    icon_sha1 TEXT,
    upstream_source TEXT,                 -- 'modrinth' | 'curseforge' | 'local'
    upstream_project_id TEXT,
    upstream_file_id TEXT,
    created_at INTEGER NOT NULL
);

-- 2. 实例快照 CAS 强引用关联表（双原生外键：删快照自动级联释放，未释放则 RESTRICT 防 GC 误删）
CREATE TABLE snapshot_blob_refs (
    snapshot_id TEXT NOT NULL,
    blob_sha256 TEXT NOT NULL,
    PRIMARY KEY (snapshot_id, blob_sha256),
    FOREIGN KEY (snapshot_id) REFERENCES instance_snapshots(id) ON DELETE CASCADE,
    FOREIGN KEY (blob_sha256) REFERENCES cas_blobs(sha256) ON DELETE RESTRICT
);

-- 3. 在途安装任务 CAS 强引用关联表（任务清理自动级联释放，执行期 RESTRICT 防 GC 误删）
CREATE TABLE install_job_blob_refs (
    job_id TEXT NOT NULL,
    blob_sha256 TEXT NOT NULL,
    PRIMARY KEY (job_id, blob_sha256),
    FOREIGN KEY (job_id) REFERENCES install_jobs(id) ON DELETE CASCADE,
    FOREIGN KEY (blob_sha256) REFERENCES cas_blobs(sha256) ON DELETE RESTRICT
);

-- 4. CAS 来源 URI 映射表（URL / 平台虚拟 URI 零流量秒命中本地池）
CREATE TABLE cas_blob_uris (
    uri TEXT PRIMARY KEY,
    blob_sha256 TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    FOREIGN KEY (blob_sha256) REFERENCES cas_blobs(sha256) ON DELETE CASCADE
);

-- 5. 文件系统 Inode 快速验签与损坏包负缓存表（严禁存 ctime；WHERE ino != 0 部分索引防 FAT32/exFAT 退化）
CREATE TABLE fs_file_cache (
    instance_id TEXT NOT NULL,
    relative_path TEXT NOT NULL,
    dev_id INTEGER NOT NULL,
    ino INTEGER NOT NULL,
    file_size INTEGER NOT NULL,
    mtime_ms INTEGER NOT NULL,
    blob_sha256 TEXT,
    detected_ext TEXT,
    parse_error TEXT,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (instance_id, relative_path),
    FOREIGN KEY (instance_id) REFERENCES instances(id) ON DELETE CASCADE
);

-- 6. 游戏实例主表
CREATE TABLE instances (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    mc_version TEXT NOT NULL,
    primary_loader TEXT NOT NULL DEFAULT 'vanilla',
    primary_loader_version TEXT,
    install_stage TEXT NOT NULL DEFAULT 'ready', -- 'ready' | 'installing' | 'updating' | 'corrupted'
    custom_game_dir TEXT,
    icon_path TEXT,
    bound_account_id TEXT REFERENCES accounts(id) ON DELETE SET NULL,
    java_override_path TEXT,
    jvm_memory_mode TEXT NOT NULL DEFAULT 'auto',
    jvm_max_mb INTEGER,
    jvm_gc_preset TEXT NOT NULL DEFAULT 'g1gc_tuned',
    extra_jvm_args TEXT,
    gpu_preference TEXT NOT NULL DEFAULT 'high_performance',
    ime_guard_policy TEXT NOT NULL DEFAULT 'auto',
    pre_load_hook TEXT,
    pre_launch_hook TEXT,
    wrapper_command TEXT,
    post_exit_hook TEXT,
    post_exit_policy TEXT NOT NULL DEFAULT 'always',
    modpack_meta_json TEXT,
    peer_sync_fingerprint TEXT,
    registered_shortcuts_json TEXT,
    last_exit_abnormal INTEGER NOT NULL DEFAULT 0,
    last_played_at INTEGER,
    total_playtime_sec INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);

-- 7. 实例有序组件栈表（支撑 Forge + OptiFine + LiteLoader 复合共存与底层 LWJGL 版本切换）
CREATE TABLE instance_components (
    instance_id TEXT NOT NULL,
    component_uid TEXT NOT NULL,
    component_name TEXT NOT NULL,
    version TEXT NOT NULL,
    priority_order INTEGER NOT NULL,
    important INTEGER NOT NULL DEFAULT 0,
    dependency_only INTEGER NOT NULL DEFAULT 0,
    enabled INTEGER NOT NULL DEFAULT 1,
    custom_patch_json TEXT,
    PRIMARY KEY (instance_id, component_uid),
    FOREIGN KEY (instance_id) REFERENCES instances(id) ON DELETE CASCADE
);

-- 8. 实例内受管 CAS 文件清单（原生 ON DELETE RESTRICT 直接钉住 cas_blobs）
CREATE TABLE instance_files (
    instance_id TEXT NOT NULL,
    relative_path TEXT NOT NULL,
    blob_sha256 TEXT NOT NULL,
    link_mode TEXT NOT NULL DEFAULT 'hardlink', -- 'hardlink' | 'copy'
    enabled INTEGER NOT NULL DEFAULT 1,
    origin TEXT NOT NULL,                       -- 'modpack' | 'user' | 'p2p_sync'
    version_locked INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (instance_id, relative_path),
    FOREIGN KEY (instance_id) REFERENCES instances(id) ON DELETE CASCADE,
    FOREIGN KEY (blob_sha256) REFERENCES cas_blobs(sha256) ON DELETE RESTRICT
);

-- 9. 整合包 Override 原始基准哈希表（支撑 config/kubejs 真·三向无损原地升级）
CREATE TABLE instance_override_baselines (
    instance_id TEXT NOT NULL,
    relative_path TEXT NOT NULL,
    pack_version_id TEXT NOT NULL,
    baseline_sha256 TEXT NOT NULL,
    file_size INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (instance_id, relative_path),
    FOREIGN KEY (instance_id) REFERENCES instances(id) ON DELETE CASCADE
);

-- 10. 实例时间机器快照表
CREATE TABLE instance_snapshots (
    id TEXT PRIMARY KEY,
    instance_id TEXT NOT NULL,
    trigger_reason TEXT NOT NULL,
    manifest_json TEXT NOT NULL,
    config_archive_path TEXT,
    created_at INTEGER NOT NULL,
    FOREIGN KEY (instance_id) REFERENCES instances(id) ON DELETE CASCADE
);

-- 11. 外置登录 Yggdrasil 皮肤站元数据持久化表（支撑 502 离线直启 prefetched 注入）
CREATE TABLE yggdrasil_servers (
    api_root TEXT PRIMARY KEY,
    server_name TEXT NOT NULL,
    raw_metadata_json TEXT NOT NULL,
    non_email_login INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL
);

-- 12. 多账号体系表（独立 UUIDv7 主键；皮肤站外键 ON DELETE RESTRICT 严防误删账号）
CREATE TABLE accounts (
    id TEXT PRIMARY KEY,
    account_type TEXT NOT NULL,                 -- 'microsoft' | 'yggdrasil' | 'offline'
    username TEXT NOT NULL,
    uuid TEXT NOT NULL,
    login_identifier TEXT,
    yggdrasil_api_root TEXT REFERENCES yggdrasil_servers(api_root) ON DELETE RESTRICT,
    skin_cache_path TEXT,
    offline_skin_json TEXT,
    is_default INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);

-- 13. 跨重启持久化运行进程表（防 PID 复用假锁死、追回离线时长与补跑退出钩子）
CREATE TABLE running_processes (
    pid INTEGER NOT NULL,
    os_start_time_sec INTEGER NOT NULL,
    instance_id TEXT NOT NULL REFERENCES instances(id) ON DELETE CASCADE,
    started_at INTEGER NOT NULL,
    last_accounted_at INTEGER NOT NULL,
    latest_log_path TEXT,
    post_exit_hook TEXT,
    PRIMARY KEY (pid, os_start_time_sec)
);

-- 14. 持久化长任务事务表（断电重启状态自愈与回滚）
CREATE TABLE install_jobs (
    id TEXT PRIMARY KEY,
    instance_id TEXT REFERENCES instances(id) ON DELETE CASCADE,
    job_kind TEXT NOT NULL,
    state TEXT NOT NULL,                        -- 'running' | 'canceling' | 'finishing' | 'interrupted' | 'failed'
    rollback_snapshot_id TEXT,
    payload_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

-- 15. 游戏运行期延迟变更队列表（运行期增删启停 Mod 入队，进程退出瞬间自动应用）
CREATE TABLE pending_instance_mutations (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    instance_id TEXT NOT NULL REFERENCES instances(id) ON DELETE CASCADE,
    mutation_json TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

-- 16. 全局业务设置表（挂载 DB 后的常规配置）
CREATE TABLE app_settings (
    key TEXT PRIMARY KEY,
    value_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

-- 17. 本地 Java 静态探测缓存表（零子进程冷启动秒扫）
CREATE TABLE java_runtimes_cache (
    executable_path TEXT PRIMARY KEY,
    file_size INTEGER NOT NULL,
    mtime_ms INTEGER NOT NULL,
    java_version TEXT NOT NULL,
    major_version INTEGER NOT NULL,
    arch TEXT NOT NULL,
    vendor TEXT,
    is_managed INTEGER NOT NULL DEFAULT 0,
    verified_at INTEGER NOT NULL
);
```

### 4.4 异步任务总线协议（`task_bus.rs`）
禁止在下载循环中每收到一个 HTTP chunk 就直接触发前端事件（避免塞爆 WebView IPC 队列导致界面卡死）：
* 所有后台任务注册到全局 `TaskRegistry`，生成唯一 `task_id`，支持树状嵌套子任务（如：`安装整合包 [总进度]` -> `下载 142 个 Mod` / `安装 NeoForge Processors`）。
* 独立后台协程以 **20Hz（每 50ms）** 采样一次活跃任务快照，仅在状态/进度有更新时通过 Tauri `Channel` / 强类型事件批量推送至前端，并绑定 `CancellationToken` 支持用户随时取消任务及清理临时半成品文件。

---

## 5. 分阶段实施与验收路线图（Phased Roadmap）

> **研发纪律**：必须先按第 1 节逐站、逐切片完成 **Pre-Phase** 并产出完整的 `docs/research/` 知识库，经评审批准 `00_SYNTHESIS_PLAN.md` 更新架构细节后，再严格按顺序推进 Phase 0 ~ Phase 6。开发期间遇到具体模块细节，须随时回查 `docs/research/` 下已归档的源码笔记。

### Phase 0：地基工程、IPC 强类型链路与任务总线
* **交付内容**：
  1. 完成 Cargo Workspace (`edition = "2024"`) 与 `pnpm` 前端全目录初始化，配置 `rustfmt`、`clippy`、ESLint 与 GitHub Actions 跨平台编译流水线（Windows x64/ARM64, macOS Universal, Linux x64）。
  2. 打通 `tauri-specta` 自动生成 `bindings.ts`，完成便携模式与 `bootstrap.json` 引导识别器、`AppSecrets` 环境变量/运行期双层密钥门面，以及 `sqlx` SQLite (WAL) 自动建表迁移。
  3. 完成 `TaskRegistry` 50ms 节流推送机制、实例级异步互斥锁（Instance Mutex）与全局错误弹窗/日志落盘系统。
* **DoD（完成定义）**：编译出基础运行程序，点击测试按钮模拟并发 3000 个虚假文件下载子任务，前端平滑渲染总进度条、并发速率与一键取消，CPU 占用平稳且 UI 无卡顿。

### Phase 1：国内极速网络层、Java 全自动托管、自更新底座与原版全版本启动
* **交付内容**：
  1. 实现 `core-net`：BMCLAPI + 官方源自动测速选路、断点续传、流式 SHA1 校验、失败无缝切源重试；集成 `tauri-plugin-updater` 签名校验热更新底座。
  2. 实现 `core-java`：扫描系统已有 Java；按 MC 版本 `javaVersion` 需求（Java 8 / 17 / 21+），缺失时自动从国内镜像拉取便携运行时解压至 `store/runtimes/`；实现自适应 JVM 内存与 GC 参数生成器，以及 Windows 双显卡笔记本强制高性能独显绑定逻辑。
  3. 实现 `core-auth`：离线账号、微软正版 OAuth2（Device Code + 静默刷新 + 支持极客自定义 Client ID）、`authlib-injector`（自动下载并缓存 `authlib-injector.jar`，支持 LittleSkin 等皮肤站拖拽认证链接添加）。
  4. 实现原版 `version.json` 解析（含 OS/Arch Rules 过滤、Natives 提取、中文/特殊字符系统路径兼容处理、1.7.10 ~ 最新版启动参数兼容）。
* **DoD（完成定义）**：在未预装任何 Java 且系统用户名含中文的测试机上，无需代理即可在数分钟内自动配齐 Java 并成功使用独显启动 `1.7.10`、`1.12.2`、`1.20.1`、`1.21.x` 原版游戏，正版与外置皮肤正常显示。

### Phase 2：全模组加载器攻克与复合组件栈组装
* **交付内容**：
  1. 基于 `instance_components` 有序组件栈实现 Fabric & Quilt 元数据拉取与版本 JSON 继承合并。
  2. Forge (1.13+) & NeoForge 现代安装器：完整跑通 `install_profile.json` 解析与后台 Java `Processors` 字节码修补流水线，将修补步骤映射为直观的中文进度提示。
  3. 远古 Forge (1.7.10 ~ 1.12.2) 兼容适配，以及 `Forge + OptiFine (+ LiteLoader)` 一键复合组装支持；引入声明式版本补丁机制处理历史版本特殊兼容参数。
* **DoD（完成定义）**：新建实例界面支持“选 MC 版本 -> 勾选加载器（及可选 OptiFine） -> 一键安装并启动”，涵盖 1.7.10 Forge、1.12.2 Forge+OptiFine、1.20.1 Forge/Fabric、1.21.1 NeoForge/Fabric 均能顺利进入主菜单。

### Phase 3：CAS 全局只读去重资源池与实例“时间机器”（核心壁垒 1）
* **交付内容**：
  1. 实现 `core-storage`：所有导入或下载的 Mod / 材质 / 光影统一只读封存入库 `store/blobs/`，支持畸形后缀嗅探容错，自动提取包内元数据（Mod ID、名称、图标、依赖项）写入 `cas_blobs`。
  2. 实现智能链接分配器：同分区优先建立 **Hardlink（硬链接）**；Windows 跨分区或超硬链接数上限时直接安全降级为物理 Copy 并在界面温和提示；实现未引用孤立 Blob 的一键空间清理（GC 解除只读后清理）。
  3. 实现实例快照引擎（Instance Snapshots）：在实例发生批量变动前自动打快照（含 `instance_files` 清单与独立压缩的 `config/` 归档），支持秒级回滚 `mods/` 与 `config/` 状态（严格排除 `saves/`、小地图数据与截图等玩家数据目录以防丢档）；处理游戏运行期文件锁冲突（运行期变更自动入队或拦截提示）。
  4. 支持玩家往实例窗口直接拖入本地 `.jar` 文件自动入池建链，以及通过原子重命名 `.jar.disabled` 一键启停单个 Mod。
* **DoD（完成定义）**：创建 5 个装有相同 100 个 Mod 的隔离实例，同盘实际新增磁盘占用仅约等于单份文件体积；人为删改核心 Mod 与配置导致崩溃后，点击“回滚至上一快照”可秒级恢复并正常启动，且游戏内存档完好无损。

### Phase 4：四合一中文资源生态与整合包“无损原地升级”（核心壁垒 2）
* **交付内容**：
  1. 接入 Modrinth + CurseForge（默认走 MCIM 免密镜像加速），整合 MC 百科（MCMOD）中文译名与标签库；支持中文关键词直搜英文 Mod，安装时自动递归解析并一键补齐必选前置。
  2. 全格式整合包导入器：支持拖拽或在线一键安装 `.mrpack`、CurseForge `.zip`、MCBBS / HMCL 格式整合包；针对关闭第三方 API 下载权限的 CurseForge 文件，实现“自动唤起内置/系统浏览器下载 + 监听系统 Downloads 目录自动捕获入库”。
  3. **整合包无损原地升级（In-place Update）**：基于 `instance_files.origin` 字段做三向比对——升级时仅替换/清理 `origin = 'modpack'` 的上游变更文件，保留玩家自行添加的 Mod (`origin = 'user'`)、光影、存档及已勾选 `version_locked = 1` 的锁定项（升级前自动触发 Phase 3 快照备份）。
* **DoD（完成定义）**：中文搜“机械动力”直接展示中文标题与前置并一键装齐；给已安装的整合包手动加 3 个辅助 Mod 和 1 个光影，执行整合包跨版本原地升级后，整合包成功升至新版且自加 Mod、光影、存档均完整保留。

### Phase 5：渐进式双模 UI 与“可一键修复”的崩溃诊断引擎（核心壁垒 3）
* **交付内容**：
  1. **渐进式 UI 深度打磨**：默认模式保持清爽直观的启动体验与个性化主题/毛玻璃视觉（含核显低耗性能模式）；开启「极客模式」后解锁：
     * 独立可停靠的**实时彩色日志控制台**（虚拟滚动、按 INFO/WARN/ERROR 过滤、正则搜索、一键脱敏上传 `mclo.gs`）。
     * 单实例 `Pre-launch` / `Wrapper` / `Post-exit` 自定义钩子命令、底层 `instance_components` LWJGL 版本切换、实例绑定专属账号、自定义 API 凭据覆盖、桌面快捷方式与 CLI 静默直连启动（`morphcraft --launch <id> --server <ip>`）。
  2. **Actionable Crash Fixer（可执行修复引擎）**：游戏异常退出（Exit Code != 0）时自动拦截解析 `crash-reports`、`latest.log` 与 `hs_err_pid`，基于自主构建的崩溃特征规则库输出中文归因并映射为**可执行修复动作（`FixAction` Enum）**：
     * `MissingMod { mod_id, version_req }` -> 弹窗提供 **`[一键从镜像补全前置并重启]`**
     * `DuplicateOrConflictMod { files }` -> 弹窗提供 **`[禁用冲突/旧版文件并重试]`**
     * `WrongJavaVersion { required }` -> 弹窗提供 **`[自动切换至托管 Java X 并重启]`**
     * `OutOfMemory` -> 弹窗提供 **`[提升内存分配上限并重启]`**
* **DoD（完成定义）**：人为构造缺前置、重复安装同款不同版本 Mod、错配旧版 Java 三类常见崩溃，无需人工查阅英文堆栈，点击崩溃弹窗上的主修复按钮即可自动完成修复并进入游戏主界面。

### Phase 6：基于开源 `EasyTier` 的零门槛 P2P 联机与房间环境差分秒同步
* **交付内容**：
  1. 集成纯 Rust 开源组网引擎 **`EasyTier` (`LGPL-3.0`)**（支持社区开源公共节点自动测速与用户自定义自建 `easytier-core` 节点，零闭源后端依赖，并兼容开源跨启动器联机握手协议），房主开启局域网游戏后一键创建房间并生成短口令。
  2. 访客输入口令后通过虚拟隧道安全获取房主实例环境 Manifest：本地 CAS 池已有的 Mod 直接硬链接复用；公网可查的开源 Mod 走国内高速镜像并发补齐；房主自定义的魔改 `config/` 或脚本通过 P2P 加密通道增量同步（严格执行目录沙箱与扩展名白名单校验，禁止向游戏目录外写入可执行文件）。
  3. 环境对齐后自动拉起访客端游戏并直连本地映射端口进服。
* **DoD（完成定义）**：两台位于不同家庭宽带下的设备，房主使用含自改配置的整合包建房，好友仅凭房间口令即可全自动对齐环境并成功进服联机。

---

## 6. 安全与质量红线（Code Review 必查项）
1. **路径穿越防护（Zip Slip）**：解压任何整合包、资源包或接收 P2P 同步文件时，必须对条目路径做规范化校验（Canonicalization / Component Whitelist），严禁 `../` 或绝对路径越权写入实例沙箱目录之外。
2. **敏感凭据脱敏、仓库无密钥红线与启动 Token 隐藏**：源码仓库严禁提交任何明文 API Key / OAuth Client ID；微软 OAuth Refresh Token 与外置登录令牌严禁明文写入日志；Java 9+ 启动时仅将纯 ASCII 的 `--accessToken <jwt>` 写入仅当前用户 ACL 可读的临时 `@argfile`（绝不向 `@argfile` 写入含 `\`/`#`/中文的路径参数），待游戏输出首行日志或进程退出后立即物理擦除；上传日志至 `mclo.gs` 或导出诊断包前，必须自动双层脱敏擦除 `--accessToken`、系统用户名路径（含 8.3 短路径与 URL 编码变体）与 IP 等隐私字段。
3. **CAS 只读防污染与跨分区链接容错**：`store/blobs/` 内的实体文件必须保持只读属性；Win10 1809+/Win11 解绑实例硬链接优先调用 `FileDispositionInfoEx (0x13)` 零翻转只读位删除，旧系统走分片锁 + RAII 守卫；在 Windows 调用 `std::fs::hard_link` 遇 `ERROR_NOT_SAME_DEVICE (17)` / `ERROR_TOO_MANY_LINKS (1142)` / `EPERM` 时无缝降级为物理 Copy，不得默认调用需要特权的 Windows Symlink。
4. **配置文件原子写入与 53 位 IPC 安全整数**：所有关键 JSON 配置（`bootstrap.json`、快照清单等）落盘均须采用“写入 `.tmp` 临时文件 -> `sync_all()` 刷盘 -> `rename` 原子替换（含 Windows AV 瞬时锁指数退避）”策略；`tauri-specta` 强制保持 `BigIntExportBehavior::Fail`，跨 IPC 数值使用 `SafeJsUint` 与 WebView `JSON.parse` 保持 100% 运行时类型一致。
