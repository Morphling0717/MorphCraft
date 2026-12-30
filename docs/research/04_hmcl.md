# 第 4 站：HMCL (`HMCL-dev/HMCL`) 底层源码深度精读笔记

* **上游仓库**：`https://github.com/HMCL-dev/HMCL`（本地隔离路径：`d:\launcher-references\HMCL`）
* **精读基准 Commit Hash**：`3d690064adae4a08cc3ab4131531eb19d71fc857`（`2026-12-24 21:35:16 +0800`）
* **核心技术栈**：Java 17+ / JavaFX（`HMCLCore/` 纯核心引擎 + `HMCL/` 桌面视图与国内镜像策略层 + `minecraft/libraries/` 面向 Java 8 编译的进程内微型引导桥接库）
* **上游开源协议与版权归属核查**：
  * 依据根目录 `LICENSE:L1-L684` 及各源码文件头部 SPDX 声明，HMCL 全库采用 **`GPL-3.0-or-later WITH AdditionRef-HMCL`**（版权归属 `Copyright (C) 2013-2026 huangyuhui, Glavo and The HMCL Authors`）。
  * 其中 `AdditionRef-HMCL`（`LICENSE:L676-L684`）为严格遵循 GPLv3 第 7(b) 与第 7(c) 条款的标准附加声明：
    1. 修改版分发时须以合理方式修改软件名称或版本号以区别于原版 HMCL（GPLv3 Section 7(c)）；
    2. 不得移除软件界面中展示的原作者版权声明（GPLv3 Section 7(b)）。
  * **MorphCraft 许可证兼容性策略**：
    * MorphCraft 主规范（`SPECIFICATION.md` 第 0 节）采用 **`GPL-3.0-or-later`**，且拥有完全独立的品牌标识（`MorphCraft` / `org.morphcraft.launcher`），与 HMCL 协议 **100% 原生同构兼容**！
    * HMCL 中历经十余年中国玩家复杂环境锤炼的加载器安装状态机、OptiFine 静默解包与复合加载组装算法、`HMCLTransformerDiscoveryService` 微型桥接器（可直接保留包名或重编译内置）、`BootstrapLauncher` 路径清洗逻辑以及 BMCLAPI / MCIM / 国内 Maven 镜像重写白名单，均可 **100% 合规移植并改良为 Rust 实现**，同时在对应源码文件头部、`THIRD_PARTY_NOTICES.md` 及软件「关于 -> 开源致谢」面板中完整保留 `The HMCL Authors (huangyuhui, Glavo, et al.)` 的版权声明与 GPLv3 引用。

---

## Stage 4-A：远古/现代 Forge & NeoForge 安装器、OptiFine 字节码提取与复合加载器共存组装引擎

### 0. HMCL 2026 现代架构演进映射与核心模块拓扑全景

在精读 `3d690064adae4a08cc3ab4131531eb19d71fc857`（2026 年最新主干）源码时，我们首先注意到一个极其关键的上游架构重构演进（不可凭旧版 HMCL 3.5.x 印象套用类名）：

1. **原 `MaintainTask.java` 的职责解耦与纯函数化升级**：
   旧版 HMCL 在安装与启动时通过有状态的 `MaintainTask` 原地篡改 `version.json`，极易造成“归一化结果被永久烤死在磁盘 JSON 中导致无法干净卸载单个组件”（见单元测试 `DefaultGameInstanceTest.java:L150-L169 -> testSavePreservesManifestPatchStructure`）。2026 版 HMCL 将其彻底重构为**不可变三阶流水线**：
   * **存储态折叠层**：`GameInstanceManifest.reconstructByPatches()`（`GameInstanceManifest.java:L745-L765`）与 `DefaultGameRepositorySnapshot.resolve()`（`DefaultGameRepositorySnapshot.java:L211-L267`），按 `GameInstancePatch.priority` 升序无损折叠组件栈；
   * **启动前无文件系统依赖的纯函数修复层**：**`LaunchManifestNormalizer.repairForLaunch(GameInstanceManifest)`**（`LaunchManifestNormalizer.java:L36-L455`），统一接管库版本去重、跨时代 Maven 坐标淘汰（`OSHI` / `LWJGL 2->3` / `JNA` / `ICU4J` / `ASM`）、`LaunchWrapper` `--tweakClass` 铁序重排、`ModLauncher` OptiFine 服务发现注入及新版 `BootstrapLauncher` `ignoreList` 修复；
   * **启动期路径敏感修复层**：**`DefaultLauncher.getClasspath()`**（`DefaultLauncher.java:L816-L852`）与 **`DefaultLauncher.rewriteUnsafeBootstrapLauncherIgnoreList()`**（`DefaultLauncher.java:L589-L673`），在最终拼装进程命令行时执行 OptiFine `-installer.jar` 动态替换与旧版 `BootstrapLauncher (< 0.1.17)` 子串匹配路径重写。
2. **原 `BMCLAPIDownloadProvider` / `BalancedDownloadProvider` / `AutoDownloadProvider` 的统一演进**：
   旧版多套分散的 Provider 类已被 Glavo 统一收敛为 **`HMCLDownloadProvider`**（`HMCL/src/main/java/org/jackhuang/hmcl/download/HMCLDownloadProvider.java:L28-L328`） + **`DownloadProvider`**（`HMCLCore/.../DownloadProvider.java`） + **`DownloadCandidates`**（有序候选 URL 链） + **`FetchTask`**（带虚拟线程并发信号量、`x-bmclapi-hash` 秒级缓存短路与 `If-Range` 校验续传的执行器）。
3. **草稿事务型实例构建（`DefaultGameRepositoryDraft`）**：
   `DefaultGameBuilder`（`DefaultGameBuilder.java:L31-L232`）与 `DefaultDependencyManager.updateInstanceAsync()`（`DefaultDependencyManager.java:L166-L198`）引入了独占仓库草稿锁（`Draft`）：所有组件 Patch 与主客户端 JAR 在内存中完成组装下载后一次性 `draft.commit()` 原子发布；中途任何步骤抛错或用户取消自动触发 `draft.abort()` 回滚，绝不向实例树暴露半成品 `version.json`。

```text
HMCL (Commit 3d690064adae4a08cc3ab4131531eb19d71fc857)
├── HMCL/src/main/java/org/jackhuang/hmcl/
│   ├── download/HMCLDownloadProvider.java          # 地区感知 (CN) 多源路由、BMCLAPI/腾讯云 Maven/MCIM 规则表与例外控制
│   ├── setting/DownloadProviders.java              # 默认 BMCLAPI 根地址与并发线程同步器
│   ├── game/LauncherHelper.java                    # 启动总管线：Java 约束校验、已知 Forge+OptiFine/LiteLoader 冲突预警、签名清理
│   ├── ui/InstallerItem.java                       # 12 类组件双向互斥状态机矩阵 (InstallerItemGroup)
│   └── util/NativePatcher.java                     # ARM64/LoongArch64/RISC-V LWJGL 原生库替换与 Sodium issue2561 补丁
├── HMCLCore/src/main/java/org/jackhuang/hmcl/
│   ├── download/
│   │   ├── DefaultDependencyManager.java           # 在线/离线本地安装包嗅探分发 (Cleanroom -> NeoForge -> Forge -> OptiFine) & OptiFine 缺包自愈
│   │   ├── DefaultGameBuilder.java                 # 基于独占 Draft 事务的多组件串行组装提交器
│   │   ├── forge/                                  # ForgeInstallTask (spec vs install 双格式嗅探)、ForgeOldInstallTask、ForgeNewInstallTask
│   │   ├── neoforge/                               # NeoForgeInstallTask (1.20.1 RSA 签名识别 vs 1.20.2+/26.x)、NeoForgeOldInstallTask
│   │   ├── cleanroom/                              # CleanroomInstallTask (1.12.2 Java 21 现代分支，复用 ForgeNewInstallTask)
│   │   ├── optifine/                               # OptiFineInstallTask (ASM 无版本检查读 Config.class、optifine.Patcher 静默修补、剥离 mods.toml)
│   │   ├── liteloader/                             # LiteLoaderInstallTask & 离线内置 /assets/liteloader/versions.json
│   │   ├── fabric/ & quilt/ & legacyfabric/        # Meta JSON 转换与按 Maven Group 分流镜像/官方仓库
│   │   └── game/                                   # GameLibrariesTask (含 1.5.2 fmllibs 6 件套与内嵌桥接 Jar 释放)、LibraryDownloadTask、GameVerificationFixTask
│   ├── game/
│   │   ├── GameInstanceManifest.java               # 实例清单模型与 reconstructByPatches()
│   │   ├── GameInstancePatch.java                  # 优先级分层 (MC=0, OptiFine=10000, Loader=30000, LiteLoader=60000)
│   │   ├── DefaultGameRepositorySnapshot.java      # inheritsFrom 循环引用防御与按 priority 升序折叠引擎
│   │   ├── LaunchManifestNormalizer.java           # 【原 MaintainTask 核心】库去重、坐标迁移淘汰、Tweaker 重排、ModLauncher/BootstrapLauncher 修复
│   │   ├── GameInstanceLibraryBuilder.java         # minecraftArguments 与 structured arguments 双模式 --tweakClass 原地替换/前置插入器
│   │   └── Library.java                            # 含远古 Forge 包内 checksums.sha1 逐条目哈希校验与 TLauncher 畸形字段兼容
│   ├── launch/DefaultLauncher.java                 # OptiFine 运行期 -installer.jar 末位替换、launchwrapper-of 剔除、BootstrapLauncher <0.1.17 路径重写
│   ├── task/FetchTask.java & FileDownloadTask.java # x-bmclapi-hash 零流量缓存命中、动态 SHA-1 校验升级、非压缩流 If-Range 续传
│   └── util/ZlibUtils.java & ASMUtils.java         # zlib-ng 非标压缩探测向量与反射绕过 ASM ClassReader 版本上限检查
└── minecraft/libraries/
    └── HMCLTransformerDiscoveryService/            # 29 行 Java 8 桥接器：突破 ModLauncher 1.13~1.16.5 仅扫描 mods/ 的限制，直通 libraries/ 加载 OptiFine
```

---

### 1. 全世代 Forge (1.5.2 ~ 1.21+) / NeoForge (1.20.1 ~ 26.x+) / Cleanroom 分界识别与 `Processors` 修补状态机

#### 1.1 跨世代 `install_profile.json` 结构嗅探与 `1.12.2-14.23.5.2851+` 分界判定矩阵

* **上游源码定位**：
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/download/forge/ForgeInstallTask.java:L74-L187` -> `ForgeInstallTask::execute`, `ForgeInstallTask::detectForgeInstallerType`, `ForgeInstallTask::install`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/download/neoforge/NeoForgeInstallTask.java:L81-L135` -> `NeoForgeInstallTask::install`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/download/neoforge/NeoForgeRemoteVersion.java:L52-L132` -> `NeoForgeRemoteVersion::fetchAsync`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/download/cleanroom/CleanroomInstallTask.java:L125-L154` -> `CleanroomInstallTask::install`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/download/DefaultDependencyManager.java:L414-L457` -> `DefaultDependencyManager::installComponentLocalAsync`

* **核心机制拆解**：
  1. **绝不按 MC 版本号硬切新旧 Forge 安装器——基于 `install_profile.json` 顶层 Schema 特征键精准分流**：
     很多初级启动器错误地用 `mcVersion >= 1.13` 区分新旧 Forge，结果在 **`1.12.2-14.23.5.2851` 及之后版本（如当前主流的 `2859` / `2860`）** 直接崩溃——因为 Forge 官方在 `1.12.2` 晚期回迁了新安装器打包工具，将 `1.12.2` 的 `install_profile.json` 从旧版 `{ "install": {...}, "versionInfo": {...} }` 改成了新版 `{ "spec": 0, "version": "...", "json": "/version.json", "processors": [...] }`！
     HMCL 在 `ForgeInstallTask.detectForgeInstallerType()`（`ForgeInstallTask.java:L101-L120`）中打开 Installer ZIP 只读文件系统，将 `install_profile.json` 反序列化为原始 `Map<?, ?>` 进行 Schema 嗅探：
     * **命中 `installProfile.containsKey("spec")` -> 路由至现代 `ForgeNewInstallTask`**：反序列化为 `ForgeNewInstallProfile`，校验 `profile.getMinecraft()` 与目标实例 MC 版本一致，并前置调度 `GameDownloadTask` 确保共享缓存中已备妥干净的原版 `minecraft.jar` 传入构造函数（即便如 `1.12.2-14.23.5.2860` 的 `processors` 列表为空，也能正确提取包内 `/version.json` 与 `maven/` 目录下的 `forge-...-universal.jar`！）。
     * **命中 `installProfile.containsKey("install") && installProfile.containsKey("versionInfo")` -> 路由至远古 `ForgeOldInstallTask`**：反序列化为 `ForgeInstallProfile`，校验 `profile.install().getMinecraft()`，无需原版 `minecraft.jar` 即可直接解包内置 Universal JAR 与 `versionInfo`。
     * **两者皆不满足 -> 抛出 `IOException`**（供离线本地安装器嗅探链继续向下尝试）。

  2. **NeoForge 双世代安装包嗅探与离线安装包四级责任链**：
     当玩家拖入本地 `.jar` 安装包时，`DefaultDependencyManager.installComponentLocalAsync()`（`L424-L450`）严格按 **`CleanroomInstallTask` -> `NeoForgeInstallTask` -> `ForgeInstallTask` -> `OptiFineInstallTask`** 顺序尝试识别（**顺序绝不可颠倒**：因为早期 NeoForge 和 Cleanroom 的 `install_profile.json` 都包含 `"spec"` 键，若 `ForgeInstallTask` 排在前面会把它们误判为普通 Forge！）：
     * **第一层 Cleanroom 识别（`CleanroomInstallTask.java:L133`）**：检查 `"cleanroom".equals(installProfile.get("profile"))`，同时检查当前实例不含 Forge（否则抛 `CLEANROOM_NOT_COMPATIBLE_WITH_FORGE`），内部直接复用 `ForgeNewInstallTask` 执行修补后将返回 Patch 的 `id` 覆写为 `"cleanroom"`。
     * **第二层 NeoForge 双世代识别（`NeoForgeInstallTask.java:L90-L121`）**：
       * **1.20.1 初代分叉期 NeoForge（`net.neoforged:forge:1.20.1-47.1.x`）**：当时 NeoForge 刚从 Forge 分叉，`install_profile.json` 中的 `"profile"` 字段**依然写着 `"forge"`**！HMCL 通过复合条件 `"forge".equals(installProfile.get("profile")) && (Files.exists(fs.getPath("META-INF/NEOFORGE.RSA")) || installProfileText.contains("neoforge"))` 精准将其从正统 Forge 中剥离，调用 `ForgeNewInstallTask` 后将产物 Patch ID 改写为 `"neoforge"` 并清洗版本号前缀。
       * **1.20.2+ 现代独立期 NeoForge（`net.neoforged:neoforge:20.2.x+` 及 `26.x+`）**：检查 `"neoforge".equals(installProfile.get("profile")) || "NeoForge".equals(installProfile.get("profile"))`（兼容大小写！），委派给 `NeoForgeOldInstallTask`（注：该类名虽带 `Old`，实为处理现代独立 `neoforge` profile 的处理器执行类）。

```mermaid
flowchart TD
    A["输入本地或下载的 Installer.jar"] --> B{"存在 install_profile.json?"}
    B -- "否" --> OF["OptiFineInstallTask.readInstallerVersion()<br/>嗅探 Config.class 字节码常量池"]
    B -- "是" --> C{"profile == 'cleanroom'?"}
    C -- "是" --> CR["CleanroomInstallTask<br/>复用 ForgeNewInstallTask -> Patch('cleanroom')"]
    C -- "否" --> D{"profile == 'forge' 且<br/>含 META-INF/NEOFORGE.RSA 或 'neoforge'?"}
    D -- "是 (1.20.1 初代 NeoForge)" --> NF1["ForgeNewInstallTask<br/>重写为 Patch('neoforge')"]
    D -- "否" --> E{"profile == 'neoforge' 或 'NeoForge'?"}
    E -- "是 (1.20.2+ / 26.x NeoForge)" --> NF2["NeoForgeOldInstallTask<br/>执行 Processors -> Patch('neoforge')"]
    E -- "否" --> F{"包含顶层键 'spec'?"}
    F -- "是 (Forge 1.12.2-2851+ 及 1.13+)" --> FN["ForgeNewInstallTask<br/>提取 maven/ + 执行 Processors -> Patch('forge')"]
    F -- "否, 含 'install' + 'versionInfo'" --> FO["ForgeOldInstallTask (1.5.2 ~ 1.12.2-2847)<br/>提取 universal Jar + versionInfo -> Patch('forge')"]
```

* **魔鬼细节 / 隐藏防崩点**：
  1. **NeoForge 三代版本号反推 MC 版本算法——前瞻适配 Mojang 2026+ `26.x` 日历版本号（`NeoForgeRemoteVersion.java:L79-L114`）**：
     官方 NeoForge Maven API（`/api/maven/versions/releases/net/neoforged/neoforge`）只返回扁平版本号字符串数组，不带 `mcversion` 字段！HMCL 针对全部三代编码规则做了严密拆解：
     * **`majorVersion == 0`（愚人节快照版，如 `0.24w14potato.x`）**：取第一与第二个点号之间的子串作为快照 MC 版本；
     * **`1 <= majorVersion < 26`（`1.20.2` ~ `1.21.x`，如 `20.4.237`、`21.0.167`、`21.1.72`）**：若次版本号 `minor == 0` 则拼为 `"1." + major`（即 `21.0.x -> 1.21`），否则拼为 `"1." + major + "." + minor`（即 `21.1.x -> 1.21.1`）；
     * **`majorVersion >= 26`（Mojang 2026 年起启用的 `26.1`、`26.1.2`、`26.2+snapshot-2` 新日历版本体系！）**：**不再拼接 `"1."` 前缀**！直接取前两段（第三段为 `0` 时，如 `26.1.0.x -> 26.1`）或前三段（如 `26.1.2.x -> 26.1.2`），并将 `+` 号后面的快照后缀转为 `-`（如 `26.2.0.1+snapshot-2 -> 26.2-snapshot-2`）！若启动器死板硬拼 `"1." + major`，在 MC `26.1+` 上将彻底瘫痪！
  2. **Cleanroom `0.7-alpha+` 许可证争议熔断过滤（`CleanroomRemoteVersion.java:L30, L47-L51`）**：
     HMCL 显式拦截并跳过了 `VersionNumber >= 0.7-alpha` 的 Cleanroom 版本（注释注明其自 `0.7-alpha` 起更换了存在合规争议的许可证），这对同样坚守 `GPL-3.0-or-later` 合规红线的 MorphCraft 具有直接预警价值。

* **MorphCraft 吸纳落位方案**：
  * **合规移植落位**：在 `GPL-3.0-or-later` 下直接移植上述 Schema 嗅探与三代版本号解码规则至 `crates/core-installer/src/detector.rs` 与 `crates/core-installer/src/neoforge.rs`（登记 `THIRD_PARTY_NOTICES.md`：`ForgeInstallTask.java`、`NeoForgeInstallTask.java`、`NeoForgeRemoteVersion.java`）。
  * **Rust 强类型建模建议**：使用 `serde_json::Value` 预检顶层字段分发至 `enum ForgeProfileSchema { LegacyV1(LegacyInstallProfile), ModernSpec(ModernInstallProfile) }`，禁止通过 `mc_version` 字符串比较猜测安装器格式。

---

#### 1.2 现代 `ForgeNewInstallTask` `Processors` 状态机、`DOWNLOAD_MOJMAPS` 交叉印证与 `zlib-ng` 动态产包防崩

* **上游源码定位**：
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/download/forge/ForgeNewInstallTask.java:L52-L442` -> `ProcessorTask::execute`, `replaceTokens`, `parseLiteral`, `parseOptions`, `patchDownloadMojangMappingsTask`, `ForgeNewInstallTask::execute`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/download/forge/ForgeNewInstallProfile.java:L16-L202` -> `ForgeNewInstallProfile`, `Processor`, `Datum`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/util/ZlibUtils.java:L21-L62` -> `ZlibUtils.IS_ZLIB_COMPATIBLE`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/game/Artifact.java:L59-L75` -> `Artifact::fromDescriptor`

* **核心机制拆解**：
  1. **五步预处理与缓存物理隔离（`ForgeNewInstallTask.java:L376-L430`）**：
     * **Step 1 解包内嵌 `maven/` 构件（`L381-L396`）**：遍历 `profile.getLibraries()` 及顶层可选的 `profile.getPath()`（如早期 1.13+ 内置主构件），若 `installer.jar!/maven/<artifact_path>` 存在，先直接提取至本地 `libraries/` 目录。因为诸如 `forge-<ver>-universal.jar` 或未发布至公网的 `clientdata` 仅存在于安装包内，无远端 URL。
     * **Step 2 补齐 Processor 依赖库（`L401`）**：执行 `GameLibrariesTask(..., profile.getLibraries())` 并发拉取 `installertools`、`binarypatcher`、`AutoRenamingTool`、`SpecialSource`、`jarsplitter` 等处理器运行期依赖。
     * **Step 3 原版客户端 JAR 临时沙箱隔离（`L403-L407`）**：创建独立临时目录 `forge_installer_<rand>`，将共享缓存中的原版 `minecraftJar` **物理复制一份到 `tempDir/minecraft.jar`**（源码铁律注释：`// External processors must not receive the shared cache path.`），严防外部 Java 处理器锁死或原地污染全局共享缓存中的原版 JAR！
     * **Step 4 解析 `data` 字典与四态字面量语法（`parseLiteral` & `replaceTokens`, `L226-L315, L411-L423`）**：
       先过滤仅提取 `Datum.getClient()`，再按四分支规则求值：
       1. `{VAR}`（整体花括号包围）：直接查变量表 `var.get("VAR")`（若变量不存在返回 `null` 触发配置异常）；
       2. `'literal'`（整体单引号包围）：剥离首尾单引号返回纯字符串（如 `outputs` 中普遍带单引号的预期 SHA-1 `"'a1b2c3...'"`）；
       3. `[group:artifact:version[:classifier][@ext]]`（整体方括号包围）：调用 `Artifact.fromDescriptor()`（自动把非标 `\` 替换为 `/` 并默认 `ext = "jar"`）映射为 `<libraries_dir>/<maven_path>` 本地绝对路径；
       4. 其他字符串（含内嵌 `{VAR}` / `'quote'` / `\x` 转义符，或安装包内相对路径如 `/data/client.lzma`）：在 `data` 初始化阶段将安装包内对应条目解压至 `tempDir` 下的临时文件并记录其绝对路径；在 `args` 解析阶段调用状态机 `replaceTokens()` 逐字符展开内嵌 `{KEY}`、剥离内嵌 `'...'` 并处理 `\` 转义字符。
     * **Step 5 注入 6 大系统内置宏变量（`L425-L430`）**：
       `SIDE = "client"`、`MINECRAFT_JAR = isolatedMinecraftJar`、`MINECRAFT_VERSION = profile.getMinecraft()`、`ROOT = gameRepository.getBaseDirectory()`、`INSTALLER = installer.toAbsolutePath()`（注意：现代 `BUNDLER_EXTRACT` 等任务强依赖 `{INSTALLER}` 变量！）、`LIBRARY_DIR = librariesDirectory`。

  2. **`DOWNLOAD_MOJMAPS` 镜像劫持机制——与第 2 站 XMCL Bug 的深度交叉印证（`ForgeNewInstallTask.java:L320-L375`）**：
     * **HMCL 的实现逻辑**：`createProcessorTask` 在启动外部 JVM 前先调用 `patchDownloadMojangMappingsTask(processor, vars)`。用 `parseOptions` 将 `processor.getArgs()` 解析为 `--key value` 字典；当且仅当 `--task == "DOWNLOAD_MOJMAPS"` 且 `--side == "client"` 且 `--version`、`--output` 均非空时，**直接跳过启动 Java 子进程**，改用启动器自身的 `GameInstanceJsonDownloadTask` + `FileDownloadTask`（自动走 `HMCLDownloadProvider` 的 BMCLAPI `piston-data.mojang.com -> bmclRoot` 镜像加速 + 官方源回退 + `SHA-1` 强校验 + 本地 `CacheRepository` 缓存），将 `version.json` 中的 `downloads.client_mappings` **直接落盘到 `Path.of(output)`**！
     * **与 XMCL (`02_xmcl.md` 3.3 节) 交叉印证真相揭秘**：
       我们在第 2 站精读 XMCL `InstallCoordinator.ts:L1136-L1168` 时曾抓出一个致命死代码 Bug：XMCL 拦截 `DOWNLOAD_MOJMAPS` 后执行了 `output.replace('.tsrg', '.original.tsrg')`，把 ProGuard 映射下到了 `.original.tsrg` 却漏调转换函数，导致下游 `MERGE_MAPPING` 找不到 `output` 崩溃。
       **为什么 HMCL 不区分 `.txt` / `.tsrg` 也不检查 `--sanitize`，直接把 Mojang 原生 ProGuard 格式的 `client_mappings` 写到 `Path.of(output)` 却能跑通 1.17 ~ 1.21 几乎所有版本？**
       1. 因为 `DOWNLOAD_MOJMAPS` 在 `install_profile.json` 中没有预设 `outputs` SHA-1 校验值；
       2. 下游消费 `{MOJMAPS}` 的 `InstallerTools` (`MERGE_MAPPING`) 与 `AutoRenamingTool` 底层均调用 Forge `SrgUtils` 的 **`IMappingFile.load(InputStream)`**——该方法**不看文件扩展名，而是嗅探首行内容自动识别格式**（首行 `#` 或 `class -> obf:` 自动走 ProGuard 解析器，首行 `tsrg2` 走 TSRG2 解析器）！因此把 ProGuard 内容直接写入 `...-mappings.tsrg` 或 `...-mappings.txt`，`IMappingFile.load()` 都能原生无损解析！
       3. **但 HMCL 此处仍隐藏一个极端边界隐患（MorphCraft 可超越两者的终极融合点）**：HMCL 的 `parseOptions` 没有排除带 `--sanitize` 标志的任务（Forge `1.20.2+` / `InstallerTools 1.4+` 引入 `--sanitize` 用于清洗部分快照/新版映射中的合成类与非法签名参数）。虽然绝大多数正式版靠 `SrgUtils` 直读原始 ProGuard 没问题，但若未来某个快照的下游工具强依赖 `--sanitize` 清洗后的 TSRG2 结构，盲目直写原始文件可能引入细微差异；且 `NeoForgeOldInstallTask` 与 `ForgeNewInstallTask` 之间存在高达 95% 的复制粘贴重复代码（导致后文发现的 `ZlibUtils` 修复漏同步到了 `NeoForgeOldInstallTask`！）。

* **魔鬼细节 / 隐藏防崩点**：
  1. **惊艳全场的 Linux / 定制 JDK `zlib-ng` 动态产包 SHA-1 失配防崩机制（`ZlibUtils.java:L32-L60` & `ForgeNewInstallTask.java:L163-L179`）**：
     * **真实灾难场景**：在 Fedora 40+、Arch Linux、Gentoo、NixOS、Alpine 等现代 Linux 发行版，或部分采用 `--with-zlib=system` 编译链接了高性能 **`zlib-ng`** 替代传统 Mark Adler 参考版 `zlib` 的 OpenJDK 中，`java.util.zip.Deflater` 压缩完全相同字节流生成的合法 DEFLATE 比特流与标准 `zlib` **并非逐字节一致**！而 Forge / NeoForge 的 `binarypatcher` / `jarsplitter` 在用户机器上动态压缩生成 `forge-client.jar` / `srg.jar` 后，启动器若死板校验 `install_profile.json` 中用标准 `zlib` 预计算的 `outputs` SHA-1，**会 100% 报 `ChecksumMismatchException` 删包报错，导致这些系统的玩家永远装不上任何现代 Forge/NeoForge**！
     * **HMCL 的 11 字节基准测试向量探测法**：`ZlibUtils` 在静态代码块中用 `new Deflater()` 默认级别压缩 5 字节全零数组 `new byte[5]`，比对输出是否严格等于标准 `zlib` 的 11 字节黄金向量 `[120, -100, 99, 96, 0, 2, 0, 0, 5, 0, 1]`（十六进制 `78 9C 63 60 00 02 00 00 05 00 01`）。若不相等则标记 `IS_ZLIB_COMPATIBLE = false`；当 `ProcessorTask` 事后校验 `.jar` 产物发生 SHA-1 不匹配且 `!IS_ZLIB_COMPATIBLE` 时，自动降级为 `ZIP_INTEGRITY_CHECK_HANDLER`（只读挂载 ZIP 文件系统验证归档结构完整性），校验通过即放行！
     * **顺手抓出 HMCL 上游两处隐藏瑕疵**：
       1. `ZlibUtils` 检测的是**启动器自身所跑 JVM** 的 `Deflater`，而 MorphCraft 是原生 Rust 启动器（即使 HMCL 也可能在 `ProcessorTask` 中将来改调目标实例的独立 Java），真正决定产包压缩比特流的是**执行 Processor 的目标 Java 运行时**！
       2. HMCL 在 `ForgeNewInstallTask.java:L164` 加上了 `!ZlibUtils.IS_ZLIB_COMPATIBLE` 豁免，却**忘了同步复制到孪生类 `NeoForgeOldInstallTask.java:L161`**，导致 `zlib-ng` 系统上装 Forge 正常、装 1.20.2+ NeoForge 依然会炸 SHA-1！

* **MorphCraft 吸纳落位方案**：
  * **统一单引擎消灭重复代码（落位 `crates/core-installer/src/processors/`）**：Forge (`spec`)、NeoForge（1.20.1 与 1.20.2+/26.x）及 Cleanroom 共用**同一套** Rust `ProcessorPipeline`，绝不拆分两份复制粘贴代码。
  * **三强合璧的终极 Processor 执行器**：
    1. **单 JVM 批处理加速**：结合第 2 站 XMCL 的 55 行 `MultiJarLauncher.java`（单进程 `URLClassLoader` 隔离 + `close()` 释放 Windows 文件锁，失败自动回退逐进程执行），并在 `MultiJarLauncher` 启动首行对**目标托管 JVM** 执行 HMCL 同款 `new byte[5]` -> `78 9C 63 60 00 02 00 00 05 00 01` 探针，向标准输出回传 `ZLIB_COMPAT=true|false`！若目标 JVM 为 `zlib-ng`，对 SHA-1 失配的 `.jar` 产物不仅做 ZIP Central Directory 挂载校验，还要求**非空（条目数 > 0，防 XMCL 发现的 22 字节空 ZIP 静默投毒）且每个 Entry 流式 CRC32 校验通过**！
    2. **`DOWNLOAD_MOJMAPS` 零海外直连加速**：通过 `core-net` 从 BMCLAPI 极速拉取 `downloads.client_mappings`（校对官方 SHA-1）；无 `--sanitize` 时按 HMCL 方案直接原子落盘至 `--output`；含 `--sanitize` 时用纯 Rust 清洗器（或本地离线 `IMappingFile` 转换）落盘，兼顾 0.3 秒极速与 100% 语义等价。

---

#### 1.3 远古 Forge (1.5.2 / 1.6.x / 1.7.10 ~ 1.12.2) 停服依赖抢救与包内 `checksums.sha1` 验签

* **上游源码定位**：
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/download/forge/ForgeOldInstallTask.java:L50-L84` -> `ForgeOldInstallTask::execute`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/download/forge/ForgeRemoteVersion.java:L35-L139` -> `FORGE_LIST`, `toLookupVersion`, `fetchBMCLAsync`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/download/game/LibraryDownloadTask.java:L43-L57` -> `LibraryDownloadTask::<init>`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/download/game/GameLibrariesTask.java:L128-L147, L192-L229` -> `getFMLLibs`, `FMLLib`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/download/game/GameVerificationFixTask.java:L47-L61` -> `GameVerificationFixTask::execute`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/game/Library.java:L240-L288` -> `Library::validateChecksums`, `Library::validateJarChecksums`

* **核心机制拆解与魔鬼防崩点**：
  1. **远古 `universal` JAR 提取重命名与在线补全时的隐式 `classifier = "universal"` 转换**：
     * **安装期提取（`ForgeOldInstallTask.java:L59-L76`）**：读取 `install_profile.json` 中的 `install.filePath`（如 `"forge-1.7.10-10.13.4.1614-1.7.10-universal.jar"`）从 Installer ZIP 内流式解压，但目标落盘路径**绝不能用 `filePath` 原名**，而必须按 `new Library(installProfile.install().getPath())`（即无 classifier 的 Maven 坐标 `net.minecraftforge:forge:1.7.10-10.13.4.1614-1.7.10`）重命名写入 `libraries/net/minecraftforge/forge/.../forge-1.7.10-10.13.4.1614-1.7.10.jar`，随后将 `installProfile.versionInfo()` 包装为 `PRIORITY_LOADER (30000)` 的 `GameInstancePatch`。
     * **校验补全期隐式重写（`LibraryDownloadTask.java:L49-L50`）**：若导入外部整合包或本地缓存缺失该主文件，按 `versionInfo.libraries` 原始坐标拼出的下载 URL `.../forge-1.7.10-....jar` 在 Forge 官方 Maven 与 BMCLAPI 上均返回 **`404`**！`LibraryDownloadTask` 专门判断 `if (library.is("net.minecraftforge", "forge")) library = library.setClassifier("universal");`——**下载时请求 `-universal.jar` URL，落盘时仍存回无 classifier 的 `jar` 目标路径**，并以 `originalLibrary` 查询缓存！
  2. **历史遗留的 `1.7.10-pre4` 与双后缀 Installer URL 畸变（`ForgeRemoteVersion.java:L37-L50, L107-L121`）**：
     * Mojang 官方版本号为 `"1.7.10-pre4"`，而 Forge 数据库中记录为 `"1.7.10_pre4"` 且强制 `branch = "prerelease"`；
     * `1.7.10` / `1.8.9` 部分历史构建在 Maven 目录名和文件名末尾**重复拼接了两次 MC 版本号**（即 `forge-1.7.10-10.13.4.1614-1.7.10-installer.jar` 而非常规的 `forge-{mc}-{ver}-installer.jar`）。因此 `fetchBMCLAsync` 为每个版本同时生成单后缀 Maven URL、双后缀 `-{mc}` Maven URL 以及 `{bmclRoot}/forge/download?mcversion=...` 重定向兜底共 3 条候选链！
  3. **为什么 HMCL 已无需 `Pack200` (`.pack.xz`) 解压器却能 100% 搞定 `scala-library` / `akka` / `lzma` / `launchwrapper`**：
     * Java 14（JEP 367）正式移除了 `java.util.jar.Pack200`，早期启动器需外挂笨重的 `pack200` 解压库处理旧 Forge Maven 的 `.jar.pack.xz`。如今 **BMCLAPI (`/maven`) 与新版 `https://maven.minecraftforge.net` 已在服务端预解压托管了全套标准 `.jar` 文件**！只要将旧 `install_profile.json` 中的 `http://files.minecraftforge.net/maven` 重写至 BMCLAPI `/maven` 并回退 `maven.minecraftforge.net`，`scala-library`、`akka-actor`、`typesafe-config` 均可直接下载标准 `.jar`；而无 `url` 字段的 `net.minecraft:launchwrapper:1.3~1.12` 与 `lzma:lzma:0.0.1` 自动回落至 `https://libraries.minecraft.net/` -> `{bmclRoot}/libraries/`。
  4. **远古 Forge 独有的包内 `checksums.sha1` 二级清单验签（`Library.java:L240-L288`）**：
     * 1.7.10 ~ 1.12.2 的 `scala-*` 库在 `versionInfo` 中没有 `downloads.artifact.sha1`，只有 `"checksums": ["sha1_a", "sha1_b"]`。由于当年不同机器 `Pack200` 重打包生成的外部 JAR 哈希不同，其中一个哈希值其实是 **JAR 包内部 `checksums.sha1` 清单文件本身的 SHA-1**！
     * `Library.validateChecksums` 先比对整包 SHA-1；若不匹配则流式遍历 JAR 内所有条目，先验证 `checksums.contains(SHA1(entry["checksums.sha1"]))` 确认清单未遭篡改，再按**首个空格**（`hash.indexOf(' ')`，防止含空格条目名被错误切分）逐行核对包内每一个 `.class` / 资源条目的 SHA-1！
  5. **Minecraft 1.5.2 Forge (`7.8.1.*`) 停服 `fmllibs` 6 件套预置与客户端证书剥离**：
     * **停服抢救（`GameLibrariesTask.java:L128-L147, L195-L216`）**：1.5.2 的 FML 启动时会硬编码去早已停服的 `files.minecraftforge.net/fmllibs/` 下载 6 个依赖到 `<gameDir>/lib/`，导致必崩。HMCL 一旦识别到 `net.minecraftforge:minecraftforge:7.8.1.*`，在安装/补全期自动向 `<gameDir>/lib/` 校验并补齐 6 个精确 SHA-1 锁定的文件：
       * `argo-small-3.2.jar` (`58912ea2858d168c50781f956fa5b59f0f7c6b51`) -> `hmcl.glavo.site/metadata/fmllibs/`（国内镜像 `alist.8mi.tech`）
       * `guava-14.0-rc3.jar` (`931ae21fa8014c3ce686aaa621eae565fefb1a6a`) -> Maven Central（国内走腾讯云 Maven 镜像）
       * `asm-all-4.1.jar` (`054986e962b88d8660ae4566475658469595ef58`) -> Maven Central
       * `bcprov-jdk15on-148.jar` (`960dea7c9181ba0b17e8bab0c06a43f0a5f04e65`) -> Maven Central `.../1.48/bcprov-jdk15on-1.48.jar`（**注意远程版本号带点 `1.48`，本地落盘文件名必须去点存为 `bcprov-jdk15on-148.jar`！**）
       * `deobfuscation_data_1.5.2.zip` (`446e55cd986582c70fcf12cb27bc00114c5adfd9`) -> `hmcl.glavo.site/metadata/fmllibs/`
       * `scala-library.jar` (`458d046151ad179c85429ed7420ffb1eaf6ddf85`) -> `hmcl.glavo.site/metadata/fmllibs/`
     * **签名剥离与 JVM 豁免参数（`GameVerificationFixTask.java:L50-L59` & `DefaultLauncher.java:L261-L262`）**：对 `< 1.6` 且装有 Forge 的实例，启动前自动删除实例主 JAR 中的 `META-INF/MOJANG_C.DSA` 与 `META-INF/MOJANG_C.SF`（注意：仅操作实例副本 JAR，严禁修改 CAS 全局只读原版缓存！），并注入 `-Dfml.ignoreInvalidMinecraftCertificates=true -Dfml.ignorePatchDiscrepancies=true`。

* **MorphCraft 吸纳落位方案**：
  * 结合第 3 站 Prism Launcher `VersionFilterData.cpp` 的 `1.3.2 ~ 1.5.2` 全表与 HMCL 的国内可用镜像源（腾讯云 Maven Central + `hmcl.glavo.site/metadata/fmllibs/` + `alist.8mi.tech` 备份），在 `crates/core-installer/src/legacy_fml.rs` 中内置完整静态 SHA-1 映射表；
  * 在 `crates/core-installer/src/verify.rs` 中完整实现 `validate_jar_internal_checksums()`，并在 `crates/core-net` 下载 `net.minecraftforge:forge` 无 classifier 历史依赖时自动挂载 `-universal` 下载修饰器。

---

### 2. OptiFine 无界面静默修补提取与 `Forge + OptiFine (+ LiteLoader)` 四世代复合共存组装引擎

#### 2.1 `OptiFineInstallTask` 双构件落盘机制：字节码常量池嗅探、`optifine.Patcher` 无弹窗 `xdelta` 修补与 `mods.toml` 剥离

* **上游源码定位**：
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/download/optifine/OptiFineInstallTask.java:L69-L289` -> `OptiFineInstallTask::<init>`, `OptiFineInstallTask::execute`, `OptiFineInstallTask::readInstallerVersion`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/util/ASMUtils.java:L68-L103` -> `ASMUtils::newClassReaderWithoutVersionCheck`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/download/DefaultDependencyManager.java:L231-L290` -> `DefaultDependencyManager::checkPatchCompletionAsync`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/download/game/GameLibrariesTask.java:L168-L180` -> `GameLibrariesTask::execute` (OptiFine `1.20.4` `mods.toml` 追溯清理)

* **核心机制拆解**：
  1. **三路径 `Config.class` 字节码常量池离线嗅探（`readInstallerVersion`, `OptiFineInstallTask.java:L236-L287`）**：
     玩家从官网或群文件下载的 `OptiFine_1.xx_HD_U_Ix.jar` 内没有标准 JSON 元数据，且不同时代包内目录布局发生过三次迁移。HMCL 打开只读 ZIP 按顺序探测三个类路径：
     * `Config.class`（1.7.10 及更早无包名根路径时代） -> `net/optifine/Config.class`（1.8 ~ 1.12.2 MCP 命名时代） -> `notch/net/optifine/Config.class`（1.13+ 双命名安装包内的 Notch 混淆类目录）。
     * 验证前 4 字节 `0xCAFEBABE` 魔数后，调用 **`ASMUtils.newClassReaderWithoutVersionCheck(classFile)`**（通过 `MethodHandles.privateLookupIn(ClassReader.class)` 反射调用 ASM 内部三参构造器 `ClassReader(byte[], int, /* checkClassVersion = */ false)`，**彻底免疫高版本 Java 21/25 编译的新版 OptiFine `.class` 因 Major Version 超出启动器内置 ASM 版本上限而抛 `IllegalArgumentException: Unsupported class file major version` 的隐患**！），以 `SKIP_CODE | SKIP_DEBUG | SKIP_FRAMES` 零开销提取三个 `static final String` 字段：`MC_VERSION`、`OF_EDITION`（如 `"HD_U"`）、`OF_RELEASE`（如 `"I6"`），并与目标实例 MC 版本严格比对。

  2. **不弹窗静默调用 `optifine.Patcher` 二进制差分修补并同时落盘「双构件」（`OptiFineInstallTask.java:L91-L166`）**：
     若直接运行 `java -jar OptiFine.jar`（默认 `Main-Class` 为 `optifine.InstallerFrame`），不仅会弹出 Swing 图形窗口卡死后台线程，还会强依赖官方启动器的 `launcher_profiles.json`！HMCL 洞察了 OptiFine 包内隐藏的无头命令行入口 **`optifine.Patcher`**，并在 `libraries/optifine/OptiFine/<mc>_<edition>_<release>/` 下**同时保存两份职责截然不同的 JAR**：
     * **构件 ①：原始安装包副本 `OptiFine-<ver>-installer.jar`**（Maven 坐标 `optifine:OptiFine:<ver>:installer`，`L134-L135`）：直接原样复制下载的 Installer JAR（保留包内完整的 `patch/*.xdelta` 差分补丁、`OptiFineForgeTweaker` 与 `OptiFineTransformationService`，专供**与 Forge / LiteLoader 复合共存时**在运行期动态修补内存字节码！）。
     * **构件 ②：基于原版预修补的独立运行库 `OptiFine-<ver>.jar`**（Maven 坐标 `optifine:OptiFine:<ver>`，无 classifier，`L144-L161`）：
       * 若安装包内存在 **`optifine/Patcher.class`**（1.8.9+ / 1.12.2+ / 1.13 ~ 1.21+ 采用 `xdelta` 二进制差分格式的 OptiFine）：静默拉起外部 Java 子进程执行：
         ```text
         java -cp <installerFile> optifine.Patcher <clean_vanilla_minecraft.jar> <installerFile> <optiFineLibraryPath>
         ```
         `optifine.Patcher.main(String[] args)` 读取 `args[1]`（Installer）中的 `patch.cfg` 与 `patch/*.xdelta`，以 `args[0]`（必须是从共享缓存获取的**未修改原版 `minecraft.jar`**！）为基准逐条目执行 `xdelta` 差分还原与 MD5 校验，输出可直接放到独立模式 `-cp` 上的完整类库 `args[2]`（`OptiFine-<ver>.jar`）！
       * 若安装包内不存在 `optifine/Patcher.class`（远古全量覆盖式 OptiFine）：直接将 `installerFile` 复制为 `OptiFine-<ver>.jar`。

  3. **提取私有魔改 `launchwrapper` 与输出统一基准 Patch（`OptiFineInstallTask.java:L167-L221`）**：
     * 依次探测安装包内是否存在 `launchwrapper-2.0.jar`（提取为 `optifine:launchwrapper:2.0`）或 `launchwrapper-of.txt` + `launchwrapper-of-<ver>.jar`（OptiFine 1.13+ 独立安装专用的 Java 9+ 兼容版 LaunchWrapper，提取为 `optifine:launchwrapper-of:<ver>`）；若均不存在（1.7.10 ~ 1.12.2 旧版），则回退追加官方依赖 `net.minecraft:launchwrapper:1.12`。
     * 无论当前实例是否已装有 Forge，安装期统一产出 `priority = 10000`、`mainClass = "net.minecraft.launchwrapper.Launch"`、`gameArguments = ["--tweakClass", "optifine.OptiFineTweaker"]` 的标准化 `GameInstancePatch`，将复杂的跨加载器适配全部推迟至无副作用的 `LaunchManifestNormalizer` 与 `DefaultLauncher`！

* **魔鬼细节 / 隐藏防崩点**：
  1. **神来之笔：强制从两份 OptiFine JAR 中物理删除 `/META-INF/mods.toml`（`OptiFineInstallTask.java:L137-L139, L163-L165` & `GameLibrariesTask.java:L168-L179`）**！
     * **崩溃根因**：1.13+ 的 OptiFine 本质是通过 `META-INF/services/cpw.mods.modlauncher.api.ITransformationService` 注册字节码转换服务（`OptiFineTransformationService`），但作者 sp614x 同时在包内塞了一个占位用的 `/META-INF/mods.toml`。在 **Forge `1.20.2 ~ 1.20.4`（特别是 `48.0.0 <= forge < 49.0.50`，即 `GameComponentAnalyzer.FORGE_OPTIFINE_BROKEN_RANGE`）** 及部分 `BootstrapLauncher` 版本中，当 OptiFine 通过 `-cp` 注入服务层时，FML 扫描器看到 `/META-INF/mods.toml` 会误将其同时当作普通 `javafml` Mod 二次加载（或触发新版 `mods.toml` Schema 校验异常），导致启动瞬间崩溃！
     * **彻底根治**：HMCL 在生成 `OptiFine-<ver>-installer.jar` 和 `OptiFine-<ver>.jar` 后，**立即挂载可写 ZIP 文件系统删除两者的 `/META-INF/mods.toml`**（保留 `META-INF/services/...` 不动）；甚至在 `GameLibrariesTask` 启动校验阶段针对旧版启动器遗留的 `1.20.4` + Forge `[48.0.0, 49.0.50)` 实例追加了自动剥离兜底！
  2. **清理共享库或导入整合包后的 OptiFine 无 URL 缺包自愈（`DefaultDependencyManager.java:L238-L287` & `DefaultGameInstanceTest.java:L109-L148`）**：
     由于 `optifine:OptiFine:<ver>` 是本地 `optifine.Patcher` 动态生成的产物，在 JSON 中**没有下载 URL**（`!library.hasDownloadURL()`）。当玩家清空了 `libraries/` 目录或导入了仅含 Patch 清单的实例时，`checkPatchCompletionAsync` 会自动检测缺失：若本地还留有 `-installer.jar` 则直接离线重跑 `OptiFineInstallTask.install()` 重新修补生成；若连 `-installer.jar` 也丢了，则自动从 `BMCLAPI` 重新拉取对应版本 OptiFine 完成静默重装！

* **MorphCraft 吸纳落位方案**：
  * **落位 `crates/core-installer/src/optifine.rs`**：100% 移植「`-installer.jar` + 预修补 `.jar` 双构件落盘 + 双份剥离 `/META-INF/mods.toml` + `launchwrapper-of` 提取 + `checkPatchCompletion` 缺包自愈」闭环（登记 `THIRD_PARTY_NOTICES.md`：`OptiFineInstallTask.java`）。
  * **纯 Rust `Config.class` 常量池解析 + 双模 `xdelta` 修补引擎**：
    1. Rust 端无需依赖重型字节码库，直接编写 60 行零拷贝 JVM Constant Pool Reader（解析 `CONSTANT_Utf8`、`CONSTANT_String`、字段表 `ConstantValue` 属性）即可毫秒级读取任意 Java 版本编译的 `Config.class` 三大版本常量；
    2. 修补阶段支持**纯 Rust GDIFF (`0xD1FFD1FF`) / `xdelta1` 流式修补 + MD5 校验**（零 JVM 冷启动开销）；若遇到未来新版 OptiFine 修改内部 `patch.cfg` 格式导致纯 Rust 解析异常，无缝自动回退至调用已托管的目标 Java 执行 `java -cp <installer> optifine.Patcher <vanilla> <installer> <out>`，兼具极致速度与永久前向兼容！

---

#### 2.2 四级 Patch 优先级折叠与四世代 `Forge + OptiFine (+ LiteLoader)` 复合组装矩阵

* **上游源码定位**：
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/game/GameInstancePatch.java:L45-L49` -> `PRIORITY_MC (0)`, `PRIORITY_LOADER (30000)`（另：`OptiFineInstallTask.java:L218` 硬编码 `10000`，`LiteLoaderInstallTask.java:L46` 硬编码 `60000`）
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/game/DefaultGameRepositorySnapshot.java:L255-L265` & `GameInstanceManifest.java:L923-L953` -> `resolve`, `Builder::merge`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/game/LaunchManifestNormalizer.java:L36-L167` -> `repairForLaunch`, `repairLaunchWrapper`, `repairModLauncher`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/game/GameInstanceLibraryBuilder.java:L24-L166` -> `GameInstanceLibraryBuilder::build`, `replaceTweakClass`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/launch/DefaultLauncher.java:L816-L852` -> `DefaultLauncher::getClasspath`
  * `minecraft/libraries/HMCLTransformerDiscoveryService/src/main/java/org/jackhuang/hmcl/HMCLTransformerDiscoveryService.java:L1-L29` -> `HMCLTransformerDiscoveryService::candidates`

* **核心机制拆解**：
  1. **第一阶段：有序组件栈按 `priority` 升序确定性折叠（`DefaultGameRepositorySnapshot.resolve`）**：
     HMCL 为所有组件分配了四级严格递增的整数优先级：
     | 组件类型 | Patch ID | `priority` 数值 | `Builder.merge(patch)` 折叠行为特征 |
     | :--- | :--- | :---: | :--- |
     | Minecraft 原版 | `"game"` | **`0`** (`PRIORITY_MC`) | 提供底层 `assetIndex`、原版 `libraries`、`VANILLA_MAIN` 与基础参数 |
     | OptiFine | `"optifine"` | **`10000`** | 覆盖 `mainClass` 为 `LaunchWrapper`（若无更高优先级加载器），库前置 |
     | 主加载器 (Forge / NeoForge / Fabric / Quilt / Cleanroom / LegacyFabric) | `"forge"` 等 | **`30000`** (`PRIORITY_LOADER`) | **自动覆盖 OptiFine 的 `mainClass`**（如 1.13+ 升为 `ModLauncher`，1.17+ 升为 `BootstrapLauncher`）；`libraries` 插到 OptiFine 与原版**之前**（`Lang.merge(patch.libraries(), this.libraries)`） |
     | LiteLoader | `"liteloader"` | **`60000`** | `libraries` 插到最前；**并执行 `.withLogging(Collections.emptyMap())` 清空官方 `log4j` XML 配置**（`LiteLoaderInstallTask.java:L50` 注释揭示：远古 LiteMod 经常输出非标畸形日志导致官方 Log4j XML Layout 解析器直接崩溃！） |

  2. **第二阶段 + 第三阶段：横跨 Minecraft 13 年历史的「四世代 OptiFine 复合加载状态机」**：
     折叠出基础 Manifest 后，由 `LaunchManifestNormalizer.repairForLaunch()` 与 `DefaultLauncher.getClasspath()` 联合完成针对四种运行架构的精准变形：

     * **【模式一】无 Forge / 无 LiteLoader 的独立 OptiFine（1.7.10 ~ 1.21+ 全版本通用）**：
       * `MainClass`：保持 `net.minecraft.launchwrapper.Launch`；
       * `Tweaker`（`LaunchManifestNormalizer.java:L98-L105`）：强制确保为 **`--tweakClass optifine.OptiFineTweaker`**（若用户此前装过 Forge 又卸载了 Forge，会自动把残留的 `OptiFineForgeTweaker` 还原回 `OptiFineTweaker`！）；
       * `-cp` 注入（`DefaultLauncher.java:L820`）：`processOptiFine = false`，正常挂载预修补生成的 **`OptiFine-<ver>.jar`** 与 **`optifine:launchwrapper-of:<ver>`**。

     * **【模式二】`LaunchWrapper` 世代（`<= 1.12.2`）：`Forge + OptiFine + LiteLoader` 三合一共存**：
       * **痛点 A（Forge `minecraftArguments` 覆盖吞噬 Tweaker）**：1.12.2 及更早 Forge 的 `versionInfo` 使用单一字符串字段 `minecraftArguments`（内含 `--tweakClass ...FMLTweaker`），在 `priority = 30000` 合并时会直接覆盖掉低优先级参数，而 OptiFine / LiteLoader 的 `--tweakClass` 存于结构化 `arguments.game` 中。`GameInstanceLibraryBuilder`（`L34-L45`）检测到 `minecraftArguments != null` 时，自动将 `arguments.game` 展平追加进 `mcArgs` 并清空 `arguments`（因为官方与兼容工具见 `minecraftArguments` 存在就会忽略 `arguments`！）。
       * **痛点 B（`--tweakClass` 生死顺序重排——顺序反了必崩！）**：
         仔细追踪 `repairLaunchWrapper(..., reorderTweakClass = true)`（`LaunchManifestNormalizer.java:L84-L138`）向 `GameInstanceLibraryBuilder.replaceTweakClass(target, replacement, /* inPlace = */ false, /* reserve = */ true)`（`GameInstanceLibraryBuilder.java:L103-L165`）发起的三次调用：由于 `inPlace = false` 且 `reserve = true`，每次调用都会**先删光旧列表中所有同名 Tweaker（顺带消除重复项），再将该 Tweaker 头插（`add(0, ...)`）到参数列表最前端**！
         1. 第 1 步头插 `LiteLoaderTweaker` -> `[LiteLoaderTweaker]`；
         2. 第 2 步将 `optifine.OptiFineTweaker` **替换为 `optifine.OptiFineForgeTweaker`** 并头插 -> `[OptiFineForgeTweaker, LiteLoaderTweaker]`；
         3. 第 3 步头插 Forge 的 `FMLTweaker` -> **`[FMLTweaker, OptiFineForgeTweaker, LiteLoaderTweaker]`**！
         * **底层字节码原理**：在 `LaunchWrapper` 中，`OptiFineTweaker.getLaunchTarget()` 会抢占返回 `"net.minecraft.client.main.Main"` 并过早加载混淆类，与 `FMLTweaker` 冲突导致 `ClassFormatError` / `NoSuchMethodError`；必须切换为让出主启动权重的 **`OptiFineForgeTweaker`**，且**必须让 `FMLTweaker` 排在第 1 位**率先初始化 `FMLDeobfTweaker` 反混淆转换链，随后 `OptiFineForgeTweaker` 与 `LiteLoaderTweaker` 才能在反混淆后的字节码流上安全挂载 Transformer！
       * **痛点 C（`-cp` 末位偷梁换柱与私有 `launchwrapper-of` 剔除，`DefaultLauncher.java:L820-L850`）**：
         当 `OPTIFINE` 与 `FORGE` 或 `LITELOADER` 共存时，`getClasspath()` 遍历到 `optifine:OptiFine` 时**跳过基于原版预修补的 `OptiFine-<ver>.jar`**，同时**丢弃 `optifine:launchwrapper-of`**（避免与 Forge 的 `net.minecraft:launchwrapper:1.12` 发生类冲突），最后在**整个 Library Classpath 的最末尾（主 `minecraft.jar` 之前）追加原始 `OptiFine-<ver>-installer.jar`**！既防止预修补原版类遮蔽 Forge 类，又让 `OptiFineClassTransformer` 能从 `-installer.jar` 内读取 `patch/*.xdelta` 在内存中动态修补 Forge 类！

     * **【模式三】`ModLauncher` 世代（`1.13 ~ 1.16.5`）：29 行 `HMCLTransformerDiscoveryService` 突破仅扫 `mods/` 限制**：
       * **底层死结**：Forge `1.13 ~ 1.16.5`（`cpw.mods.modlauncher.Launcher`）废除了 `LaunchWrapper` 的 `--tweakClass`，改为通过 `ITransformationService` 加载 OptiFine；但该时期 Forge 内置的 `ModsFolderLocator` **只扫描 `<gameDir>/mods/` 目录，完全不扫描 `-cp` 上的 `libraries/`**！若启动器被迫把 OptiFine 塞进 `mods/`，不仅组件卸载/升级容易残留冲突，还会与用户的 Mod 管理器混为一谈。
       * **HMCL 的 29 行 SPI 破局黑科技**：
         1. `repairLaunchWrapper`（`L106-L111`）一旦检测到 `analyzer.hasForgeModLauncher()`，自动将 `mainClass` 提升为 `cpw.mods.modlauncher.Launcher` 并清空所有 `--tweakClass`；
         2. `repairModLauncher`（`L142-L167`）向 `libraries` 注入内置微型构件 `org.jackhuang.hmcl:transformer-discovery-service:1.0`（由 `GameLibrariesTask.java:L188-L195` 从内置资源 `/assets/game/HMCLTransformerDiscoveryService-1.0.jar` 按需释放），并追加 JVM 参数：
            `-Dhmcl.transformer.candidates=${library_directory}/optifine/OptiFine/<ver>/OptiFine-<ver>.jar`；
         3. 同时 `DefaultLauncher.getClasspath()`（`L846-L848`）针对 `MOD_LAUNCHER_MAIN` **故意不在 `-cp` 末尾挂载 `OptiFine-...-installer.jar`**（防止类路径重复暴露）；
         4. 游戏启动时，ModLauncher 通过标准 Java SPI `META-INF/services/cpw.mods.modlauncher.serviceapi.ITransformerDiscoveryService` 自动加载系统类路径上的 `HMCLTransformerDiscoveryService`（`HMCLTransformerDiscoveryService.java:L14-L29`），其 `candidates(Path gameDirectory)` 方法读取 `hmcl.transformer.candidates` 系统属性（按 `File.pathSeparator` 分割），将位于 `libraries/` 池中的 `OptiFine-<ver>.jar` 直接喂给 ModLauncher 核心转换层——**彻底实现零 `mods/` 目录污染的组件化托管**！

     * **【模式四】`BootstrapLauncher` JPMS 模块化世代（`1.17 ~ 1.20.4`）：`-cp` 服务层直通 + `mods.toml` 剥离**：
       * Forge `1.17+` 升级为 `cpw.mods.bootstraplauncher.BootstrapLauncher` 后，引入了 `ClasspathTransformerDiscoverer`，会自动扫描 `-cp` 上所有**未被 `-DignoreList` 忽略**的 JAR 包以构建 JPMS `SERVICE` 模块层。
       * 因此在该世代下无需注入 `HMCLTransformerDiscoveryService`：`DefaultLauncher.getClasspath()`（`L820-L850`）直接将**已剥离 `/META-INF/mods.toml` 的 `OptiFine-<ver>-installer.jar`** 挂载至 `-cp` 末尾；`BootstrapLauncher` 从中发现 `META-INF/services/cpw.mods.modlauncher.api.ITransformationService` 加载 `OptiFineTransformationService`，又因没有 `mods.toml` 而不会触发 FML Mod 重复解析崩溃！
       * 附前置版本拦截（`OptiFineInstallTask.java:L196-L207`）：读取包内 `buildof.txt`，若 `mainClass == BOOTSTRAP_LAUNCHER_MAIN` 且 `buildof < "20210924-190833"`（早于 `1.17.1 HD_U_H1_pre2`），安装期直接抛 `FORGE_1_17_OPTIFINE_H1_PRE2` 拒绝安装。

---

#### 2.3 库版本冲突消解、跨时代 Maven 坐标迁移淘汰与 `1.17+` `--module-path` / `-DignoreList` 路径防崩

* **上游源码定位**：
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/game/LaunchManifestNormalizer.java:L175-L455` -> `repairBootstrapLauncher`, `repairDuplicateAsm`, `uniqueLibraries`, `isSuperseded`, `metadataScore`
  * `HMCLCore/src/test/java/org/jackhuang/hmcl/game/LaunchManifestNormalizerTest.java:L17-L188` -> 全套坐标演进与去重回归测试
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/launch/DefaultLauncher.java:L589-L675` -> `rewriteUnsafeBootstrapLauncherIgnoreList`, `rewriteIgnoreList`, `getConfigurations`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/game/StringArgument.java:L28-L40` -> `StringArgument::toString`

* **核心机制拆解与魔鬼防崩点**：
  1. **五维键原地保序去重 + 元数据完整度打分决胜（`uniqueLibraries`, `LaunchManifestNormalizer.java:L255-L420`）**：
     * 仅对**当前 OS/Arch 规则生效**（`library.appliesToCurrentEnvironment()`）的库参与竞争，不适用当前平台的声明原样保留不误伤。
     * 竞争主键为五元组 `LibraryKey(groupId, artifactId, classifier, extension, isNative)`：首次出现时占据槽位 `index`；后续遇到相同 `LibraryKey` 时，保留 `VersionNumber` 更高者**原地替换至首次出现的槽位 `existing.index()`**（维持加载器库优先于原版库的拓扑顺序！）。
     * **魔鬼细节——同版本号下的 `metadataScore` 评分决胜（`L380-L418`）**：复合合并多个 Patch 时经常出现同一版本库被声明两次——一次只有裸 Maven `url`，另一次带完整的官方 `downloads.artifact.sha1`（`+8` 分）、`url`（`+4` 分）、`size`（`+2` 分）。当 `version.compareTo == 0` 时，HMCL 比较 `metadataScore(candidate) > metadataScore(current)` 择优保留带 SHA-1 校验信息的声明，杜绝裸声明覆盖掉哈希校验信息！

  2. **跨世代 Maven 坐标改名与架构拆分自动淘汰表（`isSuperseded` & `repairDuplicateAsm`）**：
     当现代组件（如 Cleanroom 1.12.2、LegacyFabric、新版 LWJGL3 补丁）叠加到老版 MC 上时，很多上游库**更换了 Maven `groupId` 或 `artifactId`**，导致普通五元组去重无法识别，新旧两代 JAR 同时进入 `-cp` 引发致命的 `LinkageError` / `NoSuchMethodError` / `SecurityException (signer mismatch)`！HMCL 梳理出五条黄金淘汰规则：
     * **`LegacyFabric` ASM 冲突（`L213-L224`）**：若实例含 `LEGACY_FABRIC` 且库列表中存在现代模块化 `org.ow2.asm:asm`，强制剔除远古聚合包 `org.ow2.asm:asm-all`！
     * **`LWJGL 2 -> LWJGL 3` 全族替代（`L323-L326`）**：只要当前环境存在生效的 `org.lwjgl:lwjgl`（LWJGL 3 主包），一键剔除所有 `groupId == "org.lwjgl.lwjgl"` 的旧版 LWJGL 2 构件（含 `lwjgl`、`lwjgl_util` 及 `lwjgl-platform` 原生库）！
     * **`ICU4J` 坐标转正（`L333-L334`）**：存在同版本或更高版本的标准 `com.ibm.icu:icu4j` 时，剔除 Mojang 早期私改名包 `com.ibm.icu:icu4j-core-mojang`。
     * **`JNA Platform` 坐标改名（`L335-L336`）**：存在更高/同版本的 `net.java.dev.jna:jna-platform` 时，剔除旧名 `net.java.dev.jna:platform`。
     * **`OSHI 6.12.0` 模块拆分陷阱（`L20-L21, L337-L343` & `LaunchManifestNormalizerTest.java:L34-L70`）**：MC 1.12.2 原版自带 `oshi-project:oshi-core:1.1`；现代迁移至 `com.github.oshi` 后，`< 6.12.0` 时共享硬件接口仍在 `com.github.oshi:oshi-core` 单包内，而 **`>= 6.12.0` 起共享接口被拆分至 `com.github.oshi:oshi-common`**（`oshi-core` / `oshi-core-ffm` 仅剩后端实现）！因此仅当存在 `com.github.oshi:oshi-common` 或 `< 6.12.0` 的 `com.github.oshi:oshi-core*` 时，才安全剔除 `oshi-project:oshi-core:1.1`！

  3. **Java 9+ JPMS 模块化参数（`-p` / `--add-exports` / `--add-opens`）宏展开与 `BootstrapLauncher` `-DignoreList` 双世代致命路径 Bug 修复**：
     Forge / NeoForge 1.17+ 在 `arguments.jvm` 中大量使用 `-p` (`--module-path`)、`--add-modules ALL-MODULE-PATH`、`--add-opens`、`--add-exports`，并在 `-p` 参数内内嵌 `${library_directory}/cpw/mods/bootstraplauncher/...${classpath_separator}${library_directory}/org/ow2/asm/...` 形式的宏路径。`DefaultLauncher.getConfigurations()`（`L656-L671`）结合 `StringArgument` 正则 `\$\{(.*?)}` 将 `${library_directory}`（及历史别名 `${libraries_directory}`）、`${classpath_separator}`（Windows `;` / Unix `:`）、`${file_separator}` 精确替换为平台物理路径。但这里藏着**两个曾让无数启动器翻车的 `BootstrapLauncher` `-DignoreList` 深坑**：
     * **深坑 ①（`BootstrapLauncher >= 0.1.17` 自定义实例名导致 JPMS Split-Package 崩溃，`LaunchManifestNormalizer.java:L175-L209`）**：
       Forge 官方 `version.json` 的 `-DignoreList=` 末尾写的是原版/Forge 默认 JAR 名，用于在扫描 `-cp` 构建模块层时排除主客户端 JAR（因为修补后的客户端模块已由 `Forge` 从 `libraries/` 单独加载）。一旦启动器使用自定义实例名或独立存储路径，主 JAR 文件名变成了 `${primary_jar_name}`；若未将其加入 `-DignoreList=`，`BootstrapLauncher` 会把 `-cp` 末尾的主客户端 JAR 当作自动模块再次加载，与 `minecraft` 模块发生包名冲突直接抛 `java.lang.module.ResolutionException`！因此 HMCL 检测 `bootstraplauncher >= 0.1.17` 时，自动向 `-DignoreList=` 幂等追加 `,${primary_jar_name}`！
     * **深坑 ②（`BootstrapLauncher < 0.1.17` 全路径子串匹配灭门惨案，`DefaultLauncher.java:L581-L643`）**：
       早期 Forge 1.17.1 搭载的 `BootstrapLauncher < 0.1.17` 不是按“文件名”匹配 `ignoreList`，而是拿 `ignoreList` 里的每个短词（如 `asm`、`securejarhandler`、`client-extra`）对 **`-cp` 中每条库的完整绝对路径做 `fullPath.contains(token)` 子串匹配**！
       **灾难后果**：只要玩家的操作系统用户名恰好叫 `C:\Users\asm\...`，或者把游戏目录建在 `D:\MC\client-extra-pack\...`，**整个 `-cp` 上的全部一百多个依赖库都会命中 `.contains("asm")` 被 `BootstrapLauncher` 全部忽略**，启动瞬间报 `ClassNotFoundException`！
       **HMCL 的教科书级修复（`rewriteIgnoreList`）**：当检测到 `bootstrapVersion < 0.1.17` 时，HMCL 在启动期遍历已构建好的 `libraryClasspath`，**仅提取每个库的纯文件名 `fileName`** 与原 `ignoreList` 短词做匹配（这同时把已在 `-p` 模块路径上声明的 `bootstraplauncher`、`asm-*` 等库在 `-cp` 上的对应条目精准识别出来！），然后将 `-DignoreList=` **彻底重写为 `${primary_jar}` 加每一个命中库的完整精确路径 `${library_directory}${file_separator}<rel_path>`**（甚至用 `substringBefore(absolutePath, ",")` 防御了罕见的路径含英文逗号截断问题）！
     * **MorphCraft 额外加固点（防 `-p` 与 `uniqueLibraries` 版本脱节）**：若未来某复合组件通过 `uniqueLibraries` 将 `org.ow2.asm:asm` 从 `9.5` 升级为 `9.7`，而 Forge `arguments.jvm` 的 `-p` 字符串里仍硬编码写着 `.../asm/9.5/asm-9.5.jar`，会导致 `-p` 指向未下载或旧版的 `9.5`！MorphCraft 在 `core-launcher` 解析 `-p` / `--module-path` 时，将额外对 `${library_directory}/<maven_rel_path>` 反解析 `Artifact`，自动对齐至 `uniqueLibraries` 胜出的最终版本号并纳入下载清单！

---

#### 2.4 全组件互斥关系与已知崩溃组合前置拦截矩阵

* **上游源码定位**：
  * `HMCL/src/main/java/org/jackhuang/hmcl/ui/InstallerItem.java:L158-L234` -> `InstallerItemGroup::<init>`
  * `HMCL/src/main/java/org/jackhuang/hmcl/game/LauncherHelper.java:L691-L711` -> `LauncherHelper::checkGameState`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/download/UnsupportedInstallationException.java:L1-L26`

* **核心拦截规则汇总（可直接固化为 MorphCraft `core-installer` 的静态校验表）**：
  1. **六大主加载器两两完全互斥（`InstallerItem.java:L171`）**：`Forge`、`NeoForge`、`Fabric`、`Quilt`、`Cleanroom`、`LegacyFabric` 彼此两两互斥，严禁同实例混装。
  2. **辅加载器共存白名单（`InstallerItem.java:L172-L173`）**：
     * `LiteLoader`：仅允许独立安装或与 `Forge`（`<= 1.12.2`）共存；与 `Fabric`、`Quilt`、`NeoForge`、`Cleanroom`、`LegacyFabric` 互斥。（注：HMCL UI 层在 `L173` 保守地将无 Forge 时的 `OptiFine` 与 `LiteLoader` 亦标为 UI 互斥引导先装 Forge，但在底层 `LaunchManifestNormalizer` 与 `DefaultLauncher` 中完整保留了 `Forge + LiteLoader + OptiFine` 三合一及 `LiteLoader + OptiFine` 的兼容组装能力）。
     * `OptiFine`：仅允许独立安装或与 `Forge` 共存；与 **`NeoForge`、`Fabric`、`Quilt`、`Cleanroom`、`LegacyFabric` 全部互斥**（Fabric/NeoForge 用户应引导推荐安装 `Sodium` + `Iris`！）。
  3. **四大历史死穴版本段精准拦截/告警**：
     * **Forge `1.17.1` + OptiFine `< H1 Pre2`（`buildof < 20210924-190833`）**：安装期硬拦截（`FORGE_1_17_OPTIFINE_H1_PRE2`）；
     * **Forge `1.20.4` `[48.0.0, 49.0.50)` + OptiFine**：必须自动剥离 OptiFine JAR 内 `/META-INF/mods.toml`（`GameComponentAnalyzer.FORGE_OPTIFINE_BROKEN_RANGE`）；
     * **Forge `1.12.2` `[14.23.5.2760, 14.23.5.2773)` + LiteLoader（`LauncherHelper.java:L696-L700`）**：该区间 Forge 修改事件总线破坏了 LiteLoader 兼容，启动前弹出明确升级 Forge `>= 2773`（推荐 `2860`）提示；
     * **Forge `1.14.4` `>= 28.2.2` + OptiFine（`LauncherHelper.java:L702-L707`）**：OptiFine 1.14.4 停更早于 Forge `28.2.2` 接口变更，启动前弹出版本不兼容预警。

---

### 3. `HMCLDownloadProvider` 多源 URL 重写映射表、不重写黑名单与 `FetchTask` 传输防崩细节

#### 3.1 完整 URL 重写映射表、列表/文件非对称调度与 OptiFine 免爬官网直链

* **上游源码定位**：
  * `HMCL/src/main/java/org/jackhuang/hmcl/download/HMCLDownloadProvider.java:L28-L328` -> `HMCLDownloadProvider`, `getCandidates`, `fetchVersionsAsync`, `SimpleRule`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/download/optifine/OptiFineRemoteVersion.java:L26-L74` -> `toLookupVersion`, `fetchBMCLAsync`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/download/neoforge/NeoForgeRemoteVersion.java:L134-L159` -> `NeoForgeRemoteVersion::fetchBMCLAsync`

* **核心机制拆解**：
  1. **版本元数据列表（`versionListSource`）与大体积二进制文件（`fileSource`）的非对称路由智慧（`HMCLDownloadProvider.java:L32-L67, L160-L197`）**：
     * **仅对中国大陆环境（`"CN".equals(RegionUtils.MACHINE_REGION)`）默认启用 BMCLAPI**，海外地区在 `DEFAULT` 模式下 `mirrorFirst = null`，**完全不拼接 BMCLAPI 候选 URL**，避免消耗国内公益镜像宝贵带宽。
     * **非对称防同步延迟设计**：在中国大陆 `DEFAULT`（自动）模式下：
       * 拉取 **Mojang / Fabric / Forge 版本列表 JSON** 时，候选顺序居然是 **`[Official/HMCL-Meta, BMCLAPI]`（官方优先，失败秒退 BMCLAPI）**！因为列表 JSON 体积仅数 KB 且支持 `ETag` 缓存，优先探测官方可彻底规避 Mojang 刚发新快照后镜像源 5~15 分钟的同步空窗期；唯独 **NeoForge 版本列表**（`maven.neoforged.net` 国内直连极易假死超时）与 **OptiFine 版本列表**（官网有 `adfoc.us` 广告墙且无公开 API）在 `DEFAULT` 下强制 **`BMCLAPI` / 镜像优先**！
       * 下载 **Assets / Libraries / Client JAR / Installer 等全部二进制文件** 时，在 `CN` + `DEFAULT` 下强制 `mirrorFirst = true`，即 **`[BMCLAPI / 国内镜像, 官方源, 第三备份源]`**！

  2. **`HMCLDownloadProvider` 全量 URL 前缀重写映射总表（基准 `bmclRoot = "https://bmclapi2.bangbang93.com"`）**：

     | 类别 | 官方原始 URL 前缀 / 接口 | 国内镜像重写目标 URL | 候选降级链与特殊处理细节 |
     | :--- | :--- | :--- | :--- |
     | **MC 版本总表** | `https://piston-meta.mojang.com/mc/game/version_manifest.json` | `{bmclRoot}/mc/game/version_manifest.json` | 双向互备 |
     | **Mojang 元数据与客户端/映射** | `https://launchermeta.mojang.com`<br/>`https://piston-meta.mojang.com`<br/>`https://piston-data.mojang.com`<br/>`https://launcher.mojang.com` | `{bmclRoot}` + 原始路径后缀 | **涵盖原版 `client.jar` 与 `DOWNLOAD_MOJMAPS` 所需的 `client_mappings`！** |
     | **MC 资源对象 (Assets)** | `https://resources.download.minecraft.net/{hash[0..2]}/{hash}` | `{bmclRoot}/assets/{hash[0..2]}/{hash}` | 通过 `getAssetObjectCandidates` 专门构造 |
     | **MC 原版依赖库** | `https://libraries.minecraft.net` | `{bmclRoot}/libraries` | 无 `url` 的旧 Forge `launchwrapper`/`lzma` 默认落入此处 |
     | **Forge Maven (含 HTTP 历史源)** | `http://files.minecraftforge.net/maven`<br/>`https://files.minecraftforge.net/maven`<br/>`https://maven.minecraftforge.net` | `{bmclRoot}/maven` | 自动将远古 `install_profile.json` 中的明文 `http://` 升级为 HTTPS BMCLAPI |
     | **Forge 版本列表 & 安装包兜底** | `https://hmcl.glavo.site/metadata/forge/` | `{bmclRoot}/forge/minecraft/{lookupVer}` | `1.7.10-pre4` 须转 `1.7.10_pre4`；安装包追加 `{bmclRoot}/forge/download?mcversion=...` 兜底 |
     | **NeoForge Maven (仅 `/releases/`)** | `https://maven.neoforged.net/releases/` | `{bmclRoot}/maven/` (**注意剥离 `/releases` 段！**) | **三级候选**：`{bmclRoot}/maven/...` -> 官方 `maven.neoforged.net/releases/...` -> **`https://neoforged.forgecdn.net/releases/...`** |
     | **NeoForge 版本列表 & 安装包** | `https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/{forge\|neoforge}` | `{bmclRoot}/neoforge/list/{mcVersion}` 或 `https://neoforged.forgecdn.net/api/...` | `1.20.1` 查 `net/neoforged/forge`，`1.20.2+` 查 `net/neoforged/neoforge`；BMCL 安装包直链 `{bmclRoot}/neoforge/version/{ver}/download/installer.jar` |
     | **Fabric Meta & Maven** | `https://meta.fabricmc.net`<br/>`https://maven.fabricmc.net` | `{bmclRoot}/fabric-meta`<br/>`{bmclRoot}/maven` | 完整代理 `v2/versions/loader`、`game` 与 `intermediary` 构件 |
     | **LiteLoader 构件** | `http://dl.liteloader.com/versions`<br/>`https://dl.liteloader.com/versions` | `{bmclRoot}/maven` | **版本列表不走网络，直接离线内置 `/assets/liteloader/versions.json`！** |
     | **OptiFine 列表 & 免爬直链** | *(无公开官方 JSON API)* | 列表：`{bmclRoot}/optifine/{lookupVer}`<br/>直链：**`{bmclRoot}/optifine/{mcversion}/{type}/{patch}`** | **魔鬼细节**：MC `1.8` 和 `1.9` 查询与拼接路径时**必须规范化补零为 `"1.8.0"` 和 `"1.9.0"`**（`OptiFineRemoteVersion.java:L26-L32`），否则 BMCLAPI 返回空数组或 `404`！用 `Set<String>` 对重复条目去重，`patch` 以 `pre`/`alpha` 开头标为预览版 |
     | **外置登录 `authlib-injector`** | `https://authlib-injector.yushi.moe` | `{bmclRoot}/mirrors/authlib-injector` | 供 Stage 4-B 外置登录自动更新复用 |
     | **Maven Central 中央仓库** | `https://repo1.maven.org/maven2`<br/>`https://repo.maven.apache.org/maven2` | **`https://mirrors.cloud.tencent.com/nexus/repository/maven-public`** | **严禁重写至 BMCLAPI！** 改走腾讯云 Nexus 公共 Maven 镜像 |
     | **1.5.2 `fmllibs` & Cleanroom** | `https://hmcl.glavo.site/metadata/{fmllibs\|cleanroom}` | `https://alist.8mi.tech/d/mirror/HMCL-Metadata/Auto/{fmllibs\|cleanroom}` | 国内静态文件镜像兜底 |
     | **Modrinth & CurseForge (MCIM)** | `https://api.modrinth.com`<br/>`https://cdn.modrinth.com`<br/>`https://api.curseforge.com`<br/>`https://edge.forgecdn.net` | `https://mod.mcimirror.top/modrinth`<br/>`https://mod.mcimirror.top` (**无前缀！**)<br/>`https://mod.mcimirror.top/curseforge`<br/>`https://mod.mcimirror.top` (**无前缀！**) | 见下方 3.2 节路径前缀防 `404` 铁律 |

---

#### 3.2 严禁硬重写至 BMCLAPI 的五大 `404` 雷区黑名单

`HMCLDownloadProvider.getCandidates()`（`L81-L92`）采用**严格白名单前缀匹配**（未命中任何 `MirrorRule` 的 URL 原样直连保留），精准避开了以下五个一旦盲目重写至 BMCLAPI 必报 `404` 的重灾区：

1. **雷区 ①：NeoForge Maven 下非 `/releases/` 的所有路径（`HMCLDownloadProvider.java:L115-L141`）**：
   BMCLAPI 的 `/maven/` 仅同步了 `https://maven.neoforged.net/releases/` 下的正式发布构件（且同步时剥离了 `/releases` 这一层目录）。对于 `https://maven.neoforged.net/api/maven/...` 或 `/snapshots/...`，若按域名粗暴替换为 `{bmclRoot}/maven/...` 必报 `404`！HMCL 专门编写自定义 Lambda 规则：非 `/releases/` 路径跳过 BMCLAPI，仅追加 `https://neoforged.forgecdn.net/...` 作为镜像回退。
2. **雷区 ②：Quilt 官方 Meta 与 Quilt Maven（`QuiltRemoteVersion.java:L21-L22` & `QuiltInstallTask.java:L98-L106`）**：
   BMCLAPI **未代理** `https://meta.quiltmc.org` 与 `https://maven.quiltmc.org/repository/release/`！但 Quilt 的依赖树里混杂着大量 `net.fabricmc:intermediary` 与 `net.fabricmc:sponge-mixin`。HMCL 在 `QuiltInstallTask.getMavenRepositoryByGroup()` 中按 `artifact.getGroup()` 精细分流：`net.fabricmc` 归入 `https://maven.fabricmc.net/`（享受 BMCLAPI `/maven` 加速），`org.quiltmc` 归入 `https://maven.quiltmc.org/repository/release/`（保持官方直连不重写）！
3. **雷区 ③：LegacyFabric 官方 Meta 与 Maven（`LegacyFabricRemoteVersion.java:L21-L22` & `LegacyFabricInstallTask.java:L87-L93`）**：
   BMCLAPI **未代理** `https://meta.legacyfabric.net` 与 `https://maven.legacyfabric.net/`！同样通过 `getMavenRepositoryByGroup()` 将 `net.fabricmc` 与 `net.legacyfabric` 拆开路由，兼顾镜像加速与零 `404`。
4. **雷区 ④：Maven Central 通用构件（`repo1.maven.org` / `repo.maven.apache.org`）**：
   BMCLAPI `/maven` 仅收录 MC 加载器直接引用的白名单库，并非全量 Maven Central 镜像（例如 1.5.2 `fmllibs` 的 `bcprov-jdk15on-1.48` 或第三方整合包引用的通用库在 BMCLAPI 上均会 `404`），必须路由至腾讯云 / 阿里云 Maven Central 镜像。
5. **雷区 ⑤：MCIM 镜像站 `API` 域名与 `CDN` 下载域名的子路径不对称陷阱（`HMCLDownloadProvider.java:L153-L156`）**：
   * API 元数据请求**必须带平台子路径**：`api.modrinth.com/v2/...` -> `mod.mcimirror.top/modrinth/v2/...`；`api.curseforge.com/v1/...` -> `mod.mcimirror.top/curseforge/v1/...`；
   * CDN 文件直链下载**严禁带平台子路径**：`cdn.modrinth.com/data/...` -> `mod.mcimirror.top/data/...`；`edge.forgecdn.net/files/...` -> `mod.mcimirror.top/files/...`！若误拼成 `mod.mcimirror.top/modrinth/data/...` 会 `100% 404`！

---

#### 3.3 `FetchTask` / `FileDownloadTask` 传输层三大隐藏黑科技

* **上游源码定位**：
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/task/FetchTask.java:L131-L526, L679-L735` -> `execute`, `HttpResumeContext`, `downloadHttp`, `DEFAULT_CONCURRENCY`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/task/FileDownloadTask.java:L179-L294` -> `getContext`, `ZIP_INTEGRITY_CHECK_HANDLER`

* **核心机制拆解与防崩细节**：
  1. **`x-bmclapi-hash` 响应头「零流量缓存短路」与「无哈希安装包动态校验升级」**：
     * **零流量秒级命中缓存（`FetchTask.java:L392-L403`）**：当请求诸如 `Forge`、`NeoForge`、`OptiFine` 安装包时，远端版本列表往往不提供安装包的 SHA-1，导致请求前无法查本地哈希缓存。但 BMCLAPI 主控在返回 `302 Found` 重定向至 OpenBMCLAPI 边缘节点时，会在响应头附带 **`x-bmclapi-hash: <40位SHA1>`**！HMCL 在重定向 `do-while` 循环内部、**尚未跟随跳转去边缘节点拉取任何文件字节前**，立即提取 `x-bmclapi-hash` 检索本地 `CacheRepository`；一旦本地已有该 SHA-1 文件，当场断开 HTTP 连接直接复用本地缓存！
     * **动态赋予流式 SHA-1 防投毒校验（`FileDownloadTask.java:L183-L192`）**：OpenBMCLAPI 包含大量社区志愿者贡献的 P2P 边缘节点，偶发传输损坏。当调用方传入 `integrityCheck == null` 时，`FileDownloadTask` 自动提取 `x-bmclapi-hash` 升级为本次下载的 `SHA-1` `MessageDigest` 流式校验器，下载完毕不匹配立即抛 `ChecksumMismatchException` 切回官方源重试！
  2. **严格防御 Gzip 偏移错位的 `If-Range` 断点续传状态机（`HttpResumeContext`, `FetchTask.java:L175-L273`）**：
     * 仅当首次响应为 `200 OK`、**`Content-Encoding == IDENTITY`（绝不对 `gzip` 传输编码启用字节级 `Range` 续传，否则已解压字节数 `countUncompressed` 与服务端压缩流字节偏移错位必造出损坏文件！）**、`Content-Length >= 0` 且具备 RFC 9110 强 `ETag`（不以 `W/` 开头）或 `Last-Modified` 时，才创建 `HttpResumeContext`；
     * 断流重连时同时携带 `Range: bytes=<count>-` 与 `If-Range: <strongETag | Last-Modified>`；若服务端返回 `416` 或文件已更新返回 `200`（而非精确匹配 `Content-Range` 的 `206 Partial Content`），立即清空临时通道并执行 `attemptsLimit++`（不扣减正常重试配额）从头干净重下！
  3. **`4xx` 快速熔断切源 vs 临时文件原子落盘**：
     * 单个候选 URL 默认重试 `DEFAULT_RETRY = 5` 次（间隔 `200ms`），但遇到 `HTTP 4xx`（`416` 除外）立即抛 `FileNotFoundException` **跳过当前候选剩余全部重试，0 延迟秒切下一候选源（官方源）**（`FetchTask.java:L450-L452, L507-L509`）；
     * 所有文件先写入独立临时文件 `temp`，依次通过 `ZIP_INTEGRITY_CHECK_HANDLER` 与 `SHA-1` 摘要校验后，才执行 `Files.move(temp, file, REPLACE_EXISTING)` 原子替换（`FileDownloadTask.java:L215-L238`），未发布即异常退出时在 `finally` 块强制清理临时半成品。

* **MorphCraft 吸纳落位方案**：
  * **落位 `crates/core-net/src/mirror.rs` 与 `crates/core-net/src/downloader.rs`**（登记 `THIRD_PARTY_NOTICES.md`：`HMCLDownloadProvider.java`、`OptiFineRemoteVersion.java`、`FetchTask.java`）：
    1. 原生固化上述 **15 条白名单前缀映射表 + 5 大不重写黑名单（特别是 NeoForge `/releases/` 剥离、Quilt/LegacyFabric 按 Maven Group 拆流、Maven Central 转腾讯云/阿里云镜像、OptiFine `1.8.0`/`1.9.0` 补零直链、MCIM `api` vs `cdn` 路径区分）**；
    2. 在 `reqwest` 自定义重定向策略（`redirect::Policy::custom`）或首跳响应拦截中读取 **`x-bmclapi-hash`**，对接 MorphCraft `store/blobs/` & `store/caches/` 实现零流量秒级命中与无哈希安装包动态 SHA-1 校验；
    3. 针对 `HTTP 429 Too Many Requests` 做比 HMCL 更精细的区分：主镜像源返回 `429` 时立即熔断该镜像节点并在短时间窗口（如 `60s`）内降权切官方源，并发连接数按 `SPECIFICATION.md` 4.2 节严格限流在 `16 ~ 32` 之间，做最守规矩的国内镜像生态公民。

---

### 4. Stage 4-A 反向输出至 `SPECIFICATION.md` 与 `crates/` 的架构增补建议清单

综合本次对 HMCL `download/`、`game/`、`launch/` 三大核心包的逐行解剖，建议在后续 `00_SYNTHESIS_PLAN.md` 汇总时向 MorphCraft 主架构合入以下 5 项关键设计：

1. **`instance_components` 优先级常量标准化（`core-db` / `core-installer`）**：
   直接采纳经 HMCL 大规模验证的四阶 `priority_order` 基准值：`net.minecraft = 0`、`optifine.OptiFine = 10000`、`主加载器 (Forge/NeoForge/Fabric/Quilt/Cleanroom/LegacyFabric) = 30000`、`com.mumfrey.liteloader = 60000`，且明确**磁盘持久化层仅存原始组件栈，所有去重、坐标淘汰、Tweaker 排序与 `-DignoreList` 重写一律在启动前内存中以纯函数（`normalize_for_launch`）动态计算**，确保任意组件随时可无损卸载或升降级。
2. **内置 29 行 `HMCLTransformerDiscoveryService-1.0.jar` 微型桥接包（`crates/core-installer/assets/`）**：
   在 `GPL-3.0-or-later` 合规署名下直接随 `core-installer` 内置该 2KB Java 8 桥接构件（与第 2 站 XMCL 的 55 行 `MultiJarLauncher` 并列，均提供完整 `.java` 源码与可复现构建校验），彻底解决 Forge `1.13 ~ 1.16.5` + OptiFine 不污染 `mods/` 目录的组件化加载难题。
3. **`core-installer` 目标 JVM `zlib-ng` 11 字节压缩兼容性探针**：
   在运行 Forge / NeoForge `Processors` 时对目标托管 Java 执行 `Deflater(new byte[5]) == 78 9C 63 60 00 02 00 00 05 00 01` 探测，彻底消灭 Linux 发行版（Fedora / Arch / NixOS 等）因系统 `zlib-ng` 导致的 Forge 与 NeoForge（顺带修复 HMCL 漏改 `NeoForgeOldInstallTask` 的 Bug）安装恒报 SHA-1 失败的顽疾。
4. **`core-launcher` JPMS `BootstrapLauncher` 双世代防护与 `-p` 版本联动**：
   完整纳入 `< 0.1.17` 子串匹配转精确路径重写、`>= 0.1.17` 追加 `,${primary_jar_name}` 防 Split-Package，以及 `-p` (`--module-path`) 构件版本与 `unique_libraries` 胜出版本的自动对齐。
5. **前瞻兼容 Mojang 2026+ `26.x` 日历版本号体系（`core-types`）**：
   在 `McVersion` 解析与 NeoForge 版本映射器中原生支持 `26.1`、`26.2-snapshot-2` 等无 `"1."` 前缀的新时代日历版本号，避免落入硬编码 `"1."` 前缀的历史陷阱。


---

## Stage 4-B：Yggdrasil 外置登录体系、authlib-injector 预取注入与全账号防崩机制

### 0. HMCL 2025-2026 账号与外置登录架构演进全景（对比 3.5.x 旧版的核心重构）

在精读基准 Commit `3d690064adae4a08cc3ab4131531eb19d71fc857` 的 `auth/`、`setting/`、`ui/account/` 与 `launch/` 源码时，我们发现 HMCL 在 2025–2026 年由 Glavo 等维护者对账号体系完成了四项里程碑式的工程升级（**严禁套用旧版 3.5.x 的过时印象**）：

1. **`authlib-injector.jar` 从「启动期临时联网下载」重构为「编译期双源校验内嵌 + 运行期按版本号原子释放」**：
   旧版 `AuthlibInjectorDownloader` 在玩家首次启动外置登录时在线请求 `latest.json` 下载，经常在校园网/移动宽带 TLS 抖动时抛出 `AuthlibInjectorDownloadException` 阻断启动，且覆盖固定文件名 `authlib-injector.jar` 在多开游戏时极易撞上 Windows 文件占用锁。新版彻底移除了运行时在线下载器，改为在 `HMCL/build.gradle.kts` 构建期从 GitHub / BMCLAPI 双源拉取并锁定 SHA-256 内嵌至 `/assets/authlib-injector-1.2.8.jar`，运行期由 **`AuthlibInjectorExtractor`** 按需原子释放至带版本号的独立路径 `dependencies/universal/authlib-injector-1.2.8.jar`。
2. **皮肤站配置列表与衍生元数据缓存的物理文件彻底解耦**：
   新增 **`AuthlibInjectorServerList`**（`config/authlib-injector-servers.json`，新建时默认预置 **LittleSkin** `https://littleskin.cn/api/yggdrasil/`）与 **`AuthlibInjectorServerMetadataCache`**（`cache/authlib-injector-server-metadata.json`）。用户管理的服务器 URL 清单不再混入庞大的 `signaturePublickey` Base64 PEM 缓存，同时保证离线冷启动 `0ms` 恢复皮肤站名称与预取 JSON。
3. **账号记录唯一标识（`AccountID`）与游戏角色 `UUID` 解耦 + 公私数据分离存储**：
   引入基于时间序 **UUIDv7** 的 **`AccountID`**（序列化为 `account:<uuid_v7>`），彻底解决“离线自定义 UUID 与正版/外置账号同角色 UUID 碰撞”问题；将公开元数据（`AccountMetadataStore` -> `config/accounts.json`）与敏感令牌/属性缓存（`AccountPrivateData` -> 采用 `ChaCha20-Poly1305` 分道混淆信封 `ProtectedPayload`）物理隔离。
4. **全账号统一 `--userType msa` 与全链路 `accessToken` 日志自动脱敏**：
   无论是微软正版、Yggdrasil 外置登录还是离线账号，`toAuthInfo()` 全部统一输出 `AuthInfo.USER_TYPE_MSA` (`"msa"`) 以适配现代 MC 1.18+ ~ 26.x 的多人联机与遥测检查；且任何 `Session` 实例化瞬间自动向全局 `Logger.registerAccessToken(accessToken)` 注册敏感令牌，配合进程监控器实时擦除日志泄露。

```text
HMCL 账号与外置登录核心源码拓扑 (Commit 3d690064adae4a08cc3ab4131531eb19d71fc857)
├── HMCLCore/src/main/java/org/jackhuang/hmcl/
│   ├── auth/
│   │   ├── Account.java / AccountID.java (UUIDv7) / AuthInfo.java / CharacterSelector.java
│   │   ├── OAuth.java / OAuthAccount.java          # PKCE S256 授权码流 + Device Code 轮询退避状态机
│   │   ├── authlibinjector/
│   │   │   ├── AuthlibInjectorServer.java          # ALI 响应头嗅探、末尾 '/' 归一化、元数据解析与缓存恢复
│   │   │   ├── AuthlibInjectorProvider.java        # 基于归一化 apiRoot 拼接 Yggdrasil 6 大标准端点
│   │   │   ├── AuthlibInjectorDnD.java             # authlib-injector:yggdrasil-server:<encoded> 拖拽协议解析
│   │   │   ├── AuthlibInjectorExtractor.java       # 双重检查锁 + saveSafely 原子释放内嵌 authlib-injector-<ver>.jar
│   │   │   ├── AuthlibInjectorArtifactInfo.java    # Jar Manifest (Implementation-Title / Version / Build-Number) 校验
│   │   │   └── AuthlibInjectorAccount.java         # 三路并发预取 + -javaagent / prefetched Base64 注入 + 离线缓存降级
│   │   ├── yggdrasil/
│   │   │   ├── YggdrasilService.java               # authenticate / validate / refresh / invalidate / uploadSkin
│   │   │   ├── YggdrasilAccount.java               # 多角色选择绑定、静默续期、密码重登原角色 UUID 校验
│   │   │   └── YggdrasilSession.java               # 会话持久化与 Logger.registerAccessToken 自动注册
│   │   ├── offline/
│   │   │   ├── OfflineAccountFactory.java          # OfflinePlayer:<name> UTF-8 MD5 (UUID v3) 标准生成算法
│   │   │   ├── OfflineAccount.java & Skin.java     # 5 类离线皮肤源 (内置 9 角色 / 本地 PNG / LittleSkin & CSL API)
│   │   │   └── YggdrasilServer.java                # 进程内随机端口微型 Yggdrasil HTTP 服务 + 4096-bit RSA 动态签名
│   │   └── microsoft/
│   │       ├── MicrosoftService.java               # Live -> XBL -> XSTS -> MC Login -> mcstore 触发 -> Profile/License 双检
│   │       └── MicrosoftAccount.java               # notAfter 校验续期与重登 WrongAccountException 防串号保护
│   ├── launch/DefaultLauncher.java                 # AuthInfo JVM 参数合并、Windows 32767 长度与本地字符集编码预检
│   └── util/skin/NormalizedSkin.java               # 1.7 旧版 64x32 皮肤镜像转 64x64 与像素级 Alex slim 自动判定
└── HMCL/src/main/java/org/jackhuang/hmcl/
    ├── setting/
    │   ├── Accounts.java                           # 全局/便携双域账号池、悬空外置账号级联清理、全错误码中文映射总表
    │   ├── AccountMetadataStore.java & AccountPrivateData.java & ProtectedPayload.java
    │   └── AuthlibInjectorServerList.java & AuthlibInjectorServerMetadataCache.java & AuthlibInjectorServers.java
    ├── game/LauncherHelper.java & OAuthServer.java # 启动期登录容错弹窗、29111-29115 本地回调服、[authlib-injector] stderr 过滤
    └── ui/account/                                 # AddAuthlibInjectorServerPane (HTTP 警告)、CreateAccountPane (10s 倒计时)、MicrosoftAccountLoginPane (免输码二维码)
```

---

### 1. 皮肤站 ALI（API Location Indication）嗅探协议、拖拽添加与双层元数据缓存机制

#### 1.1 `AuthlibInjectorServer.locateServer()` 协议补全、重定向跟随、ALI 解析与末尾 `/` 归一化铁律

* **上游源码定位**：
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/auth/authlibinjector/AuthlibInjectorServer.java:L35-L76` -> `AuthlibInjectorServer::locateServer`, `AuthlibInjectorServer::urlEqualsIgnoreSlash`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/auth/authlibinjector/AuthlibInjectorProvider.java:L16-L53` -> `getAuthenticationURL`, `getRefreshmentURL`, `getValidationURL`, `getProfilePropertiesURL`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/util/io/NetworkUtils.java:L74-L82, L267-L357` -> `NetworkUtils::addHttpsIfMissing`, `NetworkUtils::encodeLocation`, `NetworkUtils::resolveConnection`

* **核心机制拆解**：
  当玩家输入诸如 `littleskin.cn`、`https://littleskin.cn` 或 `https://littleskin.cn/api/yggdrasil` 时，`AuthlibInjectorServer.locateServer(String url)` 按如下五步状态机定位真实 Yggdrasil API Root：

```mermaid
sequenceDiagram
    participant U as "用户输入 / 拖拽 URI"
    participant L as "AuthlibInjectorServer.locateServer()"
    participant S as "皮肤站 Web / API 服务端"

    U->>L: 原始输入 (如 "littleskin.cn")
    L->>L: 1. NetworkUtils.addHttpsIfMissing()<br/>无 scheme 补 "https://" (// 开头补 "https:")
    L->>L: 2. WebURL.parseBrowserInput(url) 规范化编码
    L->>S: 3. GET 初始地址 (手动跟随 300..308 重定向，最多 20 跳)
    S-->>L: HTTP 200 + Header: X-Authlib-Injector-API-Location (可选)
    alt 存在 X-Authlib-Injector-API-Location 响应头
        L->>L: 4. WebURL.parse(ali, WebURL.of(conn.getURL()))<br/>基于重定向最终 URL 解析相对/绝对 ALI 地址
        alt !urlEqualsIgnoreSlash(current, absoluteAli)
            L->>S: 断开首连接，对 absoluteAli 发起第二次 GET (含重定向跟随)
            S-->>L: HTTP 200 + API Root 元数据 JSON
        end
    end
    L->>L: 5. 强制末尾斜杠归一化: if (!url.endsWith("/")) url += "/"
    L->>L: 解析并校验 JSON 非空，提取 serverName / links / non_email_login，保留完整原文
```

* **魔鬼细节 / 隐藏防崩点**：
  1. **非标服务端未编码 `Location` 重定向头的容错跟随（`NetworkUtils.java:L327-L357`）**：
     部分自建 Blessing Skin 站点在 Nginx 反代重定向时返回的 `Location` 头包含未做百分号编码的中文或空格字符，直接用标准库自动重定向会抛 `URISyntaxException`。HMCL 强制 `conn.setInstanceFollowRedirects(false)`，在 `resolveConnection()` 循环中手动拦截 `300 <= code <= 308 && code != 306 && code != 304`，用 `WebURL.of(conn.getURL()).resolve(newURL)` 宽容解析并限制最多 **20 次跳转**（`if (redirect > 20) throw new IOException("Too much redirects")`）。
  2. **ALI 响应头必须相对于「重定向落地后的最终 URL」解析，且须防止自指死循环（`AuthlibInjectorServer.java:L45-L53`）**：
     * 许多皮肤站首页 `http://skin.example.com` 会先 `301` 跳转到 `https://skin.example.com/portal/`，再返回相对头 `X-Authlib-Injector-API-Location: /api/yggdrasil` 或 `api/yggdrasil`。HMCL 使用 `WebURL.parse(ali, WebURL.of(conn.getURL()))` 以最终落地 URL 为 Base 解析相对路径；
     * 当玩家直接输入的就是 API Root URL 时，皮肤站依然会在 API Root 响应头里附带指向自身的 `X-Authlib-Injector-API-Location`！通过 `!urlEqualsIgnoreSlash(...)` 比对忽略末尾 `/` 后的等价性，可直接复用第一次连接的 Body 流，避免无意义的二次请求与死循环。
     * **源码级微瑕洞察（MorphCraft 移植时须修正）**：注意 `AuthlibInjectorServer.java:L47` 写的是 `!urlEqualsIgnoreSlash(webURL.toString(), absoluteAli.toString())`——它拿重定向**前**的 `webURL` 而非重定向**后**的 `conn.getURL()` 去和 `absoluteAli` 比较！如果用户输入 `http://example.com/api/yggdrasil/`，被 `301` 升级到了 `https://example.com/api/yggdrasil/` 且响应头带自指 ALI，因为 `http://` != `https://`，HMCL 会多发一次冗余请求。我们在 Rust 实现时应与**重定向落地后的最终 URL** 比对，且严格限制**最多执行 1 次 ALI 跳转**。
  3. **末尾强制带单个 `/` 的生死铁律——少一个 `/` 或多一个 `/` 引发的四重灾难**：
     * **灾难 ① 子路由拼接 `404`**：查看 `AuthlibInjectorProvider.java:L21-L48`，所有 Yggdrasil 接口均采用**无分隔符直拼**：`apiRoot + "authserver/authenticate"`、`apiRoot + "sessionserver/session/minecraft/profile/" + UUIDs.toCompactString(uuid)`。若 `apiRoot` 末尾少一个 `/`，会拼出 `.../api/yggdrasilauthserver/authenticate` 直接 `404`；若多一个 `/`（变为 `...//authserver/...`），部分严格匹配路径的 PHP/Nginx 反代或 CDN 签名网关会拒绝路由！
     * **灾难 ② 游戏内 `-javaagent` 路由重写与 `prefetched` 失配**：`authlib-injector` 在游戏 JVM `premain` 内同样按末尾带单斜杠的规范化 API Root 生成正则域名映射规则。
     * **灾难 ③ 相等性失配触发账号被当作“悬空账号”误删（极危！）**：`AuthlibInjectorServer.equals()`（`L221-L228`）与 `Accounts.getOrCreateAuthlibInjectorServer()`（`Accounts.java:L507-L515`）均使用 `this.url.equals(another.url)` 精确字符串匹配；而 `Accounts.java:L423` 注册了监听器 `getAuthlibInjectorServers().addListener(onInvalidating(Accounts::removeDanglingAuthlibInjectorAccounts))`（`L520-L528`）——一旦服务器 URL 末尾斜杠未统一归一化，列表匹配失灵会直接导致关联的外置账号被静默清除！因此归一化规则必须是**剥离尾部所有多余 `/` 后精准补齐唯一一个 `/`**（`format!("{}/", url.trim_end_matches('/'))`）。

---

#### 1.2 全局拖拽添加（`authlib-injector:yggdrasil-server:`）、协议安全盲区修复与 HTTP 明文告警

* **上游源码定位**：
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/auth/authlibinjector/AuthlibInjectorDnD.java:L19-L51` -> `parseUrlFromDragboard`, `dragOverHandler`, `dragDroppedHandler`
  * `HMCL/src/main/java/org/jackhuang/hmcl/ui/decorator/Decorator.java:L265-L267` -> 全局窗口根容器拖拽事件过滤器挂载
  * `HMCL/src/main/java/org/jackhuang/hmcl/ui/account/AddAuthlibInjectorServerPane.java:L44-L47, L118-L123, L190-L216` -> `AddAuthlibInjectorServerPane`, `lblServerWarning` (`account.injector.http`)
  * `HMCL/src/main/java/org/jackhuang/hmcl/ui/account/CreateAccountPane.java:L293-L312` -> `ALLOWED_LINKS`
  * `HMCL/src/main/java/org/jackhuang/hmcl/setting/AuthlibInjectorServers.java:L30-L81` -> `authlib-injectors.json` 随包预配机制

* **核心机制拆解**：
  1. **任意界面一键拖入响应**：HMCL 没有把拖拽监听局限在「账户设置页」，而是在整个窗口根装饰器 `Decorator.java:L265-L267` 上挂载了 `EventFilter`（`root.addEventFilter(DragEvent.DRAG_DROPPED, ...)`）。玩家无论停留在启动器主页还是实例页，从皮肤站网页直接拖入「启动器快速配置按钮」（携带文本 URI `authlib-injector:yggdrasil-server:https%3A%2F%2Flittleskin.cn%2Fapi%2Fyggdrasil`），立即唤起 `new AddAuthlibInjectorServerPane(url)` 并自动触发 `onAddNext()` 开始后台 ALI 嗅探！
  2. **两步确认向导与 HTTP 明文传输红字告警（`AddAuthlibInjectorServerPane.java:L96-L152, L199-L209`）**：
     **绝不“拖入即静默入库”**！嗅探成功后自动滑入第二页确认面板（展示解析出的皮肤站名称 `serverName` 与最终归一化 `apiRoot` URL），同时检查：
     ```java
     lblServerWarning.setVisible(serverBeingAdded.getUrl().startsWith("http://"));
     ```
     一旦最终落地的 API Root 是未加密的 `http://`（包括用户输了 `https://` 但被服务端降级重定向到 `http://` 的情况！），立即以醒目错误红字（`-fx-text-fill: -monet-error;`）展示 `account.injector.http`：**`警告：此服务器使用不安全的 HTTP 协议。你的密码在登录时会被明文传输。`**，必须经玩家点击“完成”后才写入配置。
  3. **私服整合包开箱预置机制（`AuthlibInjectorServers.java:L50-L81`）**：
     若启动器同级目录存在 `authlib-injectors.json`（格式 `{ "urls": ["https://..."] }`）且当前为首次初始化配置（`SettingsManager.isNewlyCreated()`），启动器会自动异步嗅探添加所有预置皮肤站，并将默认首选登录方式自动切换为外置登录（`authlibInjector`）。

* **魔鬼细节 / 隐藏防崩点（含上游安全盲区挖掘与修复）**：
  1. **上游 `url.split(":")` 未限分割次数导致的非编码拖拽失效隐患（`AuthlibInjectorDnD.java:L30-L33`）**：
     HMCL 写的是 `String[] urlElements = url.split(":"); if (urlElements.length == 3 && ...)`。这仅在第三段 URL 中的冒号被严格编码为 `%3A` 时才刚好切成 3 段；若某个自建皮肤站页面生成了未编码的 `authlib-injector:yggdrasil-server:https://skin.example.com:8443/api/yggdrasil`，`split(":")` 会切成 5 段导致拖拽静默无反应！MorphCraft 必须使用前缀剥离 `uri.trim().strip_prefix("authlib-injector:yggdrasil-server:")` 再执行 `percent_decode_str`！
  2. **上游 `locateServer()` 的非 HTTP 协议 `ClassCastException` 与 SSRF 防护盲区**：
     在 `AuthlibInjectorServer.java:L42` 中，HMCL 直接调用 `NetworkUtils.createHttpConnection(webURL)` 强转 `(HttpURLConnection) url.toURL().openConnection()`，**事前未调用 `NetworkUtils.isHttpUri(webURL)` 校验协议白名单**！若恶意网页诱导玩家拖入 `authlib-injector:yggdrasil-server:file%3A%2F%2F%2FC%3A%2F...` 或 `jar:...`，会直接抛出未捕获的 `ClassCastException`；若恶意公网域名通过 `302 Location` 或 `X-Authlib-Injector-API-Location` 指向 `http://169.254.169.254/...` 或内网管理后台还会构成盲 SSRF 探测。
     * **MorphCraft 安全加固红线**：
       * 初次输入、每一次 HTTP `30x` 重定向目标、以及 `X-Authlib-Injector-API-Location` 解析结果，**每一跳都必须强制校验 `scheme ∈ {"https", "http"}`**；
       * 当起始 URL 为公网域名时，禁止重定向或 ALI 跨域跳转至 `169.254.0.0/16`（云元数据链路本地地址）或环回地址 `127.0.0.0/8` / `::1`（除非用户最初显式输入的就是 `localhost` / 内网调试皮肤站）；
       * 响应体大小强制限制上限（如 **`256 KiB`**）与 `10s` 超时，防止恶意站点返回数 GB 无限流撑爆启动器内存！
  3. **皮肤站外链白名单防钓鱼（`CreateAccountPane.java:L294-L312`）与 SSL/DNS 污染精准诊断（`AddAuthlibInjectorServerPane.java:L164-L177`）**：
     * 皮肤站 `meta.links` 允许服务端自定义任意键值，HMCL 严格白名单过滤 `ALLOWED_LINKS = {"homepage", "register"}`，且打开外链前必须校验仅允许 `http://` 或 `https://`（严禁 `file://` / `cmd` 注入！）；
     * 国内部分移动/校园网会对小众皮肤站域名产生 DNS 抢答污染，触发 `SSLException` 且消息包含 `"No name matching"` 或 `"No subject alternative DNS name matching"`，HMCL 专门将其从普通证书过期错误中剥离，精准提示玩家 **`可能是 DNS 解析有误。请尝试更换 DNS 服务器或使用代理服务`**！

---

#### 1.3 皮肤站元数据解析与 `Config` / `Cache` 双层持久化架构

* **上游源码定位**：
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/auth/authlibinjector/AuthlibInjectorServer.java:L125-L185` -> `fetchMetadataResponse`, `refreshMetadata`, `setMetadataResponse`, `restoreMetadataCache`
  * `HMCL/src/main/java/org/jackhuang/hmcl/setting/AuthlibInjectorServerList.java:L28-L55` -> `LITTLE_SKIN_URL`, `createDefault`
  * `HMCL/src/main/java/org/jackhuang/hmcl/setting/AuthlibInjectorServerMetadataCache.java:L30-L155` -> `initialize`, `restore`, `store`

* **核心机制拆解与防崩细节**：
  1. **只提取 UI 必需字段，100% 原样保留原始 JSON 字节文本**：
     `setMetadataResponse()` 仅从 `meta` 对象安全提取 `serverName`（缺失时回退显示 `url`）、`links`、`feature.non_email_login`（默认 `false`），而将完整的 `metadataResponse` 原始字符串（含顶层 `skinDomains` 数组、`signaturePublickey` PEM 公钥及未来扩展字段）**一字不改地原样缓存**。这保证了传给 `-Dauthlibinjector.yggdrasil.prefetched` 的 JSON 绝不会因为启动器自身的强类型结构体反序列化再序列化而丢失未知字段！
  2. **`restoreMetadataCache` 与 `metadataRefreshed` 双标志位实现「冷启动零等待 + 会话期懒刷新 + 断网可降级」**：
     * 启动器冷启动时，从 `cache/authlib-injector-server-metadata.json` 调用 `restoreMetadataCache(rawJson, timestamp)` 恢复内存字段（若缓存 JSON 损坏则自动剔除该缓存条目不崩启动器，见单元测试 `AuthlibInjectorServerMetadataCacheTest::dropsMalformedMetadataEntry`），**但故意保持 `metadataRefreshed = false`**！
     * 这样侧边栏与账号卡片在 `0ms` 内即可渲染出“LittleSkin”等中文站名；随后 `Accounts.init()`（`Accounts.java:L438-L448`）在后台 I/O 线程池静默调用 `fetchMetadataResponse()`（发现 `!metadataRefreshed` 则拉取最新公钥与域名白名单并置 `metadataRefreshed = true`）；
     * 万一玩家处于断网环境，`fetchMetadataResponse()` 失败但内存中仍有启动时 `restoreMetadataCache()` 恢复的上次有效 `metadataResponse`，此时点击「跳过账户刷新」进入 `AuthlibInjectorAccount.playOffline()`（`L57-L67`）依然能拿到完整的缓存元数据顺利拉起单机游戏！

* **MorphCraft 吸纳落位方案**：
  * **落位 `crates/core-auth/src/yggdrasil/ali.rs` 与 `crates/core-db`**（登记 `THIRD_PARTY_NOTICES.md`：`AuthlibInjectorServer.java`、`AuthlibInjectorDnD.java`、`AuthlibInjectorServerMetadataCache.java`）：
    * 数据库新增 **`yggdrasil_servers` 表**（见本切片第 4 节 Schema 补强建议），初始化数据库时默认预置 **LittleSkin (`https://littleskin.cn/api/yggdrasil/`)**；
    * Tauri 前端全局顶层窗口监听拖拽文本/URI 事件（同时支持拖入 `authlib-injector:yggdrasil-server:...` 按钮文本与直接粘贴皮肤站首页链接），调用 `#[tauri::command] probe_yggdrasil_server(raw_input: String) -> Result<YggdrasilServerProbe, AuthError>` 返回归一化 `api_root`、`server_name`、`is_insecure_http: bool` 供前端弹窗二次确认。

---

### 2. `authlib-injector.jar` 托管演进、并发预取流水线与启动期 `-javaagent` 零抖动注入规范

#### 2.1 从运行时拉取到「编译期内嵌 + 按版本号原子释放 + 后台热更新」的防文件锁设计

* **上游源码定位**：
  * `HMCL/build.gradle.kts:L56-L68, L150` -> `downloadAuthlibInjector`（内置 `1.2.8` / build `56` / SHA-256 `9c7f4343e6c82034958ffb48c14a2cb0c85928be7283103ce17da00c6d5a7b10`）
  * `HMCL/src/main/java/org/jackhuang/hmcl/setting/Accounts.java:L492-L505` -> `Accounts::createAuthlibInjectorArtifactProvider`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/auth/authlibinjector/AuthlibInjectorExtractor.java:L19-L63` -> `getArtifactInfo`, `getArtifactInfoImmediately`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/auth/authlibinjector/AuthlibInjectorArtifactInfo.java:L13-L43` -> `AuthlibInjectorArtifactInfo::from`
  * `HMCL/src/main/java/org/jackhuang/hmcl/download/HMCLDownloadProvider.java:L149` -> `https://authlib-injector.yushi.moe` -> `{bmclRoot}/mirrors/authlib-injector`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/util/io/FileUtils.java:L507-L558` -> `FileUtils::saveSafely`

* **核心机制拆解与防崩细节**：
  1. **为什么 2025–2026 版 HMCL 选择直接内嵌 `authlib-injector-1.2.8.jar` 并按版本号分文件释放？**
     * **消灭外置登录首启断网痛点**：`authlib-injector.jar` 体积仅约 `210 KB` 且迭代极稳定（一两年才发一版）。将其在编译期经 SHA-256 严格校验后内置到启动器资源包中，使外置登录和离线换肤彻底摆脱首次启动时的网络依赖。
     * **彻底规避 Windows 文件占用锁（`ERROR_SHARING_VIOLATION / os error 32`）**：
       在 Windows 下，只要有一个游戏实例正在运行并通过 `-javaagent:<path>` 挂载了 Jar，操作系统就会锁定该 Jar 文件句柄禁止覆写或删除。`Accounts.java:L502-L504` 将目标文件名定为 **`dependencies/universal/authlib-injector-<version>.jar`**（带版本号！），配合 `AuthlibInjectorExtractor` 的 `synchronized (this)` 双重检查锁与 `FileUtils.saveSafely`（先写同目录隐藏临时文件 `.<filename>.tmp` 再 `Files.move(..., REPLACE_EXISTING)`）：
       * 平时启动时，`getArtifactInfoImmediately()` 通过 `JarFile` 校验本地文件 `META-INF/MANIFEST.MF`（核对 `Implementation-Title == "authlib-injector"`、`Implementation-Version` 与整型 `Build-Number`），合法则直接命中返回，**绝不重复写入触发已运行游戏的文件锁冲突**；
       * 当启动器升级携带了新版 `authlib-injector-1.2.9.jar`（或在线热更新拉取到新 `build_number`）时，新文件以独立文件名并存落盘，哪怕后台正挂着旧游戏进程锁定 `1.2.8` 也 **100% 零冲突完成热升级**！
  2. **MorphCraft 融合增强策略（「内置保底基线 + 后台双源静默热更」）**：
     我们既吸纳 2026 HMCL 的**编译期内嵌保底**（通过 `build.rs` / `include_bytes!` 内置经 SHA-256 锁定的 `authlib-injector-1.2.8.jar`，断网 100% 可用），又保留后台空闲时的**非阻塞双源竞速热检查**（优先请求 `https://bmclapi2.bangbang93.com/mirrors/authlib-injector/artifact/latest.json`，回退官方 `https://authlib-injector.yushi.moe/artifact/latest.json`）：仅当远端 `build_number > local_max_build_number` 时，流式下载并强校验 `checksums.sha256` 后原子落盘为 `store/caches/authlib-injector/authlib-injector-{version}-b{build_number}.jar`；旧版本文件在启动器冷启动无游戏运行时顺手尝试清理（遇到 `os error 32` 静默忽略下次再清）。

---

#### 2.2 三路并发预取与 `-Dauthlibinjector.yggdrasil.prefetched` 零抖动 JVM 参数注入

* **上游源码定位**：
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/auth/authlibinjector/AuthlibInjectorAccount.java:L70-L129` -> `AuthlibInjectorAccount::inject`, `AuthlibInjectorAuthInfo::getLaunchArguments`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/launch/DefaultLauncher.java:L346-L356` -> `DefaultLauncher::generateCommandLine`
  * `HMCL/src/main/java/org/jackhuang/hmcl/game/LauncherHelper.java:L970` -> `HMCLProcessListener::onLog`

* **核心机制拆解**：
  1. **启动前三路并发流水线（`AuthlibInjectorAccount.java:L70-L106`）**：
     点击启动触发 `account.logIn()` 时，`inject()` 通过 `CompletableFuture.supplyAsync` 同时并发执行三件事：
     * 任务 A：`server.fetchMetadataResponse()`（拉取或复用当前会话已刷新的皮肤站 API Root 元数据 JSON）；
     * 任务 B：`downloader.getArtifactInfo()`（确保本地 `authlib-injector-<ver>.jar` 已释放并通过 Manifest 校验）；
     * 主线程：`super.logIn()`（执行 Yggdrasil `/validate` 并在过期时 `/refresh` 令牌）。
     三路汇聚将启动前认证耗时压缩至单次 RTT。
  2. **精确注入的三项 JVM 启动参数（`AuthlibInjectorAccount.java:L122-L128`）**：
     ```java
     new Arguments().addJVMArguments(
         "-javaagent:" + artifact.location().toString() + "=" + server.getUrl(),
         "-Dauthlibinjector.side=client",
         "-Dauthlibinjector.yggdrasil.prefetched=" + Base64.getEncoder().encodeToString(prefetchedMeta.getBytes(UTF_8))
     );
     ```
     * **`-javaagent:<jar_path>=<normalized_api_root>`**：挂载字节码转换器并传入末尾带 `/` 的归一化 API Root；
     * **`-Dauthlibinjector.side=client`**：显式告知 Agent 当前为客户端环境，跳过服务端专用的类扫描钩子以加速启动；
     * **`-Dauthlibinjector.yggdrasil.prefetched=<Standard_Base64>`**：使用 **RFC 4648 标准无换行 Base64**（非 URL-Safe Base64，也非 MIME 76 列换行 Base64！）编码 UTF-8 API Root 原始 JSON。若不传此参数，Minecraft 进程拉起瞬间 `authlib-injector` 必须在 `premain` 里同步阻塞发一次 HTTP 请求拉取皮肤站公钥，一旦此时皮肤站偶发 `502` 或连接超时，整个游戏会在出窗口前直接崩溃退出！注入 `prefetched` 后，游戏进程 `premain` 阶段 **0 网络请求直接内存解码启动**！
  3. **隐藏细节：`[authlib-injector]` 日志默认走 `stderr` 的误报红字抑制（`LauncherHelper.java:L970`）**：
     ```java
     Log4jLevel level = isErrorStream && !log.startsWith("[authlib-injector]") ? Log4jLevel.ERROR : null;
     ```
     `authlib-injector` 在 `premain` 初始化阶段（此时游戏 Log4j2 尚未初始化）会把所有正常的 `[authlib-injector] [INFO]` 日志输出到子进程的 **`stderr`（标准错误流）**！如果启动器粗暴地把所有 `stderr` 行标为 `ERROR` 红色，玩家的实时日志控制台一启动就会刷满刺眼的红字误以为外置登录报错！MorphCraft 的 `core-launcher` 日志管道必须复刻此规则：对 `[authlib-injector]` 开头的 `stderr` 行解析其内部 `[INFO]` / `[WARNING]` / `[SEVERE]` 级别，绝不一刀切标为 `ERROR`！

---

#### 2.3 Windows 下 `-javaagent:<path>=<api_root>` 遇 `=` 号、中文与空格路径的三大致命深坑与越级根治方案

* **上游源码定位**：
  * `HMCL/src/main/java/org/jackhuang/hmcl/Launcher.java:L131-L133` -> `Metadata.HMCL_LOCAL_HOME.toString().indexOf('=') >= 0` -> `fatal.illegal_char`
  * `HMCL/src/main/resources/assets/lang/I18N_zh_Hans.properties:L445` -> `fatal.illegal_char` 文案
  * `HMCL/src/main/java/org/jackhuang/hmcl/game/LauncherHelper.java:L212-L215` -> `file.toAbsolutePath().toString().indexOf('=') >= 0` 放弃挂载 Agent
  * `HMCL/src/main/java/org/jackhuang/hmcl/game/HMCLGameLauncher.java:L187-L189` -> `agentPath.toString().contains("=")` 抛错放弃
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/launch/DefaultLauncher.java:L873-L880` -> Windows `32767` 命令行长度与 `SystemInfo.NATIVE_CHARSET.newEncoder().canEncode(command)` 校验

* **魔鬼细节拆解与 MorphCraft 越级根治算法**：
  1. **致命深坑 A：路径含 `=` 号导致 JVM `-javaagent` C++ 解析器一刀切错位崩溃**！
     * **底层根因**：翻阅 OpenJDK HotSpot C++ 源码（`src/hotspot/share/runtime/arguments.cpp`），JVM 解析 `-javaagent:jarpath[=options]` 时直接调用 **`strchr(tail, '=')` 按第一个等号硬切**，且**没有任何转义机制**！如果玩家把启动器放在 `D:\=MC=\MorphCraft\`，拼出的参数变成 `-javaagent:D:\=MC=\...\authlib-injector-1.2.8.jar=https://littleskin.cn/api/yggdrasil/`，JVM 会把 `D:\` 当作 Jar 文件路径打开，当场报 `Error opening zip file or JAR manifest missing : D:\` 秒崩！
     * **HMCL 的妥协局限**：HMCL 只是在启动器打开时检测路径含 `=` 弹窗警告“你将无法使用外置登录账户以及离线登录更换皮肤功能”（`Launcher.java:L131`），并未在代码层真正帮玩家绕过。
     * **MorphCraft 三级无感自愈算法（`crates/core-launcher/src/agent_path.rs`）**：
       * **第 1 级（同盘相对路径消解）**：游戏子进程的 `current_dir` 固定为实例运行目录 `game_dir`（如 `D:\=MC=\launcher_data\instances\<id>\.minecraft`），而 Agent 位于 `D:\=MC=\launcher_data\store\caches\authlib-injector\authlib-injector-1.2.8.jar`。由于含有 `=` 的公共前缀 `D:\=MC=\launcher_data\` 在计算相对路径 `pathdiff::diff_paths(agent_path, game_dir)` 后被**完全抵消**为 `..\..\..\store\caches\authlib-injector\authlib-injector-1.2.8.jar`（纯 ASCII 且不含 `=`！），直接传入相对路径即可零开销完美启动！
       * **第 2 级（Windows `GetShortPathNameW` 8.3 短路径消解）**：若 `custom_game_dir` 与 `store` 跨盘且 `store` 路径含 `=` 或超 `CP_ACP` 编码范围字符，调用 Win32 API `GetShortPathNameW`；若所在 NTFS 分区启用了 8.3 短文件名且返回路径不含 `=` 且全 ASCII，直接采用短路径。
       * **第 3 级（终极纯 ASCII 无等号跳板目录副本兜底）**：由于现代 Windows 11 非系统盘默认常禁用 8.3 短文件名，若前两级仍含 `=` 或无法被目标 Java 编码，自动选择不含 `=` 且纯 ASCII 的系统公共临时目录（依次探测 `std::env::temp_dir()` -> `C:\Users\Public\AppData\Local\Temp\MorphCraft\agents` -> `%SystemDrive%\ProgramData\MorphCraft\agents`），按字节大小+SHA256 幂等复制一份 `authlib-injector-1.2.8.jar` 并指向该跳板路径——**实现任何奇葩路径下 100% 零报错外置登录**！
  2. **致命深坑 B：Java 8 在 Windows 下 `instrument.dll` 仅支持系统 ANSI 代码页（`CP_ACP`）导致的生僻字/跨语种路径崩溃**：
     Java 8 的 `libinstrument` 在 Windows 上通过窄字符 `char*`（按系统当前非 Unicode 语言代码页，简中系统为 `GBK`，英文系统为 `Windows-1252`）加载 `-javaagent` Jar！如果英文版 Windows 玩家路径含中文 `D:\我的世界\`，或简中 Windows 玩家用户名含日文假名/生僻汉字/Emoji（不在 `GBK` 编码表内），即使 `CreateProcessW` 传入了宽字符 UTF-16，Java 8 内部窄化转换时也会变成 `?` 报 `Error opening zip file`！
     * **MorphCraft 防护**：当目标 `java_major_version < 18`（JEP 400 UTF-8 by Default 之前）且在 Windows 下时，用 Win32 `WideCharToMultiByte(CP_ACP, WC_NO_BEST_FIT_CHARS, ..., &used_default_char)` 检测 `-javaagent` 路径是否能无损往返系统 ANSI 代码页；一旦 `used_default_char == TRUE`，立即自动触发上述「相对路径 -> 8.3 短路径 -> 纯 ASCII 跳板目录」三级消解！
  3. **致命深坑 C：含空格路径的引号包裹禁区**：
     当通过 Rust `tokio::process::Command::arg(format!("-javaagent:{}={}", safe_jar_path, api_root))` 传参时，**整个字符串是一个完整的 `argv` 元素**（Windows `CreateProcessW` 底层自动将其编码为 `"-javaagent:C:\Program Files\...\authlib-injector.jar=https://..."`）；**严禁画蛇添足写成 `-javaagent:"C:\Program Files\..."=https://...`**，否则 JVM 在 `:` 后读到字面量 `"` 会导致文件打开失败！

---

### 3. Yggdrasil 状态机、离线 UUID v3 & 零 Mod 内置皮肤服务、微软 OAuth2 国内填坑全解

#### 3.1 Yggdrasil 多角色选择、启动前四态静默续期状态机与公私凭据隔离

* **上游源码定位**：
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/auth/yggdrasil/YggdrasilAccount.java:L36-L153` -> 构造登录多角色分支、`logIn()`, `logInWithPassword()`, `playOffline()`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/auth/yggdrasil/YggdrasilService.java:L59-L216` -> `authenticate`, `refresh`, `validate`, `invalidate`, `handleAuthenticationResponse`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/auth/yggdrasil/YggdrasilSession.java:L29-L115` -> `Logger.registerAccessToken`, `toAuthInfo`
  * `HMCL/src/main/java/org/jackhuang/hmcl/game/LauncherHelper.java:L780-L814` -> `LauncherHelper::logIn`
  * `HMCL/src/main/java/org/jackhuang/hmcl/ui/account/CreateAccountPane.java:L433-L443, L528-L622` -> `requiresEmailAsUsername`, `DialogCharacterSelector`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/auth/AccountID.java:L23-L54` & `HMCL/src/main/java/org/jackhuang/hmcl/setting/ProtectedPayload.java:L68-L254`

* **核心机制拆解**：

```mermaid
stateDiagram-v2
    [*] --> Authenticate: 首次添加账号 POST /authserver/authenticate<br/>(clientToken = 随机32位无横杠UUID, requestUser = true)
    Authenticate --> SingleRole: selectedProfile != null
    Authenticate --> EmptyRole: selectedProfile == null && availableProfiles 为空
    Authenticate --> MultiRole: selectedProfile == null && availableProfiles.size >= 1
    EmptyRole --> [*]: 抛 NoCharacterException ("该账户没有角色")
    MultiRole --> BindCharacter: 挂起唤起 CharacterSelector 弹窗 (带32x32皮肤头像)<br/>选定后 POST /authserver/refresh 携带 selectedProfile
    MultiRole --> [*]: 用户取消弹窗 -> NoSelectedCharacterException (静默关闭不报错)
    BindCharacter --> Ready: 二次核验返回 selectedProfile.id == 所选 id
    SingleRole --> Ready

    state "启动前静默校验与容错流转 (LauncherHelper.logIn)" as LaunchFlow {
        Ready --> Validate: POST /authserver/validate {accessToken, clientToken}
        Validate --> LaunchGame: HTTP 204 空响应 (有效)
        Validate --> Refresh: 返回 ForbiddenOperationException (validate 返回 false)
        Refresh --> LaunchGame: POST /authserver/refresh {selectedProfile: null} 成功<br/>且校验返回 profile.id 未被篡改
        Refresh --> PasswordDialog: 返回 ForbiddenOperationException -> CredentialExpiredException
        PasswordDialog --> LaunchGame: 用户重输密码 -> authenticate + 按原持久化 profileID<br/>在 availableProfiles 中自动匹配并 refresh 绑定
        PasswordDialog --> DeletedErr: availableProfiles 中已无原 profileID -> CharacterDeletedException
        Validate --> OfflineFallbackDialog: 网络超时 / SSL / 502 (ServerDisconnectException)
        Refresh --> OfflineFallbackDialog: 网络超时 / SSL / 502 (ServerDisconnectException)
        OfflineFallbackDialog --> Validate: 用户点击 [再次刷新账户]
        OfflineFallbackDialog --> LaunchGame: 用户点击 [跳过账户刷新] -> playOffline()<br/>复用缓存令牌 + 磁盘缓存 prefetchedMeta 离线直启！
    }
```

* **魔鬼细节 / 隐藏防崩点**：
  1. **`feature.non_email_login` 动态切换表单校验（`CreateAccountPane.java:L433-L443, L528-L535`）**：
     标准 Yggdrasil 默认要求邮箱登录，但 LittleSkin / Blessing Skin 支持玩家开启“使用角色名直接登录”（此时服务端在对应的单一角色上自动填入 `selectedProfile` 返回）。当且仅当皮肤站元数据声明 `"feature.non_email_login": true` 时，前端放行不含 `@` 的纯角色名输入；否则在输入期即时提示需填邮箱，避免无效请求触发皮肤站频率限制（Rate Limit）。
  2. **`clientToken` 一致性护栏与重输密码时的「原角色 UUID 锚定」**：
     * `YggdrasilService.handleAuthenticationResponse()`（`L196-L197`）强制断言响应中的 `clientToken` 与请求发送的 `clientToken` 完全相等，防御劣质自建站漏回显 `clientToken` 导致后续 `validate`/`refresh` 永远失效；
     * 令牌彻底过期触发 `ClassicAccountLoginDialog` 让玩家重输密码时，`YggdrasilAccount.logInWithPassword()`（`L117-L144`）**绝不再弹一次多角色选择框**！因为该账号卡片可能已被某个游戏实例绑定（`bound_account_id`）且关联着特定单机存档背包，必须按账号创建时锁定的 `this.profileID` 去 `availableProfiles` 中精确寻回原角色并自动 `refresh` 绑定；若原角色已在网页端被删，明确抛出 `CharacterDeletedException`（`该角色已被删除`）。
  3. **皮肤站 502 宕机时的单机救命通道（`LauncherHelper.java:L790-L812` & `AuthlibInjectorAccount.java:L57-L67`）**：
     周末高峰期公益皮肤站偶发宕机不可达（抛 `ServerDisconnectException`）时，HMCL 严禁一棍子打死不让玩家玩单机！弹窗提供 **`[跳过账户刷新]`** 按钮调用 `playOffline()`：只要本地已释放 `authlib-injector.jar` 且磁盘元数据缓存中有上次保存的 `prefetchedMeta`，即可携带旧 `accessToken` 与 Base64 `prefetched` 无缝启动进入单机存档（同时在文案中清晰告知：令牌若已过期将无法进入开启在线验证的联机服务器）。

---

#### 3.2 离线账号 UUID v3 标准公式、非标名称 10s 倒计时防呆与「进程内 `YggdrasilServer` + 4096-bit RSA 签名」零 Mod 换肤黑科技

* **上游源码定位**：
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/auth/offline/OfflineAccountFactory.java:L70-L72` -> `OfflineAccountFactory::getUUIDFromUserName`
  * `HMCL/src/main/java/org/jackhuang/hmcl/ui/account/CreateAccountPane.java:L60, L242-L250, L475-L503` -> `USERNAME_CHECKER_PATTERN`, 10s 倒计时确认、高级自定义 UUID
  * `HMCL/src/main/java/org/jackhuang/hmcl/ui/account/AccountListPage.java:L38-L56` & `HMCL/src/main/java/org/jackhuang/hmcl/setting/Accounts.java:L361-L386` -> 海外地区正版门控 `RESTRICTED`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/auth/offline/OfflineAccount.java:L83-L162` -> `logInWithoutSkin`, `OfflineAuthInfo::getLaunchArguments`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/auth/offline/YggdrasilServer.java:L26-L233` & `HMCLCore/src/main/java/org/jackhuang/hmcl/util/KeyUtils.java:L11-L27`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/auth/offline/Skin.java:L32-L280` & `HMCLCore/src/main/java/org/jackhuang/hmcl/util/skin/NormalizedSkin.java:L35-L140`
  * `HMCL/src/main/java/org/jackhuang/hmcl/ui/terracotta/TerracottaPage.java:L62-L66` -> P2P 联机强制 `setDisableOfflineSkin()`

* **核心机制拆解与防崩细节**：
  1. **字节级兼容 MC 服务端的离线 UUID v3 生成算法与自定义 UUID 存档迁移**：
     ```java
     // OfflineAccountFactory.java:L70-L72
     public static UUID getUUIDFromUserName(String username) {
         return UUID.nameUUIDFromBytes(("OfflinePlayer:" + username).getBytes(StandardCharsets.UTF_8));
     }
     ```
     * **算法本质**：并非带 Namespace UUID 的标准 RFC 4122 v3，而是与 Mojang 服务端 `UUIDUtil.createOfflinePlayerUUID` 完全一致的 **Raw MD5 -> Version 3 位掩码修正**：计算 `"OfflinePlayer:" + username` 的 UTF-8 字节数组 16 字节 MD5 摘要 `digest`，执行 `digest[6] = (digest[6] & 0x0f) | 0x30`（置 Version = 3）与 `digest[8] = (digest[8] & 0x3f) | 0x80`（置 Variant = RFC 4122 IETF）后拼成 128-bit UUID！在 Rust 中只需 `md5` + `uuid::Builder::from_md5_bytes(md5_digest).into_uuid()` 即可 100% 精确复现！
     * **自定义 UUID 高级折叠栏**：允许老玩家手动粘贴旧启动器生成的异构 UUID 覆盖默认 v3 值，避免换用 MorphCraft 后单机世界玩家背包和进度清零；当未填写时输入框 `placeholder` 实时动态预览当前名字计算出的 v3 UUID。
     * **非标离线名（中文/空格/超 16 字符）软拦截策略**：校验 `^[A-Za-z0-9_]{1,16}$` 不通过时不直接禁用按钮（照顾极少数单机中文名老存档），而是弹出 **10 秒强制倒计时阅读警告**，明确提示进服被拒与 Mod 崩溃风险。
  2. **无需安装 CustomSkinLoader 模组的纯原版离线换肤引擎（进程内临时 `YggdrasilServer`）**：
     当离线账号配置了非默认皮肤（支持内置 9 款官方皮肤、本地 PNG 皮肤+披风、LittleSkin CSL 接口 `https://littleskin.cn/csl/{username}.json`、或任意 Blessing Skin CSL 地址）时：
     * **1.7 老皮肤自动升维与细手臂像素智能识别（`NormalizedSkin.java:L35-L140`）**：校验宽度 `w % 64 == 0` 且 `w == h` 或 `w == h * 2`（支持高清皮肤！）；若为 `64x32` 老格式，自动水平翻转镜像复制右腿/右臂 UV 像素区补齐 `64x64` 左腿/左臂；并通过扫描手臂外侧 2 像素列 `(50,16,2,4)`、`(54,20,2,12)`、`(42,48,2,4)`、`(46,52,2,12)` 是否存在透明像素（`alpha != 0xFF`）或四块全为纯黑 `0xFF000000`（兼容无透明通道导出图），**全自动精准识别 `slim` (Alex 3px 细臂) 与 `wide` (Steve 4px 宽臂)**！
     * **进程内 `http://localhost:<ephemeral_port>` 签名伪装**：`OfflineAuthInfo.getLaunchArguments()` 启动绑定随机空闲端口 `0` 的内存级 `YggdrasilServer`，由 `KeyUtils.generateKey()` 生成 **4096-bit RSA 密钥对**（注意 PEM 输出使用 **76 列 `\n` LF 换行** 的 `Base64.getMimeEncoder(76, new byte[]{'\n'})`），在 `GET /` 返回 `signaturePublickey` 与 `skinDomains: ["127.0.0.1", "localhost"]`，对 `/sessionserver/session/minecraft/profile/<compact_uuid>` 返回的 `textures` Base64 属性执行 **`SHA1withRSA` 私钥签名**，再向游戏注入 `-javaagent:<authlib-injector.jar>=http://localhost:<port>` + `-Dauthlibinjector.side=client`！如此一来，哪怕是 **100% 纯净原版客户端（1.7.10 ~ 26.x）不装任何皮肤 Mod** 也能加载高清本地皮肤与披风！
  3. **两个极易踩雷的离线本地皮肤自动熔断边界（重中之重！）**：
     * **边界 ① 启动后即刻关闭启动器或导出独立脚本时必须禁用（`OfflineAccount.java:L136`, `HMCLGameInstance.java:L625`）**：若用户设置“游戏启动后立即退出启动器”或导出 `.bat`/`.ps1`/`.sh` 脚本，启动器进程退出会导致 `localhost:<port>` 瞬间失效，因此 `if (!options.isDaemon()) return null;` 自动退化为普通无 Agent 离线启动。
     * **边界 ② P2P 异地局域网联机时必须强制禁用离线本地 `YggdrasilServer`（`TerracottaPage.java:L63-L65` -> `launcherHelper.setDisableOfflineSkin()`）**！
       这是一个极其隐蔽的跨模块防崩点：当玩家使用 EasyTier / Terracotta 进行局域网联机时，如果房主或访客的离线账号挂载了指向各自本机 `http://localhost:<port>`（且各自内存随机生成不同 4096-bit RSA 公钥！）的 `authlib-injector`，游戏内的 `SessionService` 会尝试跨机校验或访问对方的 `localhost` 纹理 URL，导致皮肤签名验证失败甚至联机握手异常！因此在 **MorphCraft `core-p2p` 联机大厅拉起游戏时，离线账号必须自动旁路本地 `YggdrasilServer` 注入**！

---

#### 3.3 微软正版 OAuth2 双流切换、XGP 权益隐式激活与国内 8 大高频报错精准归因矩阵

* **上游源码定位**：
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/auth/OAuth.java:L23-L200` -> `authenticateAuthorizationCode` (PKCE S256), `authenticateDevice` (轮询与 `slow_down` 退避), `refresh`, `handleErrorResponse` (`AADSTS70000`)
  * `HMCL/src/main/java/org/jackhuang/hmcl/game/OAuthServer.java:L29-L216` -> 本地端口池 `29111..=29115`、CSRF `state` 校验、`1000ms` 延迟停服
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/auth/microsoft/MicrosoftService.java:L83-L250, L302-L335` -> 6 步认证链、`mcstore` XGP 激活、`/minecraft/profile` `404` 二分诊断、`XboxAuthorizationException`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/auth/microsoft/MicrosoftAccount.java:L79-L118` -> `logIn()`, `logInWhenCredentialsExpired()` (`WrongAccountException`)
  * `HMCL/src/main/java/org/jackhuang/hmcl/ui/account/MicrosoftAccountLoginPane.java:L196-L226` -> `?otc=` 免输码手机扫码二维码生成
  * `HMCL/src/main/java/org/jackhuang/hmcl/setting/Accounts.java:L531-L567` -> `Accounts::localizeErrorMessage`

* **核心机制拆解与国内网络环境填坑精粹**：
  1. **「本地端口池 PKCE 浏览器流」与「`?otc=` 免输码二维码 Device 流」无缝双模切换**：
     * **默认浏览器授权码流（`OAuth.java:L67-L99`, `OAuthServer.java:L166-L180`）**：依次尝试在 `localhost` 绑定端口池 **`[29111, 29112, 29113, 29114, 29115]`**（需要在 Azure App Registration 预先注册这 5 个 `http://localhost:<port>/auth-response` Redirect URI，防止单个端口被占用导致登录失败），生成 32 字节随机 `state` 与 64 字节 `code_verifier`（`SHA-256` Base64URL 无 Padding `S256` PKCE），并**强制附带 `prompt=select_account`**（防止 Windows 浏览器用系统绑定的错误微软号秒级静默自动回调，让玩家根本没机会切号！）。收到回调校验 `state` 一致后返回跟随启动器主题配色的成功页，并在独立线程 `sleep(1000ms)` 后再关闭 HTTP 服务以确保浏览器完整收完响应渲染。
     * **手机扫码免代理兜底流（`MicrosoftAccountLoginPane.java:L196-L212`）**：国内许多玩家电脑未挂代理打不开 `login.live.com`，但手机切 5G 流量可以秒开微软验证页！切换至「扫描二维码登录」（Device Code Flow）时，HMCL 检测若 `verification_uri` 为 `"https://www.microsoft.com/link"`，自动拼接 **`"https://www.microsoft.com/link?otc=" + userCode`** 编码为矢量 SVG 二维码——**玩家用手机微信/系统相机一扫直接自动填好 8 位验证码，免手动抄写一键授权**！轮询严格处理 `slow_down`（每次动态累加 `+5000ms` 间隔）及 `min(expiresIn, 900s)` 超时保护。
  2. **XGP (Xbox Game Pass) 会员「隐式权益下发触发」与「404 二分法」防误报（`MicrosoftService.java:L146-L162, L221-L243`）**：
     * **隐藏大坑（`GitHub#2979`）**：新开通 PC Game Pass (XGP) 的玩家如果从未打开过官方 Minecraft Launcher，直接拿 MC Access Token 请求 `GET /minecraft/profile` 会一直报 `404`（未购买）！必须在请求 `/minecraft/profile` **之前**，先调用一次 **`GET https://api.minecraftservices.com/entitlements/mcstore`**（哪怕完全不解析其返回体，仅断言 `HTTP 200`）——该接口在 Mojang 后端具有**同步检查微软商店 XGP 订阅并即时签发 MC Java 版临时许可证**的隐藏副作用！
     * **`/minecraft/profile` 返回 `HTTP 404` 时的精准二分诊断**：当 `/minecraft/profile` 仍返回 `404` 时，绝不能直接提示“你没买游戏”！HMCL 立即追发一次 **`GET https://api.minecraftservices.com/entitlements/license`** 检查返回的 `items[]` 是否存在 `name == "game_minecraft"`：
       * **存在 `game_minecraft`** -> 抛出 **`MinecraftJavaEditionProfileNotFoundException`**：玩家**已经买了游戏（或 XGP 权益已生效），只是还没取游戏名创建 Java 版档案**！精准给出 `minecraft.net/msaprofile/mygames/editprofile` 直链引导设名；
       * **不存在 `game_minecraft`** -> 抛出 **`MinecraftJavaEditionLicenseNotFoundException`**：确实无购买记录（或登错了微软账号 / XGP 已到期）。
  3. **过期重登防串号护栏（`MicrosoftAccount.java:L102-L106`）**：
     对已有微软账号执行“重新登录刷新凭证”时，严格核验 `Objects.equals(this.profileID, acquiredSession.profile().id())`；若玩家在浏览器里误登了小号，立即抛 `WrongAccountException` 拦截，严防覆盖原账号 UUID 导致实例存档绑定错乱。
  4. **微软正版登录国内 8 大高频报错精准识别与引导总表**：

     | 阶段 / 接口 | 精确错误码 / 异常特征 | 真实根因拆解 | 玩家可操作中文引导策略 |
     | :--- | :--- | :--- | :--- |
     | **Xbox Live / XSTS** | `HTTP 400` (`XBox400Exception`) | **国内极高频暗坑**：玩家在微软网页端用了「邮箱验证码 / 手机短信免密 / Passkey」登录，签发的 RPS Ticket 不被 Xbox Live `d=<token>` 接受 | 明确提示：**“请在微软登录页面选择【使用密码登录】，不要使用邮箱验证码或其他免密方式”** |
     | **XSTS `/xsts/authorize`** | `HTTP 401` + `XErr = 2148916238` 或 `DisplayClaims.xui` 为空 (`NoXuiException`) | 微软账号出生日期未满 18 岁且未加入微软家庭组 | 提供微软账户生日修改页直链（改满 18 岁）或家庭组管理说明 |
     | **XSTS `/xsts/authorize`** | `HTTP 401` + `XErr = 2148916233` | 该微软账号从未初始化 Xbox Live 档案 | 引导前往 `minecraft.net/msaprofile/mygames/editprofile` 自动初始化 Xbox 与 MC 档案 |
     | **XSTS `/xsts/authorize`** | `HTTP 401` + `XErr = 2148916235` | 账号注册国家/地区不受 Xbox Live 服务支持 | 提示前往微软账户个人信息页检查并调整国家/地区设置 |
     | **XSTS `/xsts/authorize`** | `HTTP 401` + `XErr = 2148916227` | 账户已被 Xbox Live 封禁 | 提供 `enforcement.xbox.com` 官方封禁记录查询直链 |
     | **MC `/minecraft/profile`** | `HTTP 404` 且 `/entitlements/license` **含** `game_minecraft` | 已购买正版或拥有有效 XGP 会员，但**尚未设置 Java 版角色名** | 提示“你已拥有游戏但尚未创建游戏角色档案”，一键跳转官网设名页 |
     | **MC `/minecraft/profile`** | `HTTP 404` 且 `/entitlements/license` **不含** `game_minecraft` | 当前登录的微软号未购买游戏或 XGP 已过期/登错号 | 提示检查是否登错微软号，附购买直链与 XGP 档案激活提示 |
     | **OAuth `/token` & TLS** | `invalid_grant` (`AADSTS70000`) / 本地时钟偏差导致 TLS 或 JWT 失败 | Refresh Token 过期吊销；或主板电池没电导致本机时间偏差 > 5 分钟 | `AADSTS70000` 自动转弹窗重登；注意 `notAfter` 必须用 **`expires_in * 1000 + local_now`** 相对计算防本地时钟偏移死循环，且在 TLS/401 报错时比对响应头 `Date` 与本机时间，偏差 `> 300s` 直接高亮提示同步系统时间！ |

* **MorphCraft 吸纳落位方案**：
  * **落位 `crates/core-auth` 全模块架构**（登记 `THIRD_PARTY_NOTICES.md`：`AuthlibInjectorServer.java`、`AuthlibInjectorAccount.java`、`YggdrasilService.java`、`YggdrasilAccount.java`、`OfflineAccountFactory.java`、`auth/offline/YggdrasilServer.java`、`NormalizedSkin.java`、`MicrosoftService.java`、`OAuth.java`）：
    1. 对接 `SPECIFICATION.md` 第 4.2.1 节 **`AppSecrets` 编译期/运行期双层 Client ID 机制**：
       * 若玩家/极客在设置中填入了自定义 Azure `Client ID`（且该 Client ID 未配置 `29111..=29115` 本地回调端口），优先引导使用**零 Redirect URI 配置门槛的「手机扫码 / Device Code Flow」**（天然支持 `?otc=` 自动填码二维码！），同时保留标准 `http://localhost:29111..29115/auth-response` PKCE 浏览器流支持。
    2. **敏感凭据分级安全存储**：
       * 桌面常规安装模式下，将 `Microsoft` 的 `refresh_token`、`access_token` 以及 `Yggdrasil` 的 `access_token`、`client_token` 以 `account_id` 为键存入操作系统原生凭据保险箱（`keyring` crate：Windows Credential Manager / macOS Keychain / Linux Secret Service）；
       * 针对 U 盘随身携带的 **纯绿色便携模式（Portable Mode）** 或 Linux 无桌面 Keyring 环境，吸纳 2026 HMCL `ProtectedPayload` 的设计思想，使用基于 `ChaCha20-Poly1305`（或设备可选主密码派生的 `Argon2id + ChaCha20-Poly1305`）的加密信封落地至 `launcher_data/credentials.enc`，绝不在 `db.sqlite` 或日志中裸存任何明文 Token！
    3. **统一 Rust 认证门面 Trait 设计（`crates/core-auth/src/lib.rs`）**：
       ```rust
       pub struct LaunchAuthPayload {
           pub player_name: String,
           pub player_uuid: Uuid,       // 序列化为 32 位无横杠 hex 注入 ${auth_uuid}
           pub access_token: Zeroizing<String>, // 自动注册至全局日志脱敏过滤器
           pub user_type: &'static str, // 统一固定为 "msa"
           pub user_properties_json: String,
           pub extra_jvm_args: Vec<String>, // -javaagent / -Dauthlibinjector.side=client / prefetched
           pub ephemeral_guard: Option<Box<dyn Send + Sync>>, // 托管离线本地 Yggdrasil HTTP 服生命周期
       }
       ```

---

### 4. Stage 4-B 反向输出至 `SPECIFICATION.md` 的数据库 Schema 与架构补强建议清单

对比 `SPECIFICATION.md` 第 4.3 节现有的 `accounts` 表基准 Schema，本次对 HMCL 账号系统的深度解剖暴露出 **4 个现有字段缺口**（例如：缺少独立的皮肤站配置与 `prefetched` 元数据缓存表、外置登录账号缺少登录邮箱/用户名 `login_name` 与角色显示名 `username` 的分离字段、离线账号缺少换肤配置 JSON、实例缺少换号重登防串号约束）。建议在 `00_SYNTHESIS_PLAN.md` 阶段向主规范合入以下补强：

1. **新增 `yggdrasil_servers` 皮肤站注册与元数据预取缓存表 + 扩充 `accounts` 表 Schema（`crates/core-db`）**：
   ```sql
   -- 新增：外置登录认证服务器（皮肤站）表（建库 Migration 默认预置 LittleSkin: 'https://littleskin.cn/api/yggdrasil/'）
   CREATE TABLE yggdrasil_servers (
       api_root TEXT PRIMARY KEY,            -- 严格归一化：必以 http(s):// 开头且以唯一单个 '/' 结尾
       server_name TEXT NOT NULL,            -- 解析自 meta.serverName，未拉取前暂回退为 api_root
       homepage_url TEXT,                    -- 白名单提取自 meta.links.homepage (仅限 http/https)
       register_url TEXT,                    -- 白名单提取自 meta.links.register (仅限 http/https)
       non_email_login INTEGER NOT NULL DEFAULT 0, -- 解析自 meta["feature.non_email_login"]
       raw_metadata_json TEXT,               -- 原样完整保存 API Root 原始 JSON 响应，供启动期 Base64 prefetched 零抖动注入与断网离线降级！
       metadata_fetched_at INTEGER,          -- 上次成功刷新时间戳
       sort_order INTEGER NOT NULL DEFAULT 0,
       created_at INTEGER NOT NULL
   );

   -- 补强后的多账号体系表（主键 id 采用独立 UUIDv7，与游戏角色 profile uuid 彻底解耦！）
   CREATE TABLE accounts (
       id TEXT PRIMARY KEY,                  -- 独立账号记录 UUIDv7（绝不直接拿游戏角色 uuid 当主键，允许同 UUID 离线/外置并存）
       account_type TEXT NOT NULL,           -- 'microsoft' | 'yggdrasil' | 'offline'
       login_identifier TEXT,                -- Yggdrasil 登录邮箱/账号名（重输密码续期必填！）；Microsoft/Offline 可为 NULL
       username TEXT NOT NULL,               -- 当前绑定的游戏内角色名 (Profile Name -> ${auth_player_name})
       uuid TEXT NOT NULL,                   -- 游戏角色 UUID (32位无横杠或标准格式 -> ${auth_uuid})
       yggdrasil_server_url TEXT,            -- 外置登录关联 yggdrasil_servers(api_root) ON DELETE CASCADE
       offline_skin_json TEXT,               -- 离线换肤配置 JSON: { "mode": "default|builtin|local|littleskin_csl|custom_csl", ... }
       skin_cache_path TEXT,                 -- 本地缓存的 2D 头像/3D 皮肤贴图路径（供 UI 0ms 渲染）
       uploadable_textures TEXT,             -- 如 'skin,cape'，驱动 UI 是否展示“上传皮肤”按钮
       is_default INTEGER NOT NULL DEFAULT 0,
       last_used_at INTEGER,
       created_at INTEGER NOT NULL,
       FOREIGN KEY (yggdrasil_server_url) REFERENCES yggdrasil_servers(api_root) ON DELETE CASCADE
   );
   ```
2. **`core-launcher` 必增 `-javaagent` 路径安全消解器（`resolve_safe_javaagent_path`）与 `[authlib-injector]` `stderr` 日志降噪规则**：
   * 落地「同盘相对 `game_dir` 路径 -> Win32 `GetShortPathNameW` -> 纯 ASCII 无 `=` 公共临时目录副本」三级自愈链路，比 HMCL 原生实现更进一步彻底攻克路径含 `=` 及 Java 8 Windows 非系统代码页字符崩溃死穴；
   * 实时日志采集器对 `[authlib-injector]` 前缀的 `stderr` 输出提取其真实日志等级，禁止误标红色 `ERROR`。
3. **`core-p2p` 联机启动自动旁路离线本地 `YggdrasilServer`（Phase 6 联动约束）**：
   在通过 EasyTier 建房或进房拉起游戏时，若当前选用账号为 `offline` 且开启了本地 `YggdrasilServer` 注入皮肤，自动回退为无 Agent 纯离线模式（或提示切换至大家共用的 LittleSkin 外置登录账号以实现跨机全员互看高清皮肤），杜绝 `localhost` 临时 RSA 签名引发的联机兼容性故障。
4. **`core-auth` 微软登录内置「HTTP `Date` 头系统时钟偏差诊断」与「`?otc=` 手机免输码扫码直连」**：
   在 Phase 1 交付 `core-auth` 时一次性配齐 8 大 Xbox/MSA 错误码中文自救卡片、`/entitlements/mcstore` XGP 权益激活前置调用，以及系统时间偏差 `> 5 分钟` 自动告警。


---

## Stage 4-C：国产复杂系统环境防崩 Hack、独显注册表绑定、自适应 JVM 调优与 Terracotta (EasyTier) 开源联机协议

### 0. Stage 4-C 模块拓扑全景（从国产复杂 PC 桌面填坑到开源跨启动器联机生态）

中国大陆普通 Minecraft 玩家的本地运行环境具有极高的复杂度：Windows 用户名含中文/空格/感叹号 `!`/等号 `=`、压缩包内不解压直接双击运行、局域网 SMB 网吧共享盘、默认 GBK 代码页下运行 Java 19+ 导致日志乱码、32 位旧版 Java 与 64 位系统混装、双显卡游戏本默认跑在核显上帧率暴跌，以及安装网易 UU 远程/向日葵/MuMu 模拟器产生的虚拟显示驱动干扰硬件识别。同时，在联机生态上，HMCL 联合社区推出了基于开源 **EasyTier** 与 **Scaffolding** 协议的 **Terracotta（陶瓦联机）**，实现了 HMCL 与 PCL2 CE 等开源启动器之间的跨端无感互通。

本切片深入解剖 `HMCLBoot`、`HMCLCore` 与 `HMCL` 桌面层以下核心源码模块：

```text
HMCL (Commit 3d690064adae4a08cc3ab4131531eb19d71fc857)
├── HMCLBoot/src/main/java/org/jackhuang/hmcl/
│   └── Main.java                                   # JVM 极早期防崩：工作目录与 JAR 路径含感叹号 '!' 硬拦截（纯英文弹窗防字体加载崩溃）
├── HMCLCore/src/main/java/org/jackhuang/hmcl/
│   ├── launch/
│   │   ├── DefaultLauncher.java                    # JVM 全世代 GC/JIT/编码/Log4j2 参数矩阵、BootstrapLauncher <0.1.17 路径重写、Unix 非 ASCII 软链跳板、Linux PRIME 独显卸载
│   │   └── StreamPump.java                         # 绑定 NATIVE_CHARSET 的游戏 stdout/stderr 实时字符流泵
│   ├── game/
│   │   ├── Arguments.java                          # Intel 驱动欺骗 HeapDumpPath 参数、Windows 10 os.name 兼容注入
│   │   ├── GameJavaVersion.java                    # MC 版本 -> Mojang Java 组件名 (jre-legacy ~ java-runtime-epsilon) 映射
│   │   ├── JavaVersionConstraint.java              # 12 条强制 (Mandatory) 与建议 (Suggested) Java 版本/架构兼容性规则矩阵
│   │   └── Renderer.java                           # OpenGL (LLVMpipe/Zink) 与 Vulkan (16 种 ICD 驱动) 渲染后端调度
│   ├── java/
│   │   ├── JavaRuntime.java & JavaInfo.java        # release 文件解析、版本号提取、厂商归一化与 Managed 优先排序
│   ├── download/java/
│   │   ├── mojang/MojangJavaDownloadTask.java      # 官方 Java Catalog + .lzma 流式解压 SHA-1 双重校验 + FileStore 同盘原子替换
│   │   └── disco/DiscoJavaDistribution.java        # Foojay Disco API v3.0 多发行版 (Temurin/Liberica/Zulu/GraalVM/Semeru/Corretto) 平台矩阵
│   └── util/
│       ├── Base64Utils.java                        # CVE-2026-114938 x86_64 HotSpot Base64 Intrinsics 禁用判定
│       ├── io/FileUtils.java                       # Windows 保留设备名黑名单、isNameValidForJar('!' 拦截)、saveSafely 隐藏属性保留原子落盘
│       └── platform/
│           ├── SystemInfo.java & CommandBuilder.java # GBK->GB18030 编码升格、@argfile 跨行状态机解析、Batch/PowerShell 转义
│           ├── hardware/PhysicalMemoryStatus.java  # 宿主机总物理内存与实时可用物理内存快照模型
│           ├── windows/WinReg.java                 # JNA Advapi32 Unicode 注册表读写器 (RegQueryValueExW / RegCreateKeyExW / RegSetValueExW)
│           ├── windows/WindowsHardwareDetector.java # GlobalMemoryStatusEx 实时内存探测与 PagingFiles 虚拟内存注册表诊断
│           ├── windows/WindowsGPUDetector.java     # 注册表/CIM 双通道显卡探测 + 19 款国产远程/模拟器虚拟显示驱动 (DISPLAY_ONLY) 过滤黑名单
│           └── linux/LinuxGPUDetector.java         # /sys/class/drm PCI/DeviceTree 探测（含摩尔线程 MTT 与兆芯 ZX 国产显卡识别）
└── HMCL/src/main/java/org/jackhuang/hmcl/
    ├── Launcher.java & EntryPoint.java             # 临时目录/压缩包双击拦截、macOS App Translocation 检测、'=' 路径告警、SambaException 捕获
    ├── game/
    │   ├── LauncherHelper.java                     # java.exe->javaw.exe 替换、HKCU DirectX UserGpuPreferences 独显注册表写入、启动异常本地化映射
    │   ├── HMCLGameLauncher.java                   # 1.0~1.13+ options.txt 语言大小写防 NPE 自动生成、Java 25/26 lwjgl-unsafe-agent 热挂载
    │   └── HMCLGameRepository.java                 # getAutoAllocatedMemory 三段式折线动态内存分配核心公式
    ├── java/JavaManager.java & HMCLJavaRepository.java # 全平台 6 层本地 Java 扫描器、javaCache.json 增量指纹缓存、Oracle javapath 坏链过滤
    └── terracotta/                                 # 【Phase 6 核心参照】陶瓦联机 (EasyTier + Scaffolding 开源联机协议)
        ├── TerracottaMetadata.java & TerracottaBundle.java # terracotta.json 9 平台解析、CN 三镜像源与双层 SHA-512 完整性校验
        ├── TerracottaNodeList.java                 # https://terracotta.glavo.site/nodes 区域感知公共中继/打洞节点拉取
        ├── TerracottaState.java & TerracottaManager.java # --hmcl 临时文件端口握手、500ms/15s 焦点自适应 HTTP 状态轮询、index/profile_index 增量同步
        └── provider/GeneralProvider.java & MacOSProvider.java # 免管理员 no-tun 用户态守护拉起 vs macOS pkg 驱动安装
```

---

### 1. 中国玩家复杂系统路径/编码防崩全套 Hack 与全平台本地 Java 扫描 + 国内镜像托管引擎

#### 1.1 感叹号 `!`、等号 `=`、`BootstrapLauncher` 子串误杀、非 ASCII Native 路径与代码页编码防崩矩阵

* **上游源码定位**：
  * `HMCLBoot/src/main/java/org/jackhuang/hmcl/Main.java:L100-L115` -> `Main::checkDirectoryPath`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/util/io/FileUtils.java:L125-L218` -> `FileUtils::isNameValid`, `FileUtils::isNameValidForJar`
  * `HMCL/src/main/java/org/jackhuang/hmcl/game/HMCLGameRepository.java:L472-L485` -> `HMCLGameRepository::isValidInstanceId`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/launch/DefaultLauncher.java:L129-L147, L293-L302, L492-L570, L682-L736, L857-L1002` -> `DefaultLauncher::generateCommandLine`, `DefaultLauncher::rewriteUnsafeBootstrapLauncherIgnoreList`, `DefaultLauncher::launch`, `DefaultLauncher::makeLaunchScript`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/util/platform/SystemInfo.java:L231-L256` -> `SystemInfo::detectNativeCharset`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/util/platform/CommandBuilder.java:L88-L105, L325-L449` -> `CommandBuilder::addAllWithoutParsingAndReadExternal`, `CommandBuilder::parseArgumentFile`, `CommandBuilder::toBatchStringLiteral`
  * `HMCL/src/main/java/org/jackhuang/hmcl/game/HMCLGameLauncher.java:L61-L157` -> `HMCLGameLauncher::generateOptionsTxt`
  * `HMCL/src/main/java/org/jackhuang/hmcl/Launcher.java:L119-L145, L239-L280, L406-L415` & `SettingsManager.java:L1635-L1649`

* **核心机制拆解**：
  1. **感叹号 `!` 路径死穴（`jar:file:/...!/` 协议硬分隔符冲突）**：
     * **底层根因**：Java 标准库 `URLClassLoader` 与 `sun.net.www.protocol.jar.Handler` 将 `!/` 硬编码为 JAR 归档文件与包内条目的唯一边界分隔符（且在不少旧版实现中未对文件路径本身的 `!` 做 `%21` 安全转义或反向解码失真）。只要 Classpath 路径中出现 `!`（例如 `C:\Users\Player!\.minecraft\...` 或玩家给整合包文件夹起名 `【必玩!】整合包`），JVM 与 Forge `LaunchWrapper` 就会在 `!` 处错误截断路径，直接抛出 `ClassNotFoundException` 或 `ZipException`！
     * **HMCL 双层防线**：
       1. **引导层（`HMCLBoot/.../Main.java:L100-L115`）**：在进入 `EntryPoint` 加载任何业务类之前，极早期检查 `System.getProperty("user.dir")` 与 `CodeSource` JAR 路径是否 `.contains("!")`；一旦命中立即终止进程。
       2. **实例命名层（`FileUtils::isNameValidForJar` + `HMCLGameRepository::isValidInstanceId`）**：强制校验 `!name.contains("!")`，同时拦截 Windows 保留设备基名（`aux`, `con`, `nul`, `prn`, `clock$`, `com1`~`com9`, `com¹`~`com³`, `lpt1`~`lpt9`, `lpt¹`~`lpt³`）、末尾空格或句点，以及会与整合包元数据撞名的 `modpack`、`minecraftinstance`、`manifest`。
  2. **等号 `=` 路径死穴（`-javaagent:` 参数切割陷阱）**：
     * JVM 原生解析 `-javaagent:<jarpath>[=<options>]` 时按**第一个 `=`** 劈分 Agent JAR 路径与启动参数，没有任何引号转义语法。
     * HMCL 在三处植入显式哨兵：启动器初始化检测 `HMCL_LOCAL_HOME.indexOf('=') >= 0` 弹窗预警外置登录不可用（`Launcher.java:L141`）；挂载 Windows 软渲染器 `mesa-loader` 前检测路径含 `=` 则主动放弃挂载（`LauncherHelper.java:L193`）；释放 `lwjgl-unsafe-agent` 前若路径含 `=` 直接抛 `IOException`（`HMCLGameLauncher.java:L195`）。
  3. **早期 Forge `BootstrapLauncher (< 0.1.17)` `-DignoreList=` 路径子串误杀防崩（`DefaultLauncher.java:L492-L570`）**：
     * **致命痛点**：MC 1.17+ 早期 Forge 所用的 `BootstrapLauncher`（`< 0.1.17`）在过滤模块路径时，竟将 `-DignoreList=asm,securejarhandler,client-extra,...` 中的每个逗号词条拿去对**整条 Classpath 绝对路径做子串包含匹配（`String::contains`）**！如果玩家的 Windows 用户名恰好叫 `C:\Users\asm\`，或者游戏目录放在 `D:\client-extra-pack\` 下，整条 Classpath 上所有 JAR 都会命中子串被全部忽略，游戏秒崩！
     * **修复算法**：`rewriteUnsafeBootstrapLauncherIgnoreList` 检测 `mainClass == "cpw.mods.bootstraplauncher.BootstrapLauncher"` 且 `bootstrapVersion < 0.1.17` 时，遍历实际 `libraryClasspath`，**仅提取每个 JAR 的文件名 `fileName`** 与原 `ignoreList` 词条匹配，再将命中项重写为精确路径 `${library_directory}${file_separator}<相对路径>`（并用 `substringBefore(absolutePath, ",")` 防路径含逗号破坏分隔），彻底消灭父目录名误杀！而对于 `>= 0.1.17`（仅匹配文件名），则在 `LaunchManifestNormalizer::repairBootstrapLauncher` 中确保追加 `,${primary_jar_name}`，防止实例重命名后主客户端 JAR 未被排除引发模块重复冲突。
  4. **Unix（Linux/macOS）中文/非 ASCII 路径下 `< 1.19` LWJGL Native 加载崩溃跳板（`DefaultLauncher.java:L293-L302, L687-L690`）**：
     * MC `< 1.19` 所用的旧版 LWJGL 在 Linux/macOS 下假定 `-Djava.library.path` 为纯 ASCII 字符串，路径含中文会直接报 `UnsatisfiedLinkError`（`GitHub#1141`）。
     * HMCL 在 `generateCommandLine()` 中检测 `(LINUX || MACOS) && !StringUtils.isASCII(nativeFolderPath) && gameVersion < 1.19` 时，自动生成纯 ASCII 临时路径 `/tmp/hmcl-natives-<UUID>`，在 `launch()` 阶段调用 `Files.createSymbolicLink(tempNativeFolder, nativeFolder.toAbsolutePath())` 建立软链，并将 `${natives_directory}` 拼接为 `/tmp/hmcl-natives-<UUID>:<原路径>`。
  5. **中文 Windows 编码升格（`GBK -> GB18030`）、Java 19+ 控制台管道分水岭与工作目录/`APPDATA` 沙箱重定向**：
     * **`GB18030` 无损升格（`SystemInfo::detectNativeCharset`）**：读取 JVM `native.encoding` / `Charset.defaultCharset()`，若识别为 `GBK` 或 `GB2312`，**自动升格为其超集 `GB18030`**（覆盖生僻汉字与繁体字符）；若为 `US-ASCII` 则升格为 `UTF-8`。
     * **Java 19 标准输出编码属性分水岭（`DefaultLauncher.java:L129-L145`）**：统一注入 `-Dfile.encoding=<NATIVE_CHARSET>`；针对 **Java `< 19`** 注入 `-Dsun.stdout.encoding=` 与 `-Dsun.stderr.encoding=`；针对 **Java `>= 19`**（JEP 400 默认改为 UTF-8，极易与中文 Windows 本地代码页错位导致日志乱码）精准切换为标准属性 **`-Dstdout.encoding=` 与 `-Dstderr.encoding=`**，并将同一个 `encoding` 对象传给 `StreamPump` 解码子进程输出流，确保进程内外编码 100% 闭环对齐！
     * **工作目录与 `APPDATA` 强隔离（`DefaultLauncher.java:L706-L714`）**：`ProcessBuilder` 强制 `.directory(runDirectory)`，且在 Windows 下将子进程环境变量 **`APPDATA` 覆写为 `options.getGameDir().toAbsolutePath().getParent()`**（非 Windows 平台则注入 `-Duser.home=<gameDirParent>`），防止 Alpha/Beta ~ 1.5 远古版本无视 `--gameDir` 硬编码往系统 `C:\Users\<User>\AppData\Roaming\.minecraft` 乱写存档和配置！

* **魔鬼细节 / 隐藏防崩点**：
  1. **`HMCLBoot` 感叹号弹窗为何故意不写中文？（`HMCLBoot/.../Main.java:L103, L109`）**：
     源码注释一针见血：`// No Chinese translation because both Swing and JavaFX cannot render Chinese character properly when exclamation mark exists in the path.`——当 JVM 自身处于含 `!` 的路径中时，连 JRE 内部加载中文字体配置与 ResourceBundle 都会因 `jar:file:` 解析崩坏而渲染成满屏豆腐块 `□□□`，此时弹英文提示是唯一能让用户看清报错路径的方式！
  2. **跨世代 `options.txt` 初始语言代码大小写防 NPE 崩溃铁律（`HMCLGameLauncher.java:L82-L114`）**：
     国内启动器为了新手开箱即用为中文，都会在首次启动前自动生成 `options.txt` 写入 `lang:`。HMCL 源码注释完整记录了 Mojang 历代语言加载器的致命陷阱：
     * **`MC 1.0 ~ 1.4.1` 及快照 `13w16a ~ 13w23b`**：无语言选项或缺失外部语言包，**严禁写入 `lang:`，否则启动直接 `NullPointerException` 崩溃**！
     * **`MC 1.4.2 ~ 1.5.x`**：**必须写地区大写 `lang:zh_CN`**！若写成全小写 `zh_cn`，启动瞬间直接触发 `NullPointerException` 崩溃！
     * **`MC 1.6 ~ 1.10.x`**：必须写 `lang:zh_CN`（写 `zh_cn` 会静默失效退回英文）。
     * **`MC 1.11 ~ 1.12.x`**：必须转为**全小写 `lang:zh_cn`**（写 `zh_CN` 虽然界面显示中文，但语言设置菜单会错误高亮显示当前选中为 English）。
     * **`MC 1.13+`**：**必须写全小写 `lang:zh_cn`**（写 `zh_CN` 会静默失效直接退回英文！）。
  3. **外部 `@argfile` 词法状态机与 `.bat` vs `.ps1` 导出脚本防崩（`CommandBuilder.java:L337-L441` & `DefaultLauncher.java:L873-L999`）**：
     * 许多现代整合包（如 Forge 1.17+ `user_jvm_args.txt`）通过 `@filename` 传入 JVM 参数。`CommandBuilder::parseArgumentFile` 严格按 Oracle 官方规范实现了支持跨行单/双引号拼接与 `#` 注释剥离的状态机，将外部文件中的参数读入 `external` 集合——从而保证启动器后续调用 `addDefault("-Xmx", ...)` 或 `addUnstableDefault("UseG1GC", ...)` 时**不会覆盖或重复注入用户在 `@argfile` 中已指定的参数**！
     * 导出独立启动脚本时：Windows `.bat` 严格执行两道前置拦截——命令行总长度 `> 32767` 抛 `CommandTooLongException`（`CreateProcess` / `cmd.exe` 硬上限），含当前系统 `NATIVE_CHARSET`（如 GB18030）无法编码的异国字符/Emoji 时抛 `CharacterCodingException`；而导出 `.ps1` PowerShell 脚本时，**强制在文件头写入 3 字节 `UTF-8 BOM (0xEF, 0xBB, 0xBF)`**（因为 Windows 自带的 PowerShell 5.1 遇到无 BOM 的 UTF-8 `.ps1` 会一律按系统 ANSI/GBK 解析，一旦路径含中文必然语法报错崩溃！）。
  4. **压缩包内直接双击（Temp 目录）防丢档与 SMB 共享盘 `SambaException`（`Launcher.java:L239-L280` & `SettingsManager.java:L1636`）**：
     * 新手极常在 WinRAR / 7-Zip / Bandizip 窗口里不解压直接双击启动器（工作目录落入 `Temp`、`INetCache`、`Temporary Internet Files` 或 macOS Gatekeeper 隔离的 `/private/var/folders/` App Translocation 随机只读沙箱），关机后存档与配置全部灰飞烟灭！HMCL 首次建库时一旦命中上述特征目录，立即弹出**强制 5 秒倒计时不可跳过**的高危警告弹窗。
     * 在网吧无盘工作站或局域网 Samba 映射盘上，Windows OpenJDK 的 `Files.isWritable(path)` 存在经典的 ACL 权限校验假阴性 Bug（返回 `false`，但传统 `File::canWrite` 返回 `true`），HMCL 特设 `SambaException` 精准捕获并引导用户迁移至本地磁盘。

* **MorphCraft 吸纳落位方案**：
  * **落位 `crates/core-launcher`**（登记 `THIRD_PARTY_NOTICES.md`：`DefaultLauncher.java`、`HMCLGameLauncher.java`、`CommandBuilder.java`、`FileUtils.java`）：
    1. **原生 Rust 宿主的降维打击——免提权 NTFS Directory Junction（目录联接）全自动特殊路径脱敏跳板**：
       HMCL 因自身运行在 JVM 之上，遇到 `C:\Users\Player!\` 只能弹窗报错让用户改名搬家；而 **MorphCraft 是原生 Rust + Tauri 二进制，自身完全不受 `jar:file:!...!/` 或系统 ANSI 代码页束缚**！
       * 在 `crates/core-launcher/src/path_sanitizer.rs` 中，启动前扫描 `game_dir`、`libraries_dir`、`natives_dir` 与 `java_agents`：一旦检测到路径含 **`!`、`=`**，或在运行老旧 Java 8 / `< 1.19` LWJGL 时路径含非 ASCII / 非系统 `GetACP()` 可编码字符，自动触发**三级免管理员权限路径净化链**：
         1. **Windows 同盘/跨盘目录联接跳板（NTFS `IO_REPARSE_TAG_MOUNT_POINT` Junction）**：不同于需要管理员或开发者模式的 `symlink_dir`，Windows 创建 **Directory Junction（目录联接）完全不需要管理员权限**！自动在 `C:\Users\Public\MorphCraft\junctions\<blake3_16>\`（纯 ASCII、无空格、无 `!`、无 `=`）创建指向真实实例目录与 `store/` 目录的 Junction，并用净化后的跳板路径组装 `-cp`、`-Djava.library.path` 与 `-javaagent:`！
         2. **Unix 软链跳板**：在 Linux/macOS 下复用 HMCL `/tmp/morphcraft-path-<uuid>` `symlink` 策略；
         3. **回退兜底**：Win32 `GetShortPathNameW` 8.3 短路径（若磁盘未禁用 8dot3name）。
    2. **100% 移植 `BootstrapLauncher (< 0.1.17)` `-DignoreList` 精确路径重写、`options.txt` 五段版本语言代码大小写规则、Java 19+ `stdout.encoding` 分流以及启动器自身临时目录/压缩包双击防呆检测**。

---

#### 1.2 全平台本地 Java 扫描矩阵、增量指纹缓存与国内镜像运行时托管映射表

* **上游源码定位**：
  * `HMCL/src/main/java/org/jackhuang/hmcl/java/JavaManager.java:L54-L887` -> `JavaManager::searchPotentialJavaExecutables`, `JavaManager::findSuitableJava`, `JavaManager::isCompatible`, `JavaManager.Searcher`
  * `HMCL/src/main/java/org/jackhuang/hmcl/java/HMCLJavaRepository.java:L28-L208` -> `HMCLJavaRepository::getDownloadJavaTask`, `HMCLJavaRepository::getInstallJavaTask`
  * `HMCL/src/main/java/org/jackhuang/hmcl/java/JavaInfoUtils.java:L36-L77` -> `JavaInfoUtils::fromExecutable`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/java/JavaInfo.java:L29-L190` -> `JavaInfo::fromReleaseFile`, `JavaInfo::parseVersion`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/game/GameJavaVersion.java:L17-L96` & `JavaVersionConstraint.java:L18-L264`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/download/java/mojang/MojangJavaDownloadTask.java:L35-L184`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/download/java/disco/DiscoJavaDistribution.java:L22-L122` & `DiscoFetchJavaListTask.java:L23-L82`

* **核心机制拆解**：
  1. **全平台 6 层本地 Java 深度探测矩阵（`JavaManager::searchPotentialJavaExecutables`）**：

     | 扫描层级 | Windows 探测位置与策略 | Linux / macOS 探测位置与策略 |
     | :--- | :--- | :--- |
     | **1. 启动器托管池** | `HMCL_USER_HOME/java/<platform>` & `HMCL_LOCAL_HOME/java/<platform>`（x64 兼容扫 `windows-x86`；ARM64 Build `>=21277` 兼容扫 `x86_64` 与 `x86`） | 同左（macOS ARM64 检测到 `/usr/libexec/rosetta/runtime` 时自动兼容扫描 `macos-x86_64`） |
     | **2. 系统注册表 / 标准目录** | `HKLM\SOFTWARE\JavaSoft\` 下 `Java Runtime Environment`、`Java Development Kit`、`JRE`、`JDK` 四棵子键（须含 `\MSI` 子键）读取 `JavaHome` | **Linux**: `/usr/java`, `/usr/lib/jvm`, `/usr/lib32/jvm`, `/usr/lib64/jvm`, `~/.sdkman/candidates/java`<br>**macOS**: `(/,~)/Library/Java/JavaVirtualMachines/*/Contents/Home`, `JavaAppletPlugin`, `/opt/homebrew/opt/java`, `/opt/homebrew/Cellar/openjdk(@*)` |
     | **3. 厂商安装目录** | `%ProgramFiles%` 与 `%ProgramFiles(x86)%` 下的 `Java`, `BellSoft`, `AdoptOpenJDK`, `Zulu`, `Microsoft`, `Eclipse Foundation`, `Semeru` | 由上方 `/usr/lib/jvm` 与 `JavaVirtualMachines` 统一覆盖 |
     | **4. 官方启动器捆绑 Java** | UWP 商店版：`%LOCALAPPDATA%\Packages\Microsoft.4297127D64EC6_8wekyb3d8bbwe\LocalCache\Local\runtime`<br>Win32 版：`%ProgramFiles(x86)%\Minecraft Launcher\runtime` | **Linux**: `~/.minecraft/runtime`<br>**macOS**: `~/Library/Application Support/minecraft/runtime`（自动识别 `jre.bundle/Contents/Home`） |
     | **5. 环境变量与 IDE 池** | 遍历 `PATH`（**强制剔除含 `\common files\oracle\java\` 项**）、`HMCL_JRES`、`~/.jdks/*`（IntelliJ IDEA 托管池） | 遍历 `PATH`、`HMCL_JRES`、`~/.jdks/*` |
     | **6. 用户手动登记** | `userSettings.getUserJava()` 持久化列表（排除 `disabledJava` 黑名单） | 同左 |

  2. **`javaCache.json` 零进程开销增量指纹缓存（`JavaManager.Searcher::createCacheKey`）**：
     每次启动若对十几个 Java 逐一 `CreateProcess` 跑 `-version` 会耗时数秒并触发杀软弹窗。HMCL 对规范化 `toRealPath()` 后的 `java.exe` 校验父目录为 `bin` 且存在 `../lib`，构造复合指纹：
     * 若存在 `<javaHome>/release`（Java 9+ 及现代发行版）：`sz:<exe字节大小>,lm:<exe毫秒修改时间>,<release文件SHA-1>`；
     * 若为无 `release` 文件的传统 Java 8 JRE：校验 `lib/rt.jar` 或 `jre/lib/rt.jar` 存在，拼接 `sz:<exe大小>,lm:<exe时间>,rsz:<rt.jar大小>,rlm:<rt.jar时间>`。
     * 指纹命中 `javaCache.json` 直接 0ms 还原 `JavaRuntime`；仅当未命中或文件变动时才拉起轻量字节码探针 `org.glavo.info.Main` 输出 JSON 提取 `os.name`、`os.arch`、`java.version`、`java.vendor`。
  3. **12 条 `JavaVersionConstraint` 自动选型与冲突决策引擎（`JavaManager::findSuitableJava`）**：
     * **强制约束（`isMandatory = true`，违反则禁止直接启动并引导自动下载/切换）**：
       * `GAME_JSON`（`>= 1.7.10` 版本 JSON 指定 `javaVersion` 下限）、`VANILLA`（`>=26.1` 需 Java 25；`>=1.20.5` 需 Java 21；`>=1.18` 需 Java 17；`>=1.17` 需 Java 16；`>=1.13` 需 Java 8）、`CLEANROOM`（Cleanroom `>=0.5.0` 需 Java 25，其余需 Java 21）、`LAUNCH_WRAPPER`（`<=1.12.2` 且 `launchwrapper < 1.13` **强制锁定 `Java <= 8`**，因 `LaunchWrapper` 强转 `AppClassLoader` 为 `URLClassLoader`，在 Java 9+ 必崩！）、`VANILLA_LINUX_JAVA_8`（Linux x64 跑 `<=1.12.2` 原生库默认锁定 Java 8）。
     * **建议约束（`isMandatory = false`，优先匹配，无匹配时弹窗警告允许强行启动）**：
       * Forge 各时代最佳版本区间（`<=1.7.2` 建议 Java 7；`1.7.10~1.16.5` 建议 Java 8；`1.17.x` 建议 Java 16——特判 Forge `[37.0.0, 37.0.60)` 在 Java 17 下必崩；`1.18~1.20.4` 建议 Java 17；`>=1.20.5` 建议 Java 21）、`VANILLA_JAVA_8_51`（`>=1.13` 要求 `>= 1.8.0_51` 防生成世界崩溃）、`MODLAUNCHER_8`（**JDK-8273826 致命冲突**：Forge `1.16.3~1.17.1` 旧版 ModLauncher 8 在 `Java 8u321+` / `11.0.14+` / `17.0.2+` 下因内置 Nashorn/安全类变更直接崩溃！）。
     * **最优候选决胜策略（`chooseJava`）**：在满足全部约束的候选中，**优先选择主版本号更接近游戏推荐下限的 Java**（避免拿 Java 25 去跑 1.20.1 Forge 触发反射兼容问题）；同主版本下优先选**小版本号更高**（但避开 `MODLAUNCHER_8` 上限）且**受启动器托管（`isManaged = true`）**的运行时。
  4. **国内镜像自动下载托管 Java 的双轨平台/组件映射表**：
     * **主轨道（Mojang 官方运行时目录 + BMCLAPI 全链路加速，`MojangJavaDownloadTask`）**：
       * 元数据总表：`https://piston-meta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json`（国内由 `HMCLDownloadProvider` 自动将 `piston-meta.mojang.com` 与 `piston-data.mojang.com` 重写至 `https://bmclapi2.bangbang93.com`）。
       * **平台键映射（`JavaManager::getMojangJavaPlatform`）**：
         `WINDOWS_X86 -> "windows-x86"`, `WINDOWS_X86_64 -> "windows-x64"`, `WINDOWS_ARM64 -> "windows-arm64"`, `LINUX_X86 -> "linux-i386"`, `LINUX_X86_64 -> "linux"`, `MACOS_X86_64 -> "mac-os"`, `MACOS_ARM64 -> "mac-os-arm64"`。
       * **组件键映射（`GameJavaVersion`）**：
         `Java 8 -> "jre-legacy"`, `Java 16 -> "java-runtime-alpha"`, `Java 17 -> "java-runtime-beta"`, `Java 21 -> "java-runtime-delta"`, `Java 25 -> "java-runtime-epsilon"`。
     * **扩展轨道（Foojay Disco API v3.0 多发行版直连，`DiscoFetchJavaListTask` + `DiscoJavaDistribution`）**：
       * 补齐 Mojang 官方缺失的 `linux-arm64`、`riscv64` 及 Windows/macOS ARM64 Java 8 等空白，支持 `temurin` (Adoptium)、`liberica` (BellSoft)、`zulu` (Azul)、`graalvm`、`semeru` (OpenJ9)、`corretto`，按 `operating_system`、`architecture`、`archive_type` (`zip` / `tar.gz`)、`lib_c_type=glibc`、`directly_downloadable=true` 检索最新包并经 `JavaInstallTask` 提取顶层目录落盘生成 `<name>.json` 校验清单。

* **魔鬼细节 / 隐藏防崩点**：
  1. **Windows `PATH` 中的 Oracle `javapath` 幽灵坏链过滤（`JavaManager.java:L464-L469`，`HMCL#4079` / `PCL#4261`）**：
     Oracle 官方安装包会在 `C:\Program Files (x86)\Common Files\Oracle\Java\javapath` 塞入转发器并置顶进系统 `PATH`。用户卸载或升级 JDK 后该目录极易残留指向不存在路径的死壳 `java.exe` 或缺 `lib/` 的残废二进制，HMCL 在扫描 `PATH` 时直接 `path.toLowerCase(Locale.ROOT).contains("\\common files\\oracle\\java\\") -> continue` 一刀切拉黑！
  2. **Windows 注册表 `\MSI` 子键死壳校验与 `.NET IKVM` 假 Java 剔除（`JavaManager.java:L615, L870`）**：
     * 很多国产卸载工具卸载 JDK 时没删干净 `HKLM\SOFTWARE\JavaSoft\JDK\<ver>`，但系统 MSI 安装器记录 `<ver>\MSI` 已消失——HMCL 强制校验 `querySubKeys` 必须包含 `<subkey>\MSI` 才采信 `JavaHome`。
     * 若 `java.exe` 同级目录存在 `ikvm.properties`，说明这是 `.NET IKVM` 伪装出来的 CLR 桥接器而非真 JVM，立即在 `createCacheKey` 返回 `null` 过滤！
  3. **BellSoft Liberica `-lite` 残血包过滤（`DiscoJavaDistribution.java:L39-L46`）**：
     Liberica 在 Disco API 中会同时返回带 `-lite.zip` / `-lite.tar.gz` 后缀的精简裁剪包（缺失大量标准模块与 JMX/调试工具，跑 Forge/Mod 极易报 `NoClassDefFoundError`），HMCL 专门覆写 `testVersion` 排除一切 `-lite` 归档！
  4. **Mojang Java `.lzma` 边解压边哈希 + 跨分区安全落盘（`MojangJavaDownloadTask.java:L103-L173`）**：
     先在 `.tmp` 暂存目录校验外层 `.lzma` 的 `SHA-1`，再通过 `DigestInputStream(new LZMAInputStream(...))` 流式解压至 `.tmp` 临时文件并核对解压后原始字节的 `raw.sha1`；全部文件就绪后，调用 `Files.getFileStore(target).equals(Files.getFileStore(tempDir))` 判断是否同分区——同盘原子 `Files.move`，跨盘自动降级 `copyDirectory + deleteDirectory`，防止 `ATOMIC_MOVE` 跨盘抛异常。

* **MorphCraft 吸纳落位方案**：
  * **落位 `crates/core-java/src/{scanner.rs, constraint.rs, downloader.rs}`**（登记 `THIRD_PARTY_NOTICES.md`：`JavaManager.java`、`JavaVersionConstraint.java`、`MojangJavaDownloadTask.java`、`DiscoJavaDistribution.java`）：
    1. **扫描范围再补强（中国开发者/玩家高频环境）**：在 HMCL 7 大厂商目录基础上增补 **`Alibaba`（Dragonwell 龙井 JDK）、`Huawei`（BiSheng 毕昇 JDK）、`GraalVM`、`Amazon Corretto`**，并在 Windows `PATH` 扫描中除了剔除 `\common files\oracle\java\` 与 `ikvm.properties` 外，**额外剔除 `\WindowsApps\`（零字节 Store 别名桩）与 `\\wsl` / `/mnt/`（防止误扫 WSL Linux 二进制）**。
    2. **纯 Rust 零子进程极速静态嗅探**：优先直接读取 `<java_home>/release` 文本 + 解析 `java.exe` PE 头（`IMAGE_FILE_MACHINE_AMD64` / `ARM64` / `I386`）或 ELF/Mach-O 头获取精确位数与架构，95% 场景**连首次启动都无需 `Command::new("java")` 拉起任何子进程**！仅当遇到无 `release` 文件的远古 Java 8 JRE 时才异步带 3 秒超时执行 `java -XshowSettings:properties -version`，彻底杜绝杀毒软件拦截子进程卡死初始化。
    3. **国内三源竞速 Java 自动托管**：默认优先走 **BMCLAPI 镜像加速的 Mojang 官方 Java Runtime**（完美对齐 `jre-legacy` / `beta` / `delta` / `epsilon` 分片增量缓存）；当遇到 ARM64 Java 8（如 Mac M1~M4 跑 1.12.2 Forge）或 Linux ARM64 时，自动无缝切入 **清华 TUNA (`mirrors.tuna.tsinghua.edu.cn/Adoptium`) / Azul Zulu CDN** 下载对应平台整包解压至 `launcher_data/store/runtimes/`。

---

### 2. 双显卡笔记本免提权独显绑定（dGPU Binding）、物理内存动态评估公式与 JVM GC 调优矩阵

#### 2.1 Windows DirectX `UserGpuPreferences` 注册表免提权绑定、国产虚拟显示器过滤与 Linux PRIME 卸载

* **上游源码定位**：
  * `HMCL/src/main/java/org/jackhuang/hmcl/game/LauncherHelper.java:L157-L165, L260-L289` -> `LauncherHelper::launch0`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/util/platform/windows/WinReg.java:L109-L202, L247-L287` -> `WinReg.JNAWinReg::queryValue`, `WinReg.JNAWinReg::setValue`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/util/platform/windows/WindowsGPUDetector.java:L31-L135, L234-L299` -> `WindowsGPUDetector::inferType`, `WindowsGPUDetector::detectByRegistry`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/launch/DefaultLauncher.java:L797-L819` -> `DefaultLauncher::generateEnvVars`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/util/platform/linux/LinuxGPUDetector.java:L75-L248` -> `LinuxGPUDetector::detectPCI`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/game/Arguments.java:L92` -> `Arguments.DEFAULT_JVM_ARGUMENTS`

* **核心机制拆解**：
  1. **Windows 10/11 DirectX 图形首选项注册表免管理员绑定（`LauncherHelper.java:L260-L289`）**：
     过去老启动器尝试调用 NVIDIA `NvAPI_DRS_*`（闭源驱动私有 API）设置 `javaw.exe` 高性能独显，不仅**强制要求 UAC 管理员提权**、对 AMD / Intel Arc 独显完全无效，且在新版 Windows 10 (Build 19041+) / Windows 11 接管图形调度权后已被微软废除。HMCL 采用微软官方 DirectX 用户态标准注册表协议：
     * **注册表根键**：`HKEY_CURRENT_USER`（当前登录用户配置空间，**100% 免管理员权限，零 UAC 弹窗**！）
     * **注册表子键路径**：`Software\Microsoft\DirectX\UserGpuPreferences`（通过 Win32 `RegCreateKeyExW(..., REG_OPTION_NON_VOLATILE, KEY_WRITE)` 打开，若新装系统尚无此子键则自动创建）。
     * **值名称（Value Name）**：最终实际启动的 Java 可执行文件完整规范化绝对路径（例如 `D:\MorphCraft\launcher_data\store\runtimes\temurin-21\bin\javaw.exe`）。
     * **值类型与数据（Value Type & Data）**：`REG_SZ`（UTF-16LE，末尾带 `\0`），写入字符串 **`"GpuPreference=2;"`**（DirectX 枚举定义：`0` = 系统默认，`1` = 节能核显，`2` = 高性能独显；**末尾分号 `;` 为键值对定界符，必须保留**）。
     * **先查后写防篡改策略**：先执行 `reg.queryValue(HKEY_CURRENT_USER, "Software\\Microsoft\\DirectX\\UserGpuPreferences", javaPathGpuReg)`，**仅当返回 `null`（即系统尚未为该路径配置过偏好）时才执行写入**；若玩家已在「Windows 设置 -> 系统 -> 屏幕 -> 图形」中手动将该 Java 设为节能核显或特定第二独显（如 `GpuPreference=1;` 或 `GpuPreference=2097152;...`），绝不强行覆盖用户意愿！
  2. **Linux 双显卡笔记本（iGPU + dGPU）PRIME Render Offload 环境变量注入（`DefaultLauncher.java:L797-L819`）**：
     当 `Renderer == DEFAULT && isUseHighPerformanceGPU()` 时，过滤掉 `DISPLAY_ONLY` 虚拟显卡后若恰好存在 2 张显卡且满足 `1 INTEGRATED + 1 DISCRETE`：
     * 若独显厂商为 `HardwareVendor.NVIDIA` 且内核驱动为闭源 `"nvidia"`，向游戏子进程注入三大环境变量：
       * `__NV_PRIME_RENDER_OFFLOAD=1`（开启 NVIDIA OpenGL/GLX 渲染卸载）
       * `__GLX_VENDOR_LIBRARY_NAME=nvidia`（强制 GLVND 加载 NVIDIA GLX 实现）
       * `__VK_LAYER_NV_optimus=NVIDIA_only`（强制 Vulkan Mod 如 VulkanMod 只枚举并绑定 NVIDIA 独显！）
  3. **老旧 Windows 7/8 及早期 Intel 驱动兜底欺骗（`Arguments.java:L92`）**：
     在 Windows 平台默认附加 Mojang 官方同款参数 `-XX:HeapDumpPath=MojangTricksIntelDriversForPerformance_javaw.exe_minecraft.exe.heapdump`——利用早期显卡驱动通过扫描命令行参数是否含 `minecraft.exe` 子串来激活游戏高性能电源档位的历史白名单机制。

* **魔鬼细节 / 隐藏防崩点**：
  1. **`java.exe` 与 `javaw.exe` 替换顺序错位坑（`LauncherHelper.java:L157-L165` vs `L261`）**：
     Windows DirectX 调度器在进程启动时按新进程的 `ImagePathName` 精确查表。如果把注册表键名写给 `...\bin\java.exe`，而实际拉起游戏时替换成了同目录的 `...\bin\javaw.exe`，**独显绑定会 100% 失效跑回核显**！HMCL 严格保证在流水线第一阶段先完成 `java.exe -> javaw.exe` 实体文件探测与替换，第三阶段直接对最终落定的 `context.javaExecutable` 写注册表。
  2. **【Rust 移植头号大坑预警】`std::fs::canonicalize()` 的 `\\?\` 前缀与正斜杠 `/` 会令 Windows 独显绑定静默失效！**：
     * Java 的 `path.toAbsolutePath().normalize().toString()` 在 Windows 下产出的是标准传统 DOS 盘符反斜杠路径（`C:\Program Files\...\javaw.exe`）。
     * 而在 **Rust** 中，直接对 `Path` 调用标准库 `std::fs::canonicalize()` 在 Windows 上会返回带 **Verbatim 扩展长度前缀 `\\?\`** 的路径（如 `\\?\C:\Program Files\...\javaw.exe`），或者拼接路径时混入正斜杠 `/`！一旦将带 `\\?\` 前缀或含 `/` 的路径作为 Value Name 写入 `HKCU\Software\Microsoft\DirectX\UserGpuPreferences`，**Windows DirectX 内核匹配器完全无法与 Win32 进程路径对齐，且不会报任何错误，直接静默退回核显**！此外，若路径超过 `MAX_PATH (259)` 字符，部分旧版 Windows 10 DirectX 控制面板亦无法识别。
  3. **19 款国产远程桌面/安卓模拟器虚拟显示驱动干扰排除表（`WindowsGPUDetector.java:L31-L135`）**：
     中国玩家电脑上极常安装 **网易 UU 远程（`Root\GameViewerIddDriver`）、MuMu 模拟器（`Root\MuMuIddDriver`）、向日葵远程控制（`Root\OrayIddDriver`）、华为/荣耀多屏协同（`ROOT\VIRTUALDISPLAYDRIVER` / `IndirectDSP\VirtualDisplayDriver`）、RustDesk、Parsec、spacedesk**。这些软件会在 Windows 注册表显卡类 `{4d36e968-e325-11ce-bfc1-08002be10318}` 下注册虚拟间接显示器（Indirect Display Driver），使原本 `核显 + 独显 = 2 张卡` 的游戏本变成 `3~4 张显卡`，且其 `DacType` 往往非空被误判为“第二张独显”！HMCL 专门维护了 19 项 `MatchingDeviceId` 黑名单将其标记为 `GraphicsCard.Type.DISPLAY_ONLY` 并在硬件判定前先行剔除，同时针对 AMD APU（如 `Radeon 780M`、`Strix Halo 8060S`、`RX Vega 8/11` vs 独显 `RX Vega 56/64`）编写了精确型号正则修正 `DacType` 误判，还在 `LinuxGPUDetector` 中原生兼容了国产 **摩尔线程（`Moore Threads MTT`）** 与 **兆芯（`zx`）** 显卡识别！

* **MorphCraft 吸纳落位方案**：
  * **落位 `crates/core-java/src/gpu.rs`（默认开启独显绑定，注意 HMCL `GameSettings.highPerformance` 历史默认值为 `false` 导致很多新手不知道去开，MorphCraft 应在默认模式即设为 `true`！）**（登记 `THIRD_PARTY_NOTICES.md`：`LauncherHelper.java`、`WindowsGPUDetector.java`、`LinuxGPUDetector.java`、`DefaultLauncher.java`）：
    1. Windows 下使用 `winreg` crate 访问 `RegKey::predef(HKEY_CURRENT_USER).create_subkey("Software\\Microsoft\\DirectX\\UserGpuPreferences")`，**强制通过 `dunce::simplified()` 剥离 `\\?\` 前缀并统一将 `/` 替换为 `\`**；若发现 `javaw.exe` 位于我们托管的深度目录且总长 `> 240` 字符，复用 1.1 节的 `C:\Users\Public\MorphCraft\junctions\` 短路径跳板后再写注册表。
    2. Linux 下除完整移植 NVIDIA 闭源驱动三件套环境变量外，**补齐 HMCL 尚未覆盖的 AMD / Intel Arc / Nouveau Mesa 开源驱动双显卡场景**：当检测到 `1 INTEGRATED + 1 DISCRETE` 且独显驱动为 `amdgpu` / `xe` / `i915` / `nouveau` 时，自动向子进程注入 **`DRI_PRIME=1`**！

---

#### 2.2 宿主机物理内存动态评估分段线性数学公式（`Total RAM` + `Available RAM` 实时感知）

* **上游源码定位**：
  * `HMCL/src/main/java/org/jackhuang/hmcl/game/HMCLGameRepository.java:L502-L539` -> `HMCLGameRepository::getAutoAllocatedMemory`
  * `HMCL/src/main/java/org/jackhuang/hmcl/game/HMCLGameInstance.java:L568-L580, L646-L647` -> `HMCLGameInstance::getLaunchOptions`
  * `HMCL/src/main/java/org/jackhuang/hmcl/setting/GameSettings.java:L51-L59` -> `GameSettings.SUGGESTED_MEMORY`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/util/platform/hardware/PhysicalMemoryStatus.java:L12-L26`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/util/platform/windows/WindowsHardwareDetector.java:L174-L271` -> `getTotalMemorySize`, `getFreeMemorySize`, `getPageFileConfiguration`
  * `HMCL/src/main/java/org/jackhuang/hmcl/game/LauncherHelper.java:L633-L637, L691-L695`

* **核心机制拆解**：
  HMCL 区分了**“手动模式初始推荐静态值”**与**“自动模式（`autoMemory = true`，默认开启）每次点击启动瞬间的实时动态计算值”**两套公式：

  1. **启动期实时动态内存评估核心公式（`HMCLGameRepository::getAutoAllocatedMemory`）**：
     * **输入采集**：启动前即时调用 Win32 `Kernel32::GlobalMemoryStatusEx` 读取宿主机总物理内存 $T = \text{ullTotalPhys}$ 与当前可用空闲物理内存 $A = \text{ullAvailPhys}$（Linux 读取 `/proc/meminfo` 的 `MemTotal` 与含可回收页缓存的 `MemAvailable`），单位均为 **Bytes**。
     * **第一步：按目标 Java 位数确定安全上下界 $[M_{\min}, M_{\max}]$**：
       * **32 位 Java (`Bits.BIT_32`)**：$M_{\min} = 256\text{ MiB}$，$M_{\max} = 768\text{ MiB}$（见 `GitHub#6638`：严格封顶 768 MiB！）。
       * **64 位 Java (`Bits.BIT_64`)**：$M_{\min} = 512\text{ MiB}$，$M_{\max} = 24\text{ GiB} = 24576\text{ MiB}$。
       * 异常短路：若 $T \le M_{\min}$ 或 $A < 0$，返回 `-1`（不生成 `-Xmx`）。
     * **第二步：扣除堆外与启动器预留内存，计算有效可支配内存 $U$（`usable`）**：
       设定基础保留常量 $R = 256\text{ MiB}$，并设 $\lfloor T / 16 \rfloor$ 为极端后台占用下操作系统可通过页面交换腾出的保底基线：
       $$U = \max\left(\max\left(A,\ \left\lfloor \frac{T}{16} \right\rfloor\right) - 256\text{ MiB},\ 0\right)$$
     * **第三步：三段递减斜率（`0.8 -> 0.4 -> 0.2`）分段线性映射**：
       定义两个分段拐点 $K_1 = 8\text{ GiB}$，$K_2 = 16\text{ GiB}$，计算原始建议字节数 $S$：
       $$S = \begin{cases} \lfloor 0.8 \times U \rfloor, & 0 \le U \le 8\text{ GiB} \\ \lfloor 6.4\text{ GiB} + 0.4 \times (U - 8\text{ GiB}) \rfloor, & 8\text{ GiB} < U \le 16\text{ GiB} \\ \lfloor 9.6\text{ GiB} + 0.2 \times (U - 16\text{ GiB}) \rfloor, & U > 16\text{ GiB} \end{cases}$$
     * **第四步：`1 MiB` 向下位掩码取整与区间钳制**：
       $$\text{Result}_{\text{bytes}} = \text{clamp}\left(S \ \& \ \sim\text{0xFFFFF},\ M_{\min},\ M_{\max}\right), \quad \text{Xmx}_{\text{MiB}} = \frac{\text{Result}_{\text{bytes}}}{1024^2}$$

  2. **手动模式滑块默认静态基准值公式（`GameSettings.SUGGESTED_MEMORY`）**：
     当用户切至手动分配时的初始默认值仅取决于总物理内存 $T_{\text{MiB}}$：
     $$\text{SUGGESTED\_MEMORY} = \begin{cases} 8192, & T_{\text{MiB}} \ge 32768 \\ \max\left(\text{round}\left(\frac{T_{\text{MiB}}}{4 \times 128}\right) \times 128,\ 256\right), & T_{\text{MiB}} < 32768 \end{cases}$$

  3. **典型中国玩家机型配置下 `getAutoAllocatedMemory`（64 位 Java）计算结果对照表**：

     | 机型总内存 $T$ | 启动时可用空闲内存 $A$（假设后台微信/浏览器占用后） | 有效基数 $U = A - 256\text{MiB}$ | 命中斜率区间 | 最终分配 `-Xmx` | 留给 OS + JVM 堆外 (Metaspace/DirectBuffer/显存映射) 余量 |
     | :--- | :--- | :--- | :--- | :--- | :--- |
     | **4 GiB** (`4096 MiB`) | `1800 MiB` | `1544 MiB` | `<= 8 GiB` (`0.8x`) | **`1235m`** | `565 MiB`（保住系统不触发剧烈抖动死机） |
     | **8 GiB** (`8192 MiB`) | `4500 MiB` | `4244 MiB` | `<= 8 GiB` (`0.8x`) | **`3395m`** | `1105 MiB`（原版/轻中度 Mod 甜点位） |
     | **16 GiB** (`16384 MiB`) | `10500 MiB` (`~10.25 GiB`) | `10244 MiB` (`10.004 GiB`) | `8~16 GiB` (`6.4G + 0.4x`) | **`7374m`** (`~7.2 GiB`) | `3126 MiB`（畅玩百模整合包 + 光影，不挤爆物理内存） |
     | **32 GiB** (`32768 MiB`) | `24000 MiB` (`~23.44 GiB`) | `23744 MiB` (`23.19 GiB`) | `> 16 GiB` (`9.6G + 0.2x`) | **`11299m`** (`~11.0 GiB`) | `12701 MiB`（抑制超大堆引发的 G1GC 单次扫描长卡顿） |
     | **64 GiB+** (`65536 MiB`) | `52000 MiB` (`~50.78 GiB`) | `51744 MiB` (`50.53 GiB`) | `> 16 GiB` (`9.6G + 0.2x`) | **`16908m`**（最高封顶 `24576m`） | `> 35 GiB` |

* **魔鬼细节 / 隐藏防崩点**：
  1. **为什么 32 位 Java 自动上限被死死钉在 `768 MiB`？（`HMCL#6638` & `LauncherHelper.java:L633`）**：
     32 位 Windows 进程用户态虚拟地址空间总共只有 `2 GiB`。如果给 `-Xmx` 分了 `1024m`~`1536m`，JVM 堆在启动瞬间就会霸占一多半连续虚拟地址，留给 OpenGL 显卡驱动用户态纹理映射、LWJGL DirectByteBuffer 以及线程栈的地址空间不足 `500MB`，玩家一进存档就会报令人费解的 `OutOfMemoryError: Failed to create a thread` 或 `GL_OUT_OF_MEMORY`（明明任务管理器里物理内存还剩十几 GB！）。封顶 `768 MiB` + 手动 `> 1536 MiB` 强警告完美根治此坑。
  2. **整合包显式 `-Xmx` 自动退让守则（`HMCLGameInstance.java:L646-L647`）**：
     当 `autoMemory == true` 时，若从整合包 `modpack.cfg` 注入的 `javaArguments` 中已经包含以 `-Xmx` 开头的参数（或用户在自定义 JVM 参数/`@argfile` 中写了 `-Xmx`），启动器自动将 `maxMemory` 清零退让，绝不篡改整合包作者的定制内存配置。
  3. **国内玩家“听信网传优化教程手动关闭 Windows 虚拟内存（PageFile）”崩溃诊断（`WindowsHardwareDetector.java:L174-L245`）**：
     国内贴吧/短视频充斥着“SSD 必须关闭虚拟内存以保护寿命”的误导教程！一旦玩家禁用或手动将 `pagefile.sys` 设得很小（如 `1024MB`），即便 16G 物理内存还剩 3G 空闲，Windows Commit Charge（提交电荷上限）也会在 MC + 浏览器同时申请虚拟内存提交时直接耗尽，触发 `hs_err_pid` `Native memory allocation (malloc) failed` 闪退！HMCL 专门通过 `Psapi::EnumPageFilesW` 与读取注册表 `HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management -> PagingFiles` 解析出 `PageFileConfiguration.Mode` (`SYSTEM_MANAGED` / `MANUAL` / `MIXED`) 与手动上限字节数写入诊断日志，一眼定位“禁用虚拟内存引发的假性内存不足崩溃”！

* **MorphCraft 吸纳落位方案**：
  * **落位 `crates/core-java/src/memory.rs`**（登记 `THIRD_PARTY_NOTICES.md`：`HMCLGameRepository.java`、`WindowsHardwareDetector.java`）：
    1. 完整移植 `getAutoAllocatedMemory` 三段斜率动态评估公式与 32 位 `768 MiB` 防崩红线，并在其基础上叠加**“实例规模感知封顶（Instance-Aware Cap）”**：
       * 若当前实例为**纯原版或仅含性能优化轻模组（`mods` 数量 `< 15`）**，即使宿主机有 64GB 空闲内存，也将自动分配上限温和收敛在 `4096m ~ 6144m`（避免原版分 16G 堆白占内存）；
       * 若检测到重度整合包（`mods >= 150`）且宿主机 `usable` 过低导致算出的 `-Xmx < 4096m`，同时读取到 Windows `PagingFiles` 被用户手动禁用或设小，在启动前或 OOM 崩溃弹窗（Phase 5 `FixAction::OutOfMemory`）中**精准提示：“检测到系统虚拟内存被手动禁用/限制过小，建议恢复为【系统管理的大小】并关闭后台高占用程序”**！

---

#### 2.3 全世代 JVM GC、C2 JIT 编译器、前沿 JDK (Java 24~26) 与 Log4j2 纵深防御参数矩阵

* **上游源码定位**：
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/launch/DefaultLauncher.java:L113-L265, L375-L386, L461-L488` -> `DefaultLauncher::generateCommandLine`, `DefaultLauncher::extractLog4jConfigurationFile`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/util/platform/CommandBuilder.java:L118-L254` -> `addDefault`, `addUnstableDefault`
  * `HMCL/src/main/java/org/jackhuang/hmcl/game/HMCLGameLauncher.java:L170-L218` -> `appendJvmArgs`, `extractLwjglUnsafeAgent`
  * `HMCL/src/main/java/org/jackhuang/hmcl/util/NativePatcher.java:L50-L59, L146-L158` -> `needPatchMemoryUtil`, `patchNative`
  * `HMCLCore/src/main/java/org/jackhuang/hmcl/util/Base64Utils.java:L60-L75` -> `shouldDisableBase64Intrinsics`
  * `HMCLCore/src/main/resources/assets/game/log4j2-1.7.xml` & `log4j2-1.12.xml`

* **核心机制拆解 —— HMCL 全世代 JVM 默认调优与防崩参数精确生成总表**：
  所有参数均经由 `CommandBuilder::addDefault` / `addUnstableDefault` 注入（若用户在自定义参数或 `@argfile` 中显式配置了同名 `-D`、`-X` 或 `-XX:[+-]Key` / `-XX:Key=Val`，甚至指定了其他垃圾回收器如 `-XX:+UseZGC` / `-XX:+UseShenandoahGC`，启动器默认项**自动静默退让**）：

  | 参数分类 | 精确触发条件（Java 版本 / 位数 / 硬件 / MC 版本） | 注入的精确 JVM 参数 | 解决的底层性能痛点或防崩目的 |
  | :--- | :--- | :--- | :--- |
  | **栈空间防崩** | `!is64bit`（32 位 Java） | `-Xss1m` | 32 位 HotSpot 默认线程栈仅 `320KB`（64 位为 `1MB`），MC 1.13+ 初始化 DataFixerUpper 递归极深必抛 `StackOverflowError` |
  | **高级选项解锁** | 开启优化参数（默认 `true`） | `-XX:+UnlockExperimentalVMOptions`<br>`-XX:+UnlockDiagnosticVMOptions` | 解锁下方 `G1NewSizePercent` 及 C2 JIT 编译器内部诊断调优开关（置于所有 `-XX:` 之前！） |
  | **G1GC 帧率稳态组** | `javaVersion >= 8` 且用户未传 `-XX:-UseG1GC` 或任何 `-XX:+Use*GC` | `-XX:+UseG1GC`<br>`-XX:G1MixedGCCountTarget=5`<br>`-XX:G1NewSizePercent=20`<br>`-XX:G1ReservePercent=20`<br>`-XX:MaxGCPauseMillis=50`<br>`-XX:G1HeapRegionSize=32m` | 对齐 MC `20 TPS (50ms/tick)` 预算；抬高年轻代下限至 20% 吸收每帧瞬时分配洪峰；预留 20% 防 To-space Exhausted Full GC；**32MB 大 Region 将 Humongous 阈值拉升至 16MB**，避免高清材质贴图字节数组直接跨代分配引发卡顿 |
  | **废弃 GC 清洗** | `javaVersion >= 9` | 从最终命令行强制移除 `-Xincgc` | 老整合包常见遗留参数，Java 9+ 移除 CMS 增量模式后遇到该参数会直接拒绝启动 (`Unrecognized VM option`) |
  | **异常堆栈保真** | 所有 Java 版本 | `-XX:-OmitStackTraceInFastThrow` | 阻止 HotSpot JIT 对高频抛出的内置异常省略堆栈帧，保障崩溃诊断引擎始终能拿到完整报错行号 |
  | **C2 JIT 重度模组加速组** | `javaVersion <= 8`<br>以及：`is64bit && totalPhysRAM > 4 GiB` | `[<=8]`: `-XX:MaxInlineLevel=15`<br>`[64位 & >4G]`:<br>`-XX:-DontCompileHugeMethods`<br>`-XX:MaxNodeLimit=240000`<br>`-XX:NodeLimitFudgeFactor=8000`<br>`-XX:TieredCompileTaskTimeout=10000`<br>`-XX:ReservedCodeCacheSize=400M`<br>`[>=8]`: `-XX:NmethodSweepActivity=1`<br>`[>=9]`: `-XX:NonNMethodCodeHeapSize=12M`<br>`-XX:ProfiledCodeHeapSize=194M` | **极关键隐形提帧秘籍**：大型整合包经多轮 Mixin/ASM 织入后，主渲染/Tick 方法字节码极易突破 HotSpot 默认 `8000 bytes` 上限而被拒绝 JIT 编译退化为慢几十倍的纯解释执行！关闭 `DontCompileHugeMethods` 并将 CodeCache 扩容至 `400MB`（Java 9+ 显式配平三段 CodeHeap 防止大小不匹配报错），显著提升百模包帧率 |
  | **Lilliput 紧凑对象头** | `is64bit && javaVersion in 25..=26` | `-XX:+UseCompactObjectHeaders` | 启用 JDK 25+ (JEP 450/519) 64 位对象头压缩（从 96/128 bit 压至 64 bit），直接为现代大型模组包降低 **10%~20% 堆内存占用** 并提升 CPU 缓存命中率 |
  | **前沿 JDK 模块/Unsafe 兼容** | `javaVersion == 16`<br>`javaVersion in 24..=25` | `[==16]`: `--illegal-access=permit`<br>`[24..=25]`: `--sun-misc-unsafe-memory-access=allow` | 兼容 Java 16 强封装过渡期老 Mod 反射，以及压制 JEP 498 对 Netty/LWJGL 调用 `sun.misc.Unsafe` 的警告与拦截 |
  | **Java 25/26 + LWJGL 3.4.1 热补丁** | `javaVersion in 25..=26` 且依赖含 `org.lwjgl:lwjgl:3.4.1` | `-javaagent:<libraries>/.../lwjgl-unsafe-agent-<ver>.jar` | 规避 `LWJGL#1111`：`LWJGL 3.4.1` 的 `MemoryUtil` 在 JDK 25/26 下初始化崩溃（用户授权 `allowAutoAgent` 后自动注入字节码修补 Agent） |
  | **HotSpot Base64 漏洞规避** | `arch == X86_64` 且命中 `CVE-2026-114938` 受影响版本（如 `17.0.6..17.0.21.1`、`<21.0.13.1`、`<25.0.5.1`） | `-XX:-UseBASE64Intrinsics` | 禁用存在越界/损坏缺陷的 x86_64 AVX/SIMD Base64 内联汇编指令，防止特定皮肤材质 Base64 解码触发 JVM Crash 或安全风险 |
  | **跨平台 LWJGL 替换兼容** | ARM64 / LoongArch64 / RISC-V 替换原生 LWJGL 版本后检测到实例装有 `sodium` (钠) | `-Dsodium.checks.issue2561=false` | 防止 Sodium 自检发现运行期 LWJGL 版本与原版清单不一致而主动弹窗拒绝启动（`Sodium#2561`） |
  | **字符集与标准流** | `javaVersion < 19` vs `javaVersion >= 19` | `-Dfile.encoding=<NATIVE_CHARSET>`<br>`[<19]`: `-Dsun.stdout/stderr.encoding=<CS>`<br>`[>=19]`: `-Dstdout/stderr.encoding=<CS>` | 解决中文 Windows 下模组配置文件读写乱码及 Java 19+ (JEP 400) 游戏日志输出至启动器控制台乱码 |
  | **远古 FML 证书豁免** | 所有版本（默认生成时） | `-Dfml.ignoreInvalidMinecraftCertificates=true`<br>`-Dfml.ignorePatchDiscrepancies=true` | 防止 1.7.10~1.12.2 Forge 因 Mojang 签名块剥离或 OptiFine/JarMod 字节码修改触发 FML 自杀退出 |
  | **Log4j2 RCE (CVE-2021-44228) 纵深防御** | 全版本四项属性 + `MC >= 1.7` 按 `1.12` 分界释放独立 `log4j2.xml` | `-Djava.rmi.server.useCodebaseOnly=true`<br>`-Dcom.sun.jndi.rmi.object.trustURLCodebase=false`<br>`-Dcom.sun.jndi.cosnaming.object.trustURLCodebase=false`<br>`-Dlog4j2.formatMsgNoLookups=true`<br>`-Dlog4j.configurationFile=<inst>/log4j2.xml` | **关键魔鬼细节**：MC `1.7 ~ 1.11.2` 使用的 `Log4j 2.0-beta9` **根本不识别 `formatMsgNoLookups=true` 也不支持 `%msg{nolookups}`**！因此 HMCL 对 `< 1.12` 专门释放含 `<RegexFilter regex=".*\$\{[^}]*\}.*" onMatch="DENY"/>` 的 `log4j2-1.7.xml`，在日志入口直接丢弃一切 `${jndi:...}` 攻击载荷！ |

* **魔鬼细节 / 隐藏防崩点**：
  * **Java 9+ 分段代码堆（Segmented Code Cache）配额等式约束（`DefaultLauncher.java:L231-L235`）**：
    如果只设 `-XX:ReservedCodeCacheSize=400M` 并在 Java 9+ 调整子堆，必须注意 `NonNMethodCodeHeapSize (12M) + ProfiledCodeHeapSize (194M) + NonProfiledCodeHeapSize` 三者之和不能超出 `ReservedCodeCacheSize (400M)`（此处剩余 `194M` 自动分配给 `NonProfiledCodeHeapSize`，`12 + 194 + 194 = 400M` 严丝合缝！），否则 JVM 启动会直接报 `Invalid code heap sizes` 退出！
  * **ZGC 与 G1GC 的理性取舍**：HMCL 即使在 Java 21+ 依然默认采用精调后的 **G1GC**（而非默认强推 `-XX:+UseZGC -XX:+ZGenerational`），但通过 `res.noneMatch(arg -> arg.startsWith("-XX:+Use") && arg.endsWith("GC"))` 为极客留出了无损切换通道。原因在于：分代 ZGC 虽然停顿极低，但在 Windows 上需要虚拟内存多重映射（对关闭/限制 PageFile 的国内机器更敏感）且吞吐量与常驻内存开销（RSS）略高于 G1GC；在 8G~16G 主流机型上，G1GC 是最稳妥的零事故默认值，而分代 ZGC（Java 21~22 需 `-XX:+UseZGC -XX:+ZGenerational`，**注意 Java 23+ 分代已成为唯一模式，Java 24 彻底废弃移除 `ZGenerational` 参数**！）适合作为 MorphCraft「极客模式 -> 16GB+ 大内存超低延迟预设」的一键可选档位！

* **MorphCraft 吸纳落位方案**：
  * **落位 `crates/core-java/src/jvm_args.rs`**（登记 `THIRD_PARTY_NOTICES.md`：`DefaultLauncher.java`、`CommandBuilder.java`、`Base64Utils.java`、`log4j2-1.7.xml`、`log4j2-1.12.xml`）：
    1. 完整复刻上方全世代参数生成矩阵、`@argfile` 冲突避让扫描器以及 `1.7` / `1.12` 双版本 `log4j2.xml` 自动释放逻辑。
    2. 在「极客模式 -> GC 策略」提供两个经过严格版本校验的预设切换：
       * **`Balanced (G1GC - 默认推荐)`**：采用上方 HMCL 验证过的 G1 + C2 JIT 400M CodeCache + JDK 25 `UseCompactObjectHeaders` 组合；
       * **`Low-Latency (Generational ZGC - 需 Java 21+ 且物理内存 >= 16GB)`**：自动按目标 Java 主版本号精确分流——`Java 21..=22` 注入 `-XX:+UseZGC -XX:+ZGenerational`；`Java >= 23` 仅注入 `-XX:+UseZGC`（**严禁在 Java 24+ 注入已移除的 `-XX:+ZGenerational` 导致启动失败！**）。

---

### 3. 【Phase 6 核心拼图】Terracotta（陶瓦联机）/ `EasyTier` / `Scaffolding` 开源跨启动器联机协议深度拆解

#### 3.1 Terracotta 守护组件分发校验、免管理员 `no-tun` 用户态组网机制与双频状态机

* **上游源码定位**：
  * `HMCL/src/main/resources/assets/terracotta.json:L1-L90`
  * `HMCL/src/main/java/org/jackhuang/hmcl/terracotta/TerracottaMetadata.java:L37-L189`
  * `HMCL/src/main/java/org/jackhuang/hmcl/terracotta/TerracottaBundle.java:L34-L183`
  * `HMCL/src/main/java/org/jackhuang/hmcl/terracotta/TerracottaNodeList.java:L21-L90`
  * `HMCL/src/main/java/org/jackhuang/hmcl/terracotta/TerracottaState.java:L27-L350`
  * `HMCL/src/main/java/org/jackhuang/hmcl/terracotta/TerracottaManager.java:L45-L375`
  * `HMCL/src/main/java/org/jackhuang/hmcl/terracotta/provider/GeneralProvider.java:L1-L22` & `MacOSProvider.java:L1-L80`
  * `HMCL/src/main/java/org/jackhuang/hmcl/ui/terracotta/TerracottaControllerPage.java:L58-L607` & `TerracottaPage.java:L30-L112`

* **核心机制拆解**：
  1. **跨平台二进制分发、国内三镜像源级联与双层 `SHA-512` 强校验（`terracotta.json` + `TerracottaBundle`）**：
     * HMCL 通过内置 `terracotta.json` 锁定配套的开源 Rust 联机核心版本（当前基准 `burningtnt/Terracotta` `v0.4.2`），覆盖 **9 大 64 位原生平台**：`windows-x86_64`, `windows-arm64`, `macos-x86_64`, `macos-arm64`, `linux-x86_64`, `linux-arm64`, `linux-loongarch64`（新世界 ABI）, `linux-riscv64`, `freebsd-x86_64`（不支持 32 位及 `< Windows 10` 系统）。
     * **国内极速多源回退链**：当 `RegionUtils.MACHINE_REGION`（结合时区 `tzdb`、`Locale` 与 Win32 `GetUserGeoID` 综合判定）为 `"CN"` 时，按以下优先级拉取 `terracotta-${version}-${classifier}-pkg.tar.gz`：
       1. Gitee Release：`https://gitee.com/burningtnt/Terracotta/releases/download/...`
       2. 腾讯云原生构建 CNB：`https://cnb.cool/HMCL-Terracotta/Terracotta/-/releases/download/...`
       3. 社区 Alist 镜像：`https://alist.8mi.tech/d/mirror/HMCL-Terracotta/Auto/...`
       4. GitHub Release 官方兜底：`https://github.com/burningtnt/Terracotta/releases/download/...`
     * **外层归档 + 内层单文件双层 `SHA-512` 校验**：下载 `.tar.gz` 时先验总包 `SHA-512`；`TerracottaBundle::install` 流式解包时通过 `DigestOutputStream("SHA-512")` 对包内每个可执行文件/动态库逐一核对独立 `SHA-512` 并还原 Unix `PosixFilePermissions`，任一字节失配立即 `deleteDirectory(root)` 彻底清场。
  2. **虚拟网卡（TUN）vs 免管理员权限 `no-tun` 用户态端口转发模式真相**：
     * 核查 `terracotta.json` 的文件清单与 `GeneralProvider.java` 的启动命令（`terracotta-0.4.2-<platform> --hmcl <portTransferFile>`）可见一个极具工程价值的事实：**在 Windows 10/11、Linux 与 FreeBSD 上，分发包内根本不含 `wintun.dll` 驱动，也无需请求 UAC 管理员或 `sudo` 提权**！
     * **底层运作原理（EasyTier `no-tun` 用户态协议栈 + 本地回环映射 + `224.0.2.60:4445` 伪多播注入）**：
       * 传统联机工具依赖创建系统级 TUN/TAP 虚拟网卡并改写全局路由表，不仅强制要求管理员权限，还极易被 **360/火绒/Defender 拦截驱动加载**，甚至触发**高校校园网锐捷/Dr.COM 客户端的“多网卡共享防代理检测”直接踢断校园网**！
       * Terracotta 依托 EasyTier 内置的 **`no-tun`（免虚拟网卡用户态 `smoltcp` TCP/UDP 协议栈与端口转发）** 模式完美绕开了系统驱动层：
         1. **房主端（Host）**：嗅探本机 MC「对局域网开放」监听的本地端口，在 EasyTier 用户态虚拟网（默认基准虚拟 IP `10.144.144.1`）内暴露该 MC 端口及 Scaffolding 协调端口；
         2. **房客端（Guest）**：在纯用户态连入同一 EasyTier 虚拟网后，在**房客本机 `127.0.0.1` 动态绑定一个空闲本地 TCP 代理端口 `<local_mapped_port>`**（即 `TerracottaState.GuestOK.url` 返回给 UI 展示的“备用联机地址”），将发往该端口的 MC 流量经 EasyTier P2P 加密隧道透明转发至房主虚拟 IP 的 MC 端口；同时在房客本机向 **`224.0.2.60:4445`** 周期发送标准 Minecraft 局域网发现 UDP 多播包（`[MOTD]...陶瓦联机大厅[/MOTD][AD]<local_mapped_port>[/AD]`），使玩家打开「多人游戏」无需手输地址即可双击直连！
       * *唯一例外（`MacOSProvider.java`）*：Terracotta 在 macOS 分发了附加的 `.pkg` 安装包，首次安装时调用 `osascript -e "do shell script \"installer -pkg ... -target /\" with administrator privileges"` 部署 `/Applications/terracotta.app`。而 MorphCraft 作为纯 Rust 原生应用可直接内嵌 EasyTier 用户态 `no-tun` 引擎，连 macOS 也能实现零 `.pkg` 免提权运行！
  3. **本地随机端口 IPC 握手、区域公共节点注入与焦点自适应轮询状态机（`TerracottaManager` & `TerracottaState`）**：

     ```mermaid
     stateDiagram-v2
         [*] --> Bootstrap
         Bootstrap --> Uninitialized: 本地无组件或存在旧版
         Bootstrap --> Launching: SHA-512 校验就绪
         Uninitialized --> Preparing: 在线下载 / 拖入本地 .tar.gz (CAS 抢占 Fence)
         Preparing --> Launching: 解压且双层 SHA-512 通过
         Preparing --> Fatal: 网络或校验异常 (可恢复)
         Launching --> Unknown: 守护进程写出 {"port": N}
         Unknown --> Waiting: GET /state (index 单调递增)
         Waiting --> HostScanning: GET /state/scanning?player=...&public_nodes=...
         HostScanning --> HostStarting: 捕获本机 MC 局域网广播端口
         HostStarting --> HostOK: EasyTier 组网成功，返回 room 口令与 profiles
         Waiting --> GuestConnecting: GET /state/guesting?room=...&player=...&public_nodes=...
         GuestConnecting --> GuestStarting: 解析打洞难度 (EASIEST/SIMPLE/MEDIUM/TOUGH)
         GuestStarting --> GuestOK: 握手成功，返回本地映射 url 与 profiles
         HostOK --> Exception: HOST_ET_CRASH / PING_SERVER_RST (房主退档自动关房)
         GuestOK --> Exception: PING_HOST_FAIL / PING_HOST_RST / GUEST_ET_CRASH / SCAFFOLDING_INVALID_RESPONSE
     ```

     * **无固定端口冲突的临时文件握手（`TerracottaManager::launch`）**：创建随机临时路径 `<tmpdir>/hmcl-terracotta-<rand>/http`，以 `--hmcl <path>` 启动子进程；子进程在 `127.0.0.1` 绑定随机空闲 HTTP 端口后原子写出 `{"port": 12345}`（若子进程已退出且满 `10s` 仍无文件则判启动失败进入 `Fatal(TERRACOTTA)`）。
     * **动态公共中继/打洞节点下发（`TerracottaNodeList::fetch`）**：请求 `https://terracotta.glavo.site/nodes` 获取 `[{"url": "tcp://...", "region": "CN"}]` 节点池，过滤出匹配当前机器 `MACHINE_REGION`（或 `region` 为空）的节点，在调用 `GET http://127.0.0.1:<port>/state/scanning`（建房）与 `/state/guesting`（加房）时通过多值 Query 参数 `public_nodes=<url>` 动态注入。
     * **焦点感知双频轮询与 `isForkOf` 局部刷新优化**：后台守护线程在 HMCL 窗口聚焦且停留在联机页时以 **`500ms` (2Hz)** 轮询 `GET /state`；一旦窗口失焦或切回主页，自动通过 `LockSupport.parkUntil` 降频至 **`15s` 一次**！每个状态携带全局单调递增的 `index` 与玩家列表距上次变动的偏移 `profile_index`——当 `this.index - legacyState.index <= profileIndex` 时（`isForkOf == true`），UI 仅原地更新 `PlayerProfileUI` 列表节点而不触发整页过场动画闪烁。

* **魔鬼细节 / 隐藏防崩点**：
  1. **Windows 随包自带 `VCRUNTIME140.DLL` 防纯净版系统启动秒崩（`terracotta.json:L8, L15`）**：
     国内大量网吧精简版或新装 Windows 10/11 系统未安装 MSVC 2015-2022 运行库，动态编译的 Rust (MSVC ABI) 二进制直接运行会因缺失 `VCRUNTIME140.DLL` 静默退出（Exit Code `0xC0000135`）。Terracotta 在 `windows-x86_64` 与 `windows-arm64` 包内同级附带了经 SHA-512 校验的 `VCRUNTIME140.DLL`！（提示：MorphCraft 自身的 Rust Workspace 编译 Windows 发布包时，亦可在 `.cargo/config.toml` 配置 `target-feature=+crt-static` 或由 NSIS/MSI 安装器与便携包同目录携带 WebView2/VC 运行时检查）。
  2. **`isLocalBundleValid()` 的 `50MB` 累计读取熔断阀（`TerracottaBundle.java:L166-L173`）**：
     启动校验本地联机组件 `SHA-512` 时，内置了 `if (total >= 50 * 1024 * 1024) return false;` 硬上限——防止本地目录被恶意或异常替换为数 GB 的巨型文件导致启动器 IO 线程长时间阻塞假死！
  3. **在线下载途中支持“拖入本地包秒切管”的无锁 Fence 设计（`TerracottaState.Preparing::requestInstallFence`）**：
     `Preparing` 状态内部持有一个 `AtomicBoolean hasInstallFence`。当国内个别网络拉取镜像极慢时，用户点击界面下方的备用链接用浏览器下好 `.tar.gz` 直接拖进窗口，`TerracottaManager::install` 会调用 `previousPreparing.requestInstallFence()` (`compareAndSet(true, false)`) 原子夺取安装权；正在下载的 `FileDownloadTask` 在下一次 `write()` 回调执行 `checkCancellation()` 时检测到 `!hasInstallFence()` 立即抛 `CancellationException` 优雅中止并让路给本地秒装！
  4. **联机拉起游戏强制旁路离线本地皮肤服（`TerracottaPage.java:L63` & `TerracottaControllerPage.java:L207`）**：
     联机页的一键启动游戏按钮显式调用 `launcherHelper.setDisableOfflineSkin()`（对应 `OfflineAccount::logInWithoutSkin`），与我们在 Stage 4-B 推导的结论完全印证：彻底避免离线账号挂载 `127.0.0.1` 临时 RSA 签名的本地 Yggdrasil 皮肤服导致联机房主与房客间材质验签报错。

---

#### 3.2 房间口令（Room Code）Base34 去混淆编码与模 7 校验和算法

为了确保 MorphCraft 生成与解析的联机口令能够与 **HMCL（陶瓦联机）**、**PCL2 CE** 等支持开源 `Scaffolding-MC` 生态的启动器 **100% 双向跨启动器互通**，必须精确实现 `Scaffolding-MC` 房间码规范：

1. **标准口令拓扑格式（总长 21 字符）**：
   ```text
   U/NNNN-NNNN-SSSS-SSSS
   │ └───────┘ └───────┘
   │     │         └── 8 位 Base34 网络密钥 -> EasyTier Network Secret: "SSSS-SSSS"
   │     └──────────── 8 位 Base34 网络标识 -> EasyTier Network Name:   "scaffolding-mc-NNNN-NNNN"
   └────────────────── 固定协议前缀 "U/"（支持用户输入时容错忽略大小写、前后空白或全角连字符）
   ```
   * *真实映射示例*：口令 `U/YNZE-U61D-2206-HXRG` $\implies$ EasyTier 网络名 `scaffolding-mc-YNZE-U61D`，EasyTier 网络密钥 `2206-HXRG`。

2. **去视觉混淆 Base34 字符表（剔除大写字母 `I` 与 `O`，防与数字 `1`、`0` 混淆）**：
   共 $10 + 24 = 34$ 个字符，依序映射为数值 $v \in [0, 33]$：
   ```text
   Index:  0  1  2  3  4  5  6  7  8  9 | 10 11 12 13 14 15 16 17 | 18 19 20 21 22 | 23 24 25 26 27 28 29 30 31 32 33
   Char :  0  1  2  3  4  5  6  7  8  9 |  A  B  C  D  E  F  G  H |  J  K  L  M  N |  P  Q  R  S  T  U  V  W  X  Y  Z
                                                                  ▲ (无 I)         ▲ (无 O)
   ```

3. **小端序（Little-Endian）Base34 大整数模 7 校验和约束**：
   * 抽取出除去 `U/` 与 `-` 后的 16 个有效字符 $c_0, c_1, \dots, c_{15}$，查表得到对应数值 $v_0, v_1, \dots, v_{15} \in [0, 33]$。
   * 按**小端序**构造 Base34 整数 $V$，合法房间码**必须能够被 7 整除**：
     $$V = \sum_{i=0}^{15} v_i \cdot 34^i \equiv 0 \pmod 7$$
   * **数学简化与 Rust `u128` 零溢出原生计算**：
     由于 $34^{16} \approx 3.189 \times 10^{24} < 2^{82} \ll 2^{128} - 1$（且因 $34 \equiv -1 \pmod 7$，亦有恒等式 $\sum_{i=0}^{15} (-1)^i v_i \equiv 0 \pmod 7$），在 Rust 中无需引入任何第三方 `BigInt` 库，直接用原生 `u128` 即可在纳秒级完成校验与 CSPRNG 口令生成！

---

#### 3.3 `Scaffolding` 跨启动器联机握手协议（Wire Protocol）与 MorphCraft 零信任环境秒同步升维架构

当房主与房客通过上述房间码推导出的网络名 `scaffolding-mc-NNNN-NNNN` 与密钥 `SSSS-SSSS` 在 EasyTier 虚拟网组网成功后，跨启动器身份识别、MC 真实端口获取与在线玩家列表同步均由基于 **TCP 大端序（Big-Endian）二进制帧** 的 **`Scaffolding` 协议** 驱动：

1. **联机中心（房主）零配置自动发现机制**：
   * 房主启动 EasyTier 实例时，将本节点的 EasyTier **Hostname** 设为 **`scaffolding-mc-server-{scaffolding_port}`**（例如 `scaffolding-mc-server-13448`）。
   * 房客接入 EasyTier 网络后枚举 Peer 节点表，匹配主机名正则 `^scaffolding-mc-server-(\d+)$`，即刻定位房主的 EasyTier 虚拟 IPv4（如 `10.144.144.1`）与 Scaffolding TCP 服务端口 `{scaffolding_port}`！

2. **Scaffolding TCP 二进制数据帧格式（全网络字节序 Big-Endian）**：
   * **客户端请求帧（Request）**：
     ```text
     +----------------+-------------------------------+------------------+--------------------------+
     | kind_len (u8)  | kind (ASCII, "{ns}:{action}") | body_len (u32BE) | body ([u8; body_len])    |
     +----------------+-------------------------------+------------------+--------------------------+
     | 1 Byte         | kind_len Bytes (如 "c:ping")  | 4 Bytes          | 0 ~ N Bytes              |
     ```
   * **服务端响应帧（Response）**：
     ```text
     +----------------+------------------+--------------------------+
     | status (u8)    | body_len (u32BE) | body ([u8; body_len])    |
     +----------------+------------------+--------------------------+
     | 0 = OK         | 4 Bytes          | 0 ~ N Bytes              |
     | 32..64 = 协议错误 (如 32 = MC 服务器未开启局域网端口)         |
     | 255 = 未知异常                                               |
     ```

3. **五大核心社区标准指令集（`c:` Namespace —— 跨启动器互通基石）**：

   | 请求类型 (`kind`) | 请求体 (`Request Body`) | 响应体 (`Response Body`, `status=0`) | 交互频次与职责说明 |
   | :--- | :--- | :--- | :--- |
   | **`c:ping`** | `< 32 Bytes` 任意随机探测字节 | 原样返回完全一致的字节流（Echo） | 验证虚拟隧道 TCP 可达性并测量应用层 RTT；超时或 RST 映射为 `PING_HOST_FAIL` / `PING_HOST_RST` |
   | **`c:protocols`** | `\0` 分隔的房客支持协议列表 ASCII 串（如 `c:ping\0c:protocols\0c:server_port\0c:player_ping\0c:player_profiles_list\0c:player_easytier_id`） | `\0` 分隔的房主支持协议列表 ASCII 串 | **核心能力协商机制**！连接建立后首包调用，双端取交集决定后续启用哪些核心或扩展协议 |
   | **`c:server_port`** | 空（`0 Bytes`） | `2 Bytes` 大端序 `u16`（房主 MC 局域网世界真实监听端口；若房主尚未开放局域网则返回 `status = 32`） | 房客获取后立即建立本机 `127.0.0.1:<local_port>` -> `<host_vip>:<mc_port>` 的 `no-tun` 转发并启动本地 `224.0.2.60:4445` LAN 多播伪信标 |
   | **`c:player_ping`** | UTF-8 JSON：`{"name":"玩家名","machine_id":"匿名设备ID","easytier_id":"节点ID","vendor":"MorphCraft 0.1.0"}`（仅双端均协商支持 `c:player_easytier_id` 时带 `easytier_id`） | 空（`0 Bytes`） | 房客**每 5 秒**发送一次心跳保活；`vendor` 字段直接展示在 HMCL / PCL CE / MorphCraft 房间成员列表副标题中！ |
   | **`c:player_profiles_list`** | 空（`0 Bytes`） | UTF-8 JSON 数组：`[{"name":"...","machine_id":"...","vendor":"...","kind":"HOST"\|"GUEST"}]` | 轮询拉取当前房间全体在线成员画像（本机 UI 渲染时将匹配自身 `machine_id` 的房客标记为 `LOCAL`“你”） |

* **MorphCraft 吸纳落位方案 ——「向下 100% 互通 HMCL/PCL CE + 同构自动升维零信任环境差分秒同步」双层架构（`crates/core-p2p`）**：
  登记 `THIRD_PARTY_NOTICES.md`：
  * `HMCL` (`GPL-3.0-or-later`)：`terracotta/*` 状态机与节点发现参考；
  * `EasyTier` (`LGPL-3.0`)：底层 Rust P2P 异地组网与 `no-tun` 用户态转发核心（遵循 LGPLv3 动态链接或独立子进程边界合规集成）；
  * `Scaffolding-MC` 开放协议规范实现。

  **核心架构融合创举（将 Stage 2-C 的零信任环境同步完美嫁接到 Scaffolding `c:protocols` 扩展命名空间上！）**：
  `Scaffolding` 协议天生的 `{namespace}:{action}` 请求帧头与 `c:protocols` `\0` 分隔交集协商，为我们提供了**零破坏性扩展通道**：
  1. **全平台纯用户态 `no-tun` 内核集成**：
     在 `crates/core-p2p` 中默认以 **`no-tun` 免虚拟网卡模式** 驱动 `easytier`（Windows / Linux / macOS 全平台 100% 免管理员权限，告别杀软报毒与校园网多网卡断网；支持自动测速选用社区开源公共节点 + `terracotta.glavo.site/nodes` 兼容节点 + 玩家自建 `easytier-core` 私有节点）。
  2. **异构跨启动器模式（MorphCraft $\leftrightarrow$ HMCL / PCL2 CE）**：
     当在 `c:protocols` 握手中发现对端仅返回 `c:*` 协议集时，自动保持**标准 Scaffolding 兼容态**：无缝同步端口、每 5s 上报 `"vendor": "MorphCraft <ver>"` 心跳、注入本地 `224.0.2.60:4445` 多播发现，实现与使用 HMCL 或 PCL CE 的好友输入同一个 `U/...` 口令零门槛联机！
  3. **同构升维秒同步模式（MorphCraft $\leftrightarrow$ MorphCraft）**：
     当双方在 `c:protocols` 交换列表时，均包含 MorphCraft 专属命名空间协议 **`morphcraft:room_manifest_v1`** 与 **`morphcraft:blob_chunk_v1`**，交集命中即刻解锁 **Phase 6 房间环境差分秒同步状态机**：

     ```rust
     // crates/core-p2p/src/scaffolding.rs
     pub const CORE_PROTOCOLS: &[&str] = &[
         "c:ping",
         "c:protocols",
         "c:server_port",
         "c:player_ping",
         "c:player_profiles_list",
         "c:player_easytier_id",
         // MorphCraft 同构升维扩展协议（异构启动器握手时自动在交集中忽略，100% 向下兼容！）
         "morphcraft:room_manifest_v1",
         "morphcraft:blob_chunk_v1",
     ];

     /// morphcraft:room_manifest_v1 响应载荷（复用 Stage 2-C 零信任安全边界）
     #[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
     pub struct RoomEnvironmentManifest {
         pub mc_version: String,
         pub components: Vec<ComponentRequirement>, // 如 NeoForge 21.1.77
         pub mods: Vec<RoomModEntry>,               // sha256 + sha1 + file_size + 可选 MCIM/Modrinth/CF 公网直链元数据
         pub synced_configs: Vec<RoomConfigEntry>,  // 严格限制在 config/、kubejs/ 白名单相对路径内的非公网配置摘要
     }
     ```
     * **三级极速对齐 + 一键直达进服**：
       1. 房客拿 `RoomEnvironmentManifest` 比对本地 SQLite `cas_blobs` 表——已有的 Mod 直接从 `store/blobs/` **0 流量毫秒级 Hardlink** 入临时/专属联机实例；
       2. 本地缺失但公网可查的开源 Mod，直接走 **`core-net` 国内 MCIM / BMCLAPI 镜像 32 并发满速下载**入 CAS 池（绝不挤占房主脆弱的家庭宽带上行带宽！）；
       3. 仅房主私有的魔改 `config/`、KubeJS 脚本或自制小体积数据包，通过 Scaffolding TCP 隧道发送 `morphcraft:blob_chunk_v1` 分块拉取，**强制校验 `SHA-256`、单文件/总大小配额、Canonical 路径沙箱（严防 `../` 越界）及安全扩展名白名单（严禁传 `.exe/.dll/.bat/.ps1/.vbs/.sh`）**；
       4. 环境 100% 对齐且离线账号自动旁路本地伪皮肤服后，直接携带 `--quickPlayMultiplayer 127.0.0.1:<local_mapped_port>`（MC `< 1.20` 自动降级 `--server 127.0.0.1 --port <local_mapped_port>`）拉起游戏一步进入房主世界！

---

### 4. Stage 4-C 反向输出至 `SPECIFICATION.md` 的 Schema 与架构补强建议清单

综合 Stage 4-C 挖出的全部底层防崩细节与跨启动器联机协议规范，建议在 `00_SYNTHESIS_PLAN.md` 汇总阶段向 `SPECIFICATION.md` 合入以下 **4 项关键架构增强**：

1. **`instances` 表扩充「独显偏好、GC 预设与路径跳板策略」字段 + 新增 `java_runtimes_cache` 表（`crates/core-db`）**：
   * 在 `instances` 表增补 `gpu_preference TEXT NOT NULL DEFAULT 'high_performance'`（`'auto' | 'high_performance' | 'power_saving'`）与 `jvm_gc_preset TEXT NOT NULL DEFAULT 'g1gc_tuned'`（`'g1gc_tuned' | 'zgc_gen' | 'custom'`）；
   * 将本地扫描到的 Java 缓存持久化至 SQLite `java_runtimes_cache (real_path TEXT PRIMARY KEY, fingerprint_key TEXT NOT NULL, major_version INTEGER NOT NULL, full_version TEXT NOT NULL, arch TEXT NOT NULL, vendor TEXT, is_jdk INTEGER NOT NULL, is_managed INTEGER NOT NULL, updated_at INTEGER NOT NULL)`，替代零散 JSON 文件，实现 0ms 启动加载与 `FixAction::WrongJavaVersion` SQL 直查匹配。
2. **`crates/core-launcher` 增设「免管理员 NTFS Directory Junction 特殊路径净化器」与「启动前 Windows `PagingFiles` 虚拟内存风险嗅探器」**：
   * 针对含 `!`、`=` 或老版本非 ASCII 路径，自动挂载 `C:\Users\Public\MorphCraft\junctions\<hash>` 目录联接跳板；
   * 启动与崩溃诊断时读取 `HKLM\...\Memory Management\PagingFiles`，精准识别国内玩家“手动关闭虚拟内存引发的 Native OOM 闪退”。
3. **`crates/core-java` 固化「`dunce` 去 `\\?\` 前缀注册表独显绑定 + 19 款国产虚拟显示器 `DISPLAY_ONLY` 过滤表 + Linux `DRI_PRIME=1` 补强」**：
   * 作为 Code Review 硬性检查项写入规范，杜绝 Rust `std::fs::canonicalize()` 导致 Windows DirectX `UserGpuPreferences` 静默失效。
4. **Phase 6 `crates/core-p2p` 正式确立「EasyTier `no-tun` 免提权内核 + `Scaffolding-MC` (`U/NNNN-NNNN-SSSS-SSSS` Base34 模 7 口令 & `c:*` 协议) 原生兼容 + `morphcraft:*` 房间环境秒同步升维」技术标准**：
   * 既能与国内庞大的 HMCL / PCL2 CE 存量玩家群无缝输入同一口令联机，又能在 MorphCraft 玩家之间提供独步全网的“进房自动补齐整合包 Mod 与魔改配置并一键直连进服”降维体验！

---

## 第 4 站（HMCL）全三切片总收获小结

至此，MorphCraft Pre-Phase **第 4 站（`HMCL-dev/HMCL`, Commit `3d690064adae4a08cc3ab4131531eb19d71fc857`, `GPL-3.0-or-later`）** 全部三个切片深度精读圆满收官！回顾全站，HMCL 作为历经十余年中国大陆数千万玩家极端环境洗礼的标杆开源启动器，为 MorphCraft 贡献了不可替代的四大工程基石：

1. **全世代复合加载器组装圣经（Stage 4-A）**：
   彻底摸清了 `install_profile.json` 新旧 Forge 结构分流、1.5.2 `fmllibs` 遗产补齐、OptiFine `optifine.Patcher` 静默修补提取与 `mods.toml` 剥离、29 行 `HMCLTransformerDiscoveryService` 突破 ModLauncher `mods/` 扫描限制，以及 `LaunchManifestNormalizer` 四代复合加载器（`Forge + OptiFine + LiteLoader` / `NeoForge` / `Cleanroom`）纯函数折叠与 `x-bmclapi-hash` 零流量校验体系。
2. **国内最完备的多账号与外置登录防崩闭环（Stage 4-B）**：
   完整吃透了 Yggdrasil ALI 元数据嗅探、`hmcl://authlib-injector-server:` 拖拽协议、Base64 `prefetched` 启动零网络抖动注入、离线 `OfflinePlayer:<name>` UUID v3 与本地临时皮肤服（及联机自动旁路铁律）、XGP 会员 `/entitlements/mcstore` 隐式权益激活与 `/minecraft/profile` 404 二分诊断，以及微软登录国内 8 大高频报错（含免密验证码登录触发 Xbox 400）的精准中文自救指南。
3. **国产奇葩桌面环境填坑百科与 JVM 自适应调优引擎（Stage 4-C 前半）**：
   收获了 `!` / `=` / `BootstrapLauncher < 0.1.17` 路径误杀 / `options.txt` 历代语言代码大小写防 NPE / `GBK->GB18030` 升格与 Java 19+ `stdout.encoding` 分水岭 / 19 款国产虚拟显示器干扰排除 / 免提权 `HKCU\...\UserGpuPreferences` 独显绑定 / `0.8-0.4-0.2` 三段斜率实时内存分配公式，以及横跨 Java 8 至 Java 26（含 C2 JIT 大方法编译、`UseCompactObjectHeaders`、`CVE-2026-114938` 与 `1.7/1.12` 双轨 `log4j2.xml`）的黄金 JVM 参数矩阵。
4. **零闭源依赖的跨启动器 P2P 联机开放协议底座（Stage 4-C 后半）**：
   彻底解锁了基于 `EasyTier` 免管理员 `no-tun` 用户态组网 + `U/NNNN-NNNN-SSSS-SSSS` Base34 模 7 口令编码 + `Scaffolding` TCP 大端序能力协商协议的完整规范，使 MorphCraft 在 Phase 6 得以同时实现 **“向下兼容 HMCL / PCL CE 跨启动器互通”** 与 **“同构协商升级零信任 CAS+镜像+P2P 房间环境秒同步”** 的终极联机体验！
