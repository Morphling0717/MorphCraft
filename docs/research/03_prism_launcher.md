# 第 3 站：Prism Launcher (`PrismLauncher/PrismLauncher`) 底层源码深度精读笔记

* **上游仓库**：`https://github.com/PrismLauncher/PrismLauncher`（本地隔离路径：`d:\launcher-references\PrismLauncher`）
* **精读基准 Commit Hash**：`40dc36e340238f6966c5f343d2ecd05712079fbc`
* **核心技术栈**：C++23 / Qt 6（`launcher/` 核心引擎） + Java 7/8 兼容无依赖微型启动器包装层（`libraries/launcher/`，编译为 `NewLaunch.jar` 与 `NewLaunchLegacy.jar`）
* **上游开源协议与版权归属核查**：
  * 依据根目录 `COPYING.md:L1-L65, L215-L250` 及各源码文件 SPDX 头部声明，Prism Launcher 主工程采用 **`GNU General Public License v3.0 only` (`GPL-3.0-only`)**（版权归属 `2022-2026 Prism Launcher Contributors` 与 `2021-2022 PolyMC Contributors`），并大量继承了 MultiMC 时期的 **`Apache-2.0`** 代码（`Copyright 2013-2021 MultiMC Contributors`，其中 `launcher/meta/*` 及部分 `launcher/minecraft/launch/*` 未大幅改写文件仍维持纯 `Apache-2.0` 头，其余改写文件为 `GPL-3.0-only` 融合 `Apache-2.0`）。
  * `libraries/launcher/`（Java 启动代理层）采用 **`GPL-3.0-only` 附加独立模块链接例外条款（Linking Exception）**（`COPYING.md:L231-L245`），允许与任何许可证的 Minecraft 本体及第三方闭源 Mod 在同一 JVM 进程内链接运行而不触发传染。
  * **MorphCraft 许可证兼容性策略**：
    1. MorphCraft 主规范（`SPECIFICATION.md` 第 0 节）定位于 `GPL-3.0-or-later`。由于 Prism 新增代码为 `GPL-3.0-only` 且采用 C++/Qt 编写，我们在 Rust (`edition = "2024"`) 中对其声明式组件合并状态机、依赖求解算法与启动期防崩流水线进行**跨语言原生重构实现**（不直接复制粘贴 C++ 代码），可保持 MorphCraft 纯正的 `GPL-3.0-or-later` 授权弹性；若后续随启动器内置独立编译的远古 Applet / `OnlineFixes` 微型 Java 引导代理 Jar，则作为独立子进程产物的该 Jar 可直接遵循 `GPL-3.0-only with Linking Exception` 分发。
    2. 无论跨语言重构还是移植 `Apache-2.0` / `GPL-3.0` 规则表（如 `VersionFilterData` 中的 1.3.2~1.5.2 `fmlLibsMapping` SHA1 校验表），均须在根目录 `THIRD_PARTY_NOTICES.md` 中完整登记 Prism Launcher、PolyMC 与 MultiMC 贡献者的版权归属与协议声明。

---

## Stage 3-A：声明式 Meta 元数据解耦架构与 PackProfile 有序组件栈合并引擎

### 0. `launcher/meta/`、`launcher/minecraft/` 与 `libraries/launcher/` 模块拓扑全景

Prism Launcher 之所以能以极高的代码整洁度同时兼容从 2009 年远古 `rd-132211` / Alpha / Beta、1.5.2 FML、1.7.10~1.12.2 `LaunchWrapper` (Forge + LiteLoader + OptiFine 复合 Tweakers) 直至现代 1.21+ NeoForge / Fabric 及 Apple Silicon / Windows ARM64 原生运行，核心在于它彻底摒弃了传统启动器“在主程序里针对特定 MC 版本写满 `if (version == ...)` 硬编码补丁”的做法，将**版本特殊性全部抽离为静态声明式组件补丁（`VersionFile`）**，再通过**有序组件栈（`PackProfile` -> `LaunchProfile`）**在运行期确定性折叠合并：

```text
PrismLauncher/
├── CMakeLists.txt                              # 定义默认元数据中心 Launcher_META_URL = "https://meta.prismlauncher.org/v1/"
├── launcher/
│   ├── RuntimeContext.h                        # 【跨架构核心】绑定目标 JVM 真实架构 (javaRealArchitecture) 的 [os]-[arch] 分类匹配器
│   ├── FileSystem.cpp                          # 含 Windows 非本地 8-bit 代码页路径自动转 Win32 8.3 短路径 (getPathNameInLocal8bit)
│   ├── MMCZip.cpp                              # 含 jarMods 逆序先入为主归并注入与原版 META-INF 剥离引擎 (createModdedJar)
│   ├── meta/                                   # 【声明式远端元数据三层寻址与校验缓存层 (Apache-2.0)】
│   │   ├── BaseEntity.h/.cpp                   # 抽象实体加载器：本地 SHA256 强校验、坏缓存自动自愈删除、ParsingValidator 双重流式校验
│   │   ├── Index.h/.cpp                        # 第一层 meta/index.json：全局可用组件包 UID 清单与子索引期望 SHA256
│   │   ├── VersionList.h/.cpp                  # 第二层 meta/<uid>/index.json：单组件全版本摘要、父版本推荐查询 (getRecommendedForParent)
│   │   ├── Version.h/.cpp                      # 第三层 meta/<uid>/<version>.json：承载具体 VersionFile 补丁数据的版本实体
│   │   └── JsonFormat.h/.cpp                   # formatVersion (0/1) 校验及 requires / conflicts (equals / suggests) 解析序列化
│   └── minecraft/                              # 【有序组件栈合并引擎与启动流水线层 (GPL-3.0-only & Apache-2.0)】
│       ├── GradleSpecifier.h                   # 五段式 Maven 坐标解析 group:artifact:version[:classifier][@ext] 与三元组 matchName
│       ├── Rule.h/.cpp                         # OS/Arch 准入规则机 (Allow / Disallow / Defer)
│       ├── Library.h/.cpp                      # 依赖库模型：双层 Native Classifier 匹配、${arch} 32/64 展开、MMC-hint 行为修饰
│       ├── VersionFile.h/.cpp                  # 单个声明式补丁内存模型及向 LaunchProfile 折叠的 applyTo() 入口
│       ├── MojangVersionFormat.h/.cpp          # 原生 Mojang 字段读写 (mainClass, minecraftArguments, assetIndex, compatibleJavaMajors)
│       ├── OneSixVersionFormat.h/.cpp          # Prism 扩展补丁读写 (+traits, +tweakers, +jvmArgs, +agents, jarMods, mavenFiles, uid 正则防穿越)
│       ├── ProfileUtils.h/.cpp                 # QSaveFile 原子写入、JSON 行列号错误定位、removeLwjglFromPatch 原版 LWJGL 剥离器
│       ├── VersionFilterData.h/.cpp            # 1.3.2~1.5.2 FML 静态依赖表 (fmlLibsMapping)、LWJGL 剥离白名单、Java 世代时间线
│       ├── Component.h/.cpp                    # 实例内单组件状态包装器：管理共享 Meta 引用与私有 patches/<uid>.json (Customize / Revert)
│       ├── PackProfile.h/_p.h/.cpp             # 实例有序组件栈总控 (mmc-pack.json)：5s 防抖原子保存、上下调序、JarMod/Agent 注入
│       ├── ComponentUpdateTask.h/_p.h/.cpp     # 组件异步加载与依赖求解器：indexOfFirstDependee 前置插入、volatile 孤儿回收、级联版本更新
│       ├── LaunchProfile.h/.cpp                # 【合并终点】折叠所有启用 Component 后的最终运行时配置（高版本库原地替换、Tweaker 后置去重）
│       ├── MinecraftInstance.h/.cpp            # JVM/游戏参数拼装、Intel 核显/Linux Wayland/Switcheroo/Zink 环境注入、stdin 启动脚本生成
│       ├── AssetsUtils.h/.cpp                  # 现代 objects 哈希池与远古 virtual / map_to_resources 资源树双向重构
│       ├── update/                             # 在线准备期任务 (FoldersTask, LibrariesTask, LegacyFMLLibrariesTask, AssetUpdateTask)
│       └── launch/                             # 启动期 13 步流水线 (CreateGameFolders, VerifyJavaInstall, ModMinecraftJar, ExtractNatives, LauncherPartLaunch...)
└── libraries/launcher/                         # 【JVM 进程内引导代理层 (GPL-3.0-only with Linking Exception)】
    ├── org/prismlauncher/EntryPoint.java       # UTF-8 stdin 脚本状态机监听 (PROCEED / LAUNCH / ABORT)，彻底隐藏命令行敏感凭据
    ├── org/prismlauncher/launcher/impl/        # StandardLauncher：MethodHandle 反射拉起与 \u001F 分隔的 gameargs 系统属性导出
    └── legacy/org/prismlauncher/legacy/        # LegacyLauncher / LegacyFrame / OnlineFixes：反射改 .minecraft 静态字段、Applet 窗口与 64x32 皮肤重绘代理
```

---

### 1. 声明式 Meta 三层内容寻址仓库与 `VersionFile` 静态补丁模型

#### 1.1 三层树状 Meta 服务端协议与 SHA-256 级联防篡改缓存

* **上游源码定位**：
  * `CMakeLists.txt:L186, L205` -> `Launcher_META_URL` (`"https://meta.prismlauncher.org/v1/"`) 与 `Launcher_LEGACY_FMLLIBS_BASE_URL` (`"https://files.prismlauncher.org/fmllibs/"`)
  * `launcher/meta/BaseEntity.h:L30-L76` & `launcher/meta/BaseEntity.cpp:L34-L176` -> `Meta::BaseEntity::url()`, `Meta::BaseEntity::isLoaded()`, `Meta::BaseEntityLoadTask::executeTask()`
  * `launcher/meta/Index.h:L31-L69` & `launcher/meta/Index.cpp:L138-L163` -> `Meta::Index::loadVersion()`
  * `launcher/meta/VersionList.cpp:L135-L138, L293-L305` -> `Meta::VersionList::localFilename()`, `Meta::VersionList::getRecommendedForParent()`
  * `launcher/meta/Version.cpp:L83-L86` & `launcher/meta/JsonFormat.cpp:L29-L199` -> `Meta::Version::localFilename()`, `parseIndexInternal()`, `parseVersionListInternal()`, `parseVersionInternal()`

* **核心机制拆解**：
  1. **三层静态文件 REST URL 拓扑（零动态数据库查询）**：
     Prism 的 Meta 服务端本质上是由 CI 定时构建生成的**纯静态 JSON 文件树**，通过 `QUrl(metaBase).resolved(localFilename())` 映射到本地 `meta/` 缓存目录：
     * **L1 全局包索引（`meta/index.json`）**：列出所有已知组件包 `packages: [{ "uid": "net.minecraft", "name": "Minecraft", "sha256": "<L2文件期望哈希>" }, { "uid": "org.lwjgl3", ... }, { "uid": "net.minecraftforge", ... }, { "uid": "net.minecraft.java", ... }]`。根索引本身的 `m_sha256` 为空，因此每次在线会话首次触发 `Index::loadVersion` 时固定向远端发起一次带 `ETag` / `Last-Modified` 协商的校验拉取。
     * **L2 单组件版本清单（`meta/<uid>/index.json`）**：包含该 `uid` 下所有版本的轻量摘要（`version`、`releaseTime`、`type`、`recommended`、`volatile`、`requires`、`conflicts`）以及**对应 L3 版本详情 JSON 的期望 `sha256`**。列表页选版本（如“筛选适配 MC 1.20.1 的推荐 Forge 版本” `getRecommendedForParent("net.minecraft", "1.20.1")`）只需加载 L2 清单即可瞬间完成内存过滤，无需下载成百上千个 L3 文件。
     * **L3 单版本完整补丁（`meta/<uid>/<version>.json`）**：仅在实例真正引用该 `(uid, version)` 时按需拉取，经 `OneSixVersionFormat::versionFileFromJson` 解析为 `VersionFile`。
  2. **级联哈希锁定（Merkle-like Hash Pinning）**：
     父级 JSON 中内嵌了子级 JSON 的 `sha256`。只要 L1 `index.json` 命中未变更，本地缓存的 L2 `<uid>/index.json` 和 L3 `<uid>/<version>.json` 只要本地文件计算的 `m_fileSha256 == m_sha256`，在 `BaseEntityLoadTask::executeTask()`（`BaseEntity.cpp:L138-L143`）中会直接判定 `wasLoadedRemote == true` **零网络开销短路返回**！

* **魔鬼细节 / 隐藏防崩点**：
  1. **本地脏缓存自愈清除（`BaseEntity.cpp:L101-L134`）**：读取本地 `meta/<filename>` 时，若在线模式下发现本地文件实际 SHA-256 与上级索引记录的 `m_sha256` 不一致，或断电导致本地 JSON 截断解析失败，`executeTask()` 捕获错误后**立即执行 `FS::deletePath(fname)` 物理删除坏文件**并将状态重置为 `NotLoaded`，随后无缝滑落至下方的远端重下流程，绝不让半成品缓存卡死后续启动。
  2. **写盘前双重内存验证器（`BaseEntity.cpp:L35-L55, L153-L159`）**：远端拉取 Meta JSON 时，下载器同时挂载了 `Net::ChecksumValidator(Sha256, m_sha256)` 与自定义 `ParsingValidator(m_entity)`。`ParsingValidator` 在内存中预先执行 `Json::requireObject` 与 `m_entity->parse(v)`；**一旦服务端返回了网关 `200 OK` 的 HTML 报错页（国内校园网认证劫持/CDN 故障常见场景）或畸形 JSON，验证器直接报错中止，污染数据根本没有机会写入磁盘覆盖旧缓存**！
  3. **手动强制刷新的验证头清理（`BaseEntity.cpp:L146-L150`）**：当 `m_forceReload == true` 时，显式清空缓存条目的 `ETag` 与 `RemoteChangedTimestamp`，防止坏代理服务器错误返回 `304 Not Modified`。

---

#### 1.2 `VersionFile` 与 `OneSixVersionFormat`：如何用静态声明式 JSON 终结“打补丁 if-else 地狱”

* **上游源码定位**：
  * `launcher/minecraft/VersionFile.h:L60-L166` & `launcher/minecraft/VersionFile.cpp:L48-L88` -> `class VersionFile`, `VersionFile::applyTo()`
  * `launcher/minecraft/OneSixVersionFormat.cpp:L53-L303` -> `OneSixVersionFormat::libraryFromJson()`, `OneSixVersionFormat::versionFileFromJson()`
  * `launcher/minecraft/MojangVersionFormat.cpp:L149-L202` -> `MojangVersionFormat::readVersionProperties()`
  * `launcher/minecraft/MinecraftInstance.cpp:L531-L661, L760-L802` -> `extraArguments()`, `javaArguments()`, `processMinecraftArgs()`

* **核心机制拆解**：
  Prism 将原本散落在各大启动器代码里的硬编码补丁，统一抽象为 `OneSixVersionFormat`（`formatVersion: 1`）静态字段原语：

  | 历史痛点 / 兼容场景 | 传统启动器的硬编码做法 | Prism 声明式 JSON 解耦机制（`VersionFile` 字段与消费链路） |
  | :--- | :--- | :--- |
  | **Log4j2 `CVE-2021-44228` 远程代码执行漏洞** | C++ / Java 代码里写死按 MC 版本号判断（1.7~1.11.2、1.12~1.16.5、1.17~1.18），动态拼接 `-Dlog4j2.formatMsgNoLookups=true` 或临时生成 XML | **零客户端特殊代码**！直接在 `net.minecraft/<ver>.json` 中：<br>1. 将 `libraries` 中的 `org.apache.logging.log4j:log4j-api` / `log4j-core` 直接替换为安全版本（如 `2.17.1` 或 `2.0-beta9-fixed`）；即便旧版第三方补丁带了漏洞版 `2.8.1`，也会被 `LaunchProfile::applyLibrary` 的**高版本胜出规则**自动覆盖；<br>2. 在 `+jvmArgs` 中声明式填入 `"-Dlog4j.configurationFile=..."` 或 `"-Dlog4j2.formatMsgNoLookups=true"`，由 `MinecraftInstance::extraArguments()` 经 `replaceTokensIn` 展开占位符注入 JVM。 |
  | **Mojang 1.13+ 复杂嵌套 `arguments` vs 旧版 `minecraftArguments`** | 启动器内部同时维护两套复杂的 `arguments.game` / `arguments.jvm` 条件树解析器与字符串切分器 | **服务端预扁平化（Pre-flattening）**：细读 `MojangVersionFormat.cpp:L149-L154` 可发现，**Prism 客户端甚至没有解析 Mojang 1.13+ `arguments` JSON 对象的代码**！因为 Prism Meta 服务端生成脚本在构建 `net.minecraft/<ver>.json` 时，已将 1.13+ 的 `arguments` 预先转换成了扁平的 `minecraftArguments` 字符串 + `+jvmArgs` 列表 + `+traits` 特性标记（如 `"FirstThreadOnMacOS"`、`"feature:is_quick_play_multiplayer"`）！ |
  | **远古 Alpha/Beta/1.5.2 启动方式、皮肤失效与声音/材质差异** | 按版本号正则猜该用 Applet 还是 MainClass、猜资源目录是 `resources` 还是 `assets/virtual`、猜 UI 该显示 `texturepacks` 还是 `resourcepacks` | 统一由 **`+traits` 集合（只增不减并集 `m_traits.unite(traits)`）** 驱动：<br>• `"legacyLaunch"` / `"alphaLaunch"`：切换至 `NewLaunchLegacy.jar`（`BaseInstance.cpp:L551`）；<br>• `"noapplet"`：在 `LegacyLauncher.java:L82` 中禁用 Applet 包装直接调 `main`，但保留反射修正 `.minecraft` 静态目录字段；<br>• `"FirstThreadOnMacOS"`：macOS 下自动追加 `-XstartOnFirstThread`（`MinecraftInstance.cpp:L608`）；<br>• `"legacyServices"`：激活 `OnlineFixes` URL 协议拦截器修复远古皮肤/披风与 `joinserver.jsp` 联机，并在 Java 9+ 下自动注入 `--add-opens java.base/java.net=ALL-UNNAMED`（`MinecraftInstance.cpp:L641-L659`）；<br>• `"legacyFML"`：激活 `LegacyFMLLibrariesTask` 自动向 `.minecraft/lib/` 预置 1.3.2~1.5.2 FML 停服依赖（`LegacyFMLLibrariesTask.cpp:L24`）；<br>• `"texturepacks"` / `"no-texturepacks"`：精准控制实例侧边栏显示远古纹理包页还是现代资源包页（`ResourcePackPage.h:L60`）；<br>• `"feature:is_quick_play_multiplayer"` / `"feature:is_quick_play_singleplayer"`：1.20+ (`23w14a`) 自动切换 `--quickPlayMultiplayer` 直连参数（`MinecraftInstance.cpp:L770`）。 |
  | **Java 主版本兼容约束与自动托管运行时匹配** | 硬编码“1.17 用 Java 16、1.18 用 Java 17、1.20.5 用 Java 21” | 在 `VersionFile` 中声明 `compatibleJavaMajors`（如 `[21, 25]` 或 `[8]`）与 `compatibleJavaName`（如 `"java-runtime-delta"`），配合独立 Meta 包 `net.minecraft.java/java21.json` 提供的跨平台 `runtimes` 清单，由 `AutoInstallJava` 与 `VerifyJavaInstall` 统一消费。 |
  | **Forge Installer 辅助包、CoreMod JarMod 与 JavaAgent 混杂** | 全部塞进 `libraries` 再用脏黑名单剔除不该进 `-cp` 的包 | 在 `VersionFile` 中严格划分为**四类正交构件池**：<br>1. `libraries`：进入 `-cp`（或 `natives` 解压），执行同名坐标去重；<br>2. `mavenFiles`：仅由 `LibrariesTask` 下载至共享 `libraries/` 目录（供 Forge/Fabric 运行期读取），**绝不进入 `-cp`，且允许同坐标多版本并存不去重**（`LaunchProfile.cpp:L197-L209`）；<br>3. `jarMods`：启动前由 `ModMinecraftJar` 合并注入临时 `bin/minecraft.jar`；<br>4. `+agents`：由 `extraArguments()` 自动拼接为 `-javaagent:<jarPath>[=<argument>]`（`MinecraftInstance.cpp:L550-L554`）。 |

* **魔鬼细节 / 隐藏防崩点**：
  1. **组件 `uid` 锚定正则校验——防恶意整合包路径穿越（`OneSixVersionFormat.cpp:L113-L119`）**：
     由于组件的 `uid` 会被直接拼接为实例本地补丁路径 `patches/<uid>.json`（`PackProfile.cpp:L277-L285`）以及全局缓存路径 `meta/<uid>/...`，一旦恶意构造的第三方整合包在 `mmc-pack.json` 中写入 `"uid": "../../AppData/Roaming/..."`，就会引发高危目录穿越覆盖！Prism 在解析入口强制执行全串锚定正则校验：
     `^[a-zA-Z0-9-_]+(?:\.[a-zA-Z0-9-_]+)*$`
     不匹配立即标记 `ProblemSeverity::Error` 阻断启动！
  2. **MultiMC 远古拼写错误历史兼容（`OneSixVersionFormat.cpp:L57-L58`）**：
     解析 `Library` 扩展字段时，连续读取了 `"MMC-absulute_url"`（历史拼写错误）和 `"MMC-absoluteUrl"`，写出时统一规范化为 `"MMC-absoluteUrl"`，保证十年前的老整合包自定义补丁无缝加载。
  3. **`MMC-hint` 本地构件缺失的友好诊断（`Library.cpp:L117-L133`, `LibrariesTask.cpp:L55-L62`）**：
     标记了 `"MMC-hint": "local"` 的库（如用户拖入的本地 JarMod、Custom Jar、Forge 本地构建产物或 FTB 私有库）不会发起任何 HTTP 请求，而是重定向至实例私有 `libraries/` 或 `jarmods/` 目录检查文件是否存在；一旦缺失，`LibrariesTask` 会汇总所有缺失的本地文件名一次性弹窗报错，而不是去 Maven 中央库盲目请求 `404` 误导用户以为是网络故障。

---

#### 1.3 `RuntimeContext` 目标 JVM 架构感知与 LWJGL 2/3 跨平台（ARM64）Natives 精准替换机制

* **上游源码定位**：
  * `launcher/RuntimeContext.h:L27-L68` -> `struct RuntimeContext`, `mappedJavaRealArchitecture()`, `isLegacyArch()`, `classifierMatches()`
  * `launcher/minecraft/Library.cpp:L252-L273, L313-L325` -> `Library::isActive()`, `Library::getCompatibleNative()`
  * `launcher/minecraft/Rule.cpp:L85-L92` -> `Rule::apply()`
  * `launcher/minecraft/ProfileUtils.cpp:L118-L131` & `launcher/minecraft/VersionFilterData.cpp:L58-L59` -> `ProfileUtils::removeLwjglFromPatch()`, `g_VersionFilterData.lwjglWhitelist`

* **核心机制拆解**：
  1. **原版 LWJGL 彻底剥离为独立一级组件（`org.lwjgl` / `org.lwjgl3`）**：
     Mojang 官方 `version.json` 在早期版本（1.19 之前）根本没有提供 Apple Silicon (`osx-arm64`)、Windows ARM64 (`windows-arm64`) 或 Linux ARM64 (`linux-arm64`) 的 LWJGL 原生库，且老版本捆绑的旧版 GLFW 在新系统上频发崩溃。Prism 将 `org.lwjgl.*` 与 `net.java.jinput` / `jutils` 全部从 `net.minecraft` 中剥离（客户端工具函数见 `ProfileUtils::removeLwjglFromPatch`），转而由 `net.minecraft` 通过 `requires: [{ "uid": "org.lwjgl3", "suggests": "3.3.3" }]` 依赖独立的 `org.lwjgl3`（或 LWJGL 2 的 `org.lwjgl`）组件。Prism 在 `org.lwjgl` / `org.lwjgl3` 组件中集中补齐了全平台（含社区移植的 LWJGL 2 ARM64 / RISC-V 原生库）的 `natives` 与 `rules` 映射。
  2. **以“目标 Java 二进制真实架构”而非“宿主 OS 架构”为准绳（`RuntimeContext.h:L27-L50`）**：
     `RuntimeContext` 读取的不是宿主操作系统的 CPU 架构，而是**当前实例选定的 Java 可执行文件探测出的 `javaRealArchitecture`**（将 `amd64` 归一为 `x86_64`，`i386/i686` -> `x86`，`aarch64` -> `arm64`，`arm/armhf` -> `arm32`），组合出精确分类器 `[system]-[arch]`（如 `windows-arm64`、`osx-arm64`、`linux-x86_64`）。
  3. **精妙的两级架构回退防火墙（`RuntimeContext.h:L52-L67`, `Library.cpp:L313-L325`）**：
     ```cpp
     bool isLegacyArch() const {
         const QString mapped = mappedJavaRealArchitecture();
         return mapped == "x86_64" || mapped == "x86";
     }
     bool classifierMatches(QString target) const {
         bool x = target == getClassifier();           // 1. 优先精确匹配 "osx-arm64" / "windows-arm64"
         if (!x && isLegacyArch())                     // 2. 仅当目标 JVM 为 x86_64/x86 时，才允许回退匹配旧式 "osx" / "windows"！
             x = target == system;
         return x;
     }
     ```

* **魔鬼细节 / 隐藏防崩点**：
  * **Rosetta 2 / Windows Prism x64 转译与原生 ARM64 Java 混装防崩**：
    在 Apple Silicon Mac 或 Windows ARM64 Surface 设备上，玩家往往同时装有 **ARM64 原生 Java 21**（跑 1.20+）和 **x86_64 转译 Java 8**（跑某些不兼容 ARM 的远古整合包）。
    * 若启动器愚蠢地按宿主 OS（`arm64`）选 Natives，跑 x86_64 Java 8 时就会塞入 `arm64.dylib/.dll`，瞬间触发 `UnsatisfiedLinkError: incompatible architecture`！反之，Prism 按 `javaRealArchitecture` 动态切换 `RuntimeContext`，且一旦实例更换 Java（`MinecraftInstance::updateRuntimeContext()`，`MinecraftInstance.cpp:L288-L292`），立即调用 `m_components->invalidateLaunchProfile()` 重算全部组件库！
    * 更关键的是 `isLegacyArch()` 门禁：当运行在原生 `arm64` JVM 上时，`isLegacyArch()` 为 `false`。因此 Mojang 老 JSON 里那些只写了 `"natives": { "windows": "natives-windows" }`（实为 x86/x64 DLL）的旧库在 `getCompatibleNative()` 中直接返回空串被静默过滤，**绝不会把 x86 DLL 解压进 ARM64 JVM 的 `natives/` 目录**！

---

#### 1.4 MorphCraft 吸纳落位方案：国内零单点依赖的“三层混合声明式组件合成引擎”

* **国内网络痛点审视**：
  Prism 官方直接硬依赖 `https://meta.prismlauncher.org/v1/`。虽然支持本地缓存，但在中国大陆网络环境下，首次打开启动器加载版本列表或新建未缓存版本的实例时，海外单一域名极易遭遇 DNS 污染、TLS 握手超时或 Cloudflare 阻断，构成致命单点故障（SPOF）；而若由 MorphCraft 团队自建集中式 Meta 服务器，又违背了本项目“零自建运维单点依赖、即使官方停服依然 100% 永久可用”的架构原则。
* **MorphCraft 零单点落位架构（落位 `crates/core-installer/src/meta_synthesizer/`，Phase 1 & Phase 2）**：
  我们完全吸纳 Prism 的 **`Component` + `VersionFile` 声明式有序组件栈模型**，但在数据源层升级为**“本地确定性合成 + 内置静态防崩 Patch 规则表 + 可选镜像规则热更新”三层混合架构**：
  1. **L1 原生多源实时合成层（`ComponentSynthesizer` —— 100% 依托 BMCLAPI + 官方源双活）**：
     直接拉取国内高可用的 `BMCLAPI`（失败自动回退 Mojang / Forge / NeoForge / Fabric / Quilt 官方源）的原始版本 Manifest 与 `version.json`，在本地内存中**确定性实时转换（Synthesize）**为标准的 `ComponentPatch` 结构：
     * 自动执行 `strip_lwjgl_libraries()`（复刻并扩充 `lwjglWhitelist`，同时识别 `org.lwjgl.*` 2.x 与 3.x），提取原版依赖的 LWJGL 版本号，自动剥离并生成独立的 `org.lwjgl` 或 `org.lwjgl3` `ComponentPatch`；
     * 原生保留对 Mojang 1.13+ 结构化 `arguments: { game, jvm }` 与旧版 `minecraftArguments` 的双格式无损归一解析（无需依赖外部服务器预扁平化！）。
  2. **L2 编译期内置静态防崩规则表（`crates/core-installer/assets/builtin_patches.json` —— 零网络开销兜底）**：
     将历史上已经定型的关键兼容补丁直接作为轻量级静态规则表编译进二进制：
     * **全平台 ARM64 LWJGL 2 (`2.9.4-nightly` / 社区 ARM64 移植版) & LWJGL 3 (`3.3.3+` 含 `windows-arm64` / `osx-arm64` / `linux-arm64` classifiers) 补丁模板**（下载 URL 自动走 `core-net` BMCLAPI Maven 镜像重写）；
     * **Log4j2 `CVE-2021-44228` 安全免疫表**：针对 `< 1.18.1` 的受影响版本，内置安全版 `org.apache.logging.log4j` `2.17.1` / `2.0-beta9-fixed` 坐标强替换及安全 `log4j2.xml` 本地生成模板 + `-Dlog4j2.formatMsgNoLookups=true`；
     * **历史版本 `+traits` 与 `fmlLibsMapping` 静态映射表**：按精确版本/发布时间区间自动打上 `LegacyLaunch`、`NoApplet`、`FirstThreadOnMacOs`、`LegacyServices`、`LegacyFml`（内置 `VersionFilterData.cpp:L8-L53` 同款 1.3.2~1.5.2 FML 依赖文件名与 SHA-1 校验表，须在 `THIRD_PARTY_NOTICES.md` 署名 MultiMC / Prism Launcher Contributors）、`TexturePacks`、`QuickPlayMultiplayer` 以及 `compatible_java_majors`。
  3. **L3 可选极客 Meta 源 / 静态规则热更新覆盖层**：
     在「极客模式」中兼容导入标准 Prism/MultiMC `patches/<uid>.json` 组件文件（兼容整合包自带补丁），并支持后台非阻塞拉取签名的静态规则增量表，即使网络完全离线或海外站点不可达，L1 + L2 也能保证 100% 正常工作！

---

### 2. `PackProfile` (`mmc-pack.json`) 有序组件栈与 `LaunchProfile` 确定性合并状态机

#### 2.1 `order` 优先级的历史真相、`indexOfFirstDependee` 拓扑前置插入与级联更新状态机

* **上游源码定位**：
  * `launcher/minecraft/Component.h:L69-L71` & `launcher/minecraft/Component.cpp:L109-L125` -> `Component::getOrder()` (`DEPRECATED`)
  * `launcher/minecraft/PackProfile.cpp:L103-L162, L424-L450, L656-L686, L970-L999` -> `componentToJsonV1()`, `PackProfile::insertComponent()`, `PackProfile::move()`, `PackProfile::getProfile()`, `PackProfile::setComponentVersion()`
  * `launcher/minecraft/ComponentUpdateTask.cpp:L266-L353, L457-L680` -> `composeRequirement()`, `gatherRequirementsFromComponents()`, `getTrivialRemovals()`, `resolveDependencies()`, `performUpdateActions()`

* **核心机制拆解**：
  1. **源码真相：显式数组顺序取代旧式数值 `order`**：
     许多开发者误以为 Prism 运行期是靠每个 JSON 里的整数 `"order"` 动态排序的。逐行核查 `Component.h:L69` 与 `PackProfile.cpp:L970-L982` 可知：**整数 `order` 在现代 Prism 中已被标记为 `DEPRECATED`（仅用于旧版非组件化 MultiMC 实例迁移及服务端 Meta 静态提示）**！运行期真正的组件优先级**完全由 `mmc-pack.json` 中 `"components"` 数组的物理先后顺序（`d->components[0 .. N-1]`）决定**，`PackProfile::getProfile()` 严格从下标 `0` 到 `N-1` 依次执行 `file->applyTo(profile.get())`。
     （注：在旧版服务端 Meta 提示值传统中，底层环境位于最前：`org.lwjgl` / `org.lwjgl3` 为 `-2` -> `net.minecraft` 为 `-2`/`0` -> `net.fabricmc.intermediary` 为 `0` -> `net.minecraftforge` / `net.neoforged` / `net.fabricmc.fabric-loader` 为 `5` -> `com.mumfrey.liteloader` 为 `10` -> 自定义 OptiFine / JarMods 位于栈尾）。
  2. **`indexOfFirstDependee` 依赖自动前置插入算法（`ComponentUpdateTask.cpp:L302-L337, L518-L561`）**：
     那新建实例时，为什么 `org.lwjgl3` 总能精准排在 `net.minecraft` 前面，而 `net.minecraftforge` 和 `optifine.OptiFine` 排在后面？
     * 新建实例添加主组件 `net.minecraft`（标记 `important: true`）后，追加的加载器（如 `net.minecraftforge`、`optifine.OptiFine`、`custom.jarmod.<uuid>`）均通过 `appendComponent()` 追加到栈尾；
     * 随后 `ComponentUpdateTask::resolveDependencies()` 扫描所有组件的 `requires` 集合：对每一个被依赖的 `uid`，记录 **`indexOfFirstDependee`（栈中第一个依赖它的组件下标）**；
     * 若有多个组件同时依赖同一 `uid`，`composeRequirement()` 取 `std::min(a.indexOfFirstDependee, b.indexOfFirstDependee)`，对 `equalsVersion` 做严格相等冲突检测，对 `suggests` 取**更高语义版本** `aVer < bVer ? b.suggests : a.suggests`；
     * 对于缺失的依赖组件（如 `net.minecraft` 要求的 `org.lwjgl3`，或 `fabric-loader` 要求的 `net.fabricmc.intermediary`），求解器自动创建 `m_dependencyOnly = true` 的组件，并调用 **`insertComponent(add.indexOfFirstDependee, component)` 将其插在第一个依赖者正前方**！由此自然生成确定性拓扑栈：
       `[0] org.lwjgl3 (dependencyOnly)` -> `[1] net.minecraft (important)` -> `[2] net.minecraftforge` -> `[3] com.mumfrey.liteloader` -> `[4] optifine.OptiFine` -> `[5] custom.jarmod.<uuid>`！
  3. **孤儿依赖自动回收与主版本切换级联更新（`ComponentUpdateTask.cpp:L340-L353, L632-L678`）**：
     * **孤儿 GC（`getTrivialRemovals`）**：当用户移除 `fabric-loader` 时，此前作为依赖自动装入且同时满足 `m_dependencyOnly == true && m_cachedVolatile == true` 的 `net.fabricmc.intermediary` 因不再被任何组件 `requires`，会在 `do-while` 不动点循环中被全自动清理！
     * **主版本级联升级（`UpdateActionImportantChanged`）**：当用户在实例设置中直接把 `net.minecraft` (`important: true`) 从 `1.20.1` 改为 `1.20.4` 时，`performUpdateActions()` 会对比旧版 `1.20.1` 的依赖集剔除废弃依赖（如从 1.12.2 `org.lwjgl` 升到 1.13+ 时自动删掉 `org.lwjgl` 换入 `org.lwjgl3`），并自动将所有关联且**未被 `Customize` 锁定**的加载器组件（如 Fabric / Forge）触发 `UpdateActionLatestRecommendedCompatible` 自动切换到适配 `1.20.4` 的最新推荐版本！

---

#### 2.2 同名 Maven 库的去重覆盖策略（`GradleSpecifier` & `LaunchProfile::applyLibrary`）

* **上游源码定位**：
  * `launcher/minecraft/GradleSpecifier.h:L42-L138` -> `struct GradleSpecifier`, `GradleSpecifier::matchName()`
  * `launcher/minecraft/LaunchProfile.cpp:L125-L209, L347-L379` -> `findLibraryByName()`, `LaunchProfile::applyLibrary()`, `LaunchProfile::applyMavenFile()`, `LaunchProfile::getLibraryFiles()`

* **核心机制拆解（防 `-cp` 双版本 `LinkageError` / `NoSuchMethodError` 的命脉）**：
  1. **五段式 Maven 坐标解析与三元组槽位匹配（`GradleSpecifier.h:L53-L125`）**：
     `GradleSpecifier` 使用锚定正则 `^([^:@]+):([^:@]+):([^:@]+)(?::([^:@]+))?(?:@([^:@]+))?$` 将坐标拆解为 `(groupId, artifactId, version, classifier, extension)`（默认 `extension = "jar"`，兼容 Forge 现代安装器中的 `:universal@jar`、`:client@lzma`、`:mappings@txt` 等带 `@ext` 语法）。
     判断两个库是否抢占同一 Classpath 槽位的核心谓词 `matchName` 定义为：
     ```cpp
     bool matchName(const GradleSpecifier& other) const {
         return other.artifactId() == artifactId()
             && other.groupId() == groupId()
             && other.classifier() == classifier();
     }
     ```
     * **关键设计 1：包含 `classifier`**：LWJGL 3 中同一个 `org.lwjgl:lwjgl:3.3.3` 同时拥有空 classifier（Java API 主 Jar）和 `natives-windows` / `natives-linux` 等多个 classifier Jar。将 `classifier` 纳入匹配键，确保主 Jar 与各子模块 Native Jar 不会互相误杀！
     * **关键设计 2：忽略 `version` 与 `extension`**：不同版本的相同 `(groupId, artifactId, classifier)` 必然命中同一槽位！
  2. **三步过滤与“高版本原地替换（Highest-Version In-Place Replace）”状态机（`LaunchProfile.cpp:L170-L195`）**：
     ```cpp
     void LaunchProfile::applyLibrary(LibraryPtr library, const RuntimeContext& runtimeContext) {
         // Step 1: 先按目标 JVM 的 OS+Arch 评估 rules 与 natives 兼容性，未激活的库直接丢弃！
         if (!library->isActive(runtimeContext)) return;

         // Step 2: 普通 Jar 与旧式带 "natives" 映射表的 Native 库分入两个独立容器
         QList<LibraryPtr>* list = library->isNative() ? &m_nativeLibraries : &m_libraries;
         auto libraryCopy = Library::limitedCopy(library);

         // Step 3: 按 (groupId, artifactId, classifier) 查找已有槽位
         const int index = findLibraryByName(list, library->rawName());
         if (index < 0) {
             list->append(libraryCopy);
             return;
         }
         // Step 4: 同名库冲突裁决 —— 仅当新库语义版本号严格高于已有库时，原地替换 (replace)！
         auto existingLibrary = list->at(index);
         if (Version(library->version()) > Version(existingLibrary->version())) {
             list->replace(index, libraryCopy);
         }
     }
     ```
  3. **为什么 Forge 升 `asm` 与玩家手动升降级 `org.lwjgl3` 都能干净生效？**
     * **场景 A（Forge / NeoForge 升级 `org.ow2.asm:asm` 或 `guava`）**：`net.minecraft` 先放入 `org.ow2.asm:asm:9.3`，随后 `net.minecraftforge` 放入 `org.ow2.asm:asm:9.7`。`matchName` 命中槽位且 `Version("9.7") > Version("9.3")`，**原地 `replace` 掉 `9.3`**——既彻底杜绝新旧两个 `asm` 同时进入 `-cp` 引发字节码校验崩溃，又保留了该库在 Classpath 中的原始拓扑位置！
     * **场景 B（玩家手动切换甚至降级 `org.lwjgl3` 版本）**：因为 `net.minecraft` 中的 LWJGL 库早已被剥离干净，整个组件栈中**只有 `org.lwjgl3` 这唯一一个组件提供 `org.lwjgl:*` 库**！因此无论玩家把 `org.lwjgl3` 从 `3.3.3` 升到 `3.3.4` 还是降级到 `3.2.2`，都不存在第二个竞争者，100% 干净切换！

* **魔鬼细节 / 隐藏防崩点（含我们在上游源码中抓到的 3 处隐藏缺陷！）**：
  1. **主 Jar (`minecraft.jar`) 必须排在 `-cp` 末尾（`LaunchProfile.cpp:L356-L365`）**：
     `getLibraryFiles()` 先遍历完所有 `m_libraries`，**最后才把 `m_mainJar`（或注入了 `jarMods` 的临时 `bin/minecraft.jar`）追加到 `jars` 列表末尾**！注释明确强调 `// NOTE: order is important here, add main jar last to the lists`。因为 Forge / Fabric / OptiFine 经常在独立 Library Jar 中提供同名类的补丁覆写版（Class Shadowing），依照 JVM ClassLoader 从左到右搜索 `-cp` 的规则，若 `minecraft.jar` 排在前面，原版未修改类就会抢先加载导致 Mod 加载器失效崩溃！
  2. **【上游缺陷预警 1】极客自定义补丁无法强制降级共享普通库**：
     在 `LaunchProfile.cpp:L192` 中，由于写死了 `if (Version(library->version()) > Version(existingLibrary->version()))`，如果极客玩家在栈尾新增了一个自定义补丁组件，试图把 `net.minecraft` 或 `net.minecraftforge` 里某个引发 Mod 冲突的高版本库**故意降级**为旧版本，该降级操作会被静默丢弃（除非直接对原组件点 `Customize` 手改原组件 JSON）！**MorphCraft 改良点**：在我们的合并器中，常规组件间保持 `HigherVersionWins`，但对用户显式添加的 `custom_patch_json` 或栈尾自定义覆盖组件支持 `OverrideStrategy::ForceByOrder`（按高优先级直接覆盖）及 `-libraries` 显式剔除语法！
  3. **【上游缺陷预警 2 & 3】Prism C++ 源码中的两处笔误 Bug（跨语言重构时切勿照搬！）**：
     * `LaunchProfile::applyMods()`（`LaunchProfile.cpp:L149`）：在 `for (auto& mod : mods)` 循环中，当第一个 mod 未找到并 `list->append(modCopy)` 后，原作者误写成了 `return;` 而不是 `continue;`，导致单个补丁内声明的第 2 个及后续 `mods` 全部被提前跳过！
     * `OneSixVersionFormat::versionFileToJson()`（`OneSixVersionFormat.cpp:L359`）：在序列化 `if (!patch->mods.isEmpty())` 分支时，循环体误写成了 `for (const auto& value : patch->jarMods)`，导致 `Customize` 保存含 `mods` 字段的补丁时数据错乱！

---

#### 2.3 `+tweakers`“去重后置移位”算法、`mainClass` 覆盖与核心属性防篡改锁

* **上游源码定位**：
  * `launcher/minecraft/VersionFile.cpp:L48-L87` -> `isMinecraftVersion()`, `VersionFile::applyTo()`
  * `launcher/minecraft/LaunchProfile.cpp:L57-L120` -> `applyString()`, `LaunchProfile::applyTweakers()`
  * `launcher/minecraft/MinecraftInstance.cpp:L760-L766` -> `MinecraftInstance::processMinecraftArgs()`

* **核心机制拆解**：
  1. **`+tweakers` 顺序生命线——“去重并移至队尾”算法（`LaunchProfile.cpp:L107-L119`）**：
     在 1.7.10 ~ 1.12.2 `LaunchWrapper` 体系下，`Forge + LiteLoader + OptiFine` 三者共存时，`--tweakClass` 的传入顺序决定了字节码 Transformer 的链式包裹顺序（`FMLTweaker` 必须先建立基础环境，`OptiFineForgeTweaker` / `OptiFineTweaker` 必须在后置位挂载渲染补丁，顺序颠倒或重复传入同名 Tweaker 会直接引发 `ClassNotFoundException` 或无限递归栈溢出）。
     Prism 的 `applyTweakers` 实现极为精巧：
     ```cpp
     void LaunchProfile::applyTweakers(const QStringList& tweakers) {
         QStringList newTweakers;
         for (auto& tweaker : m_tweakers) {
             if (tweakers.contains(tweaker)) continue; // 若高优先级组件重申了已有 Tweaker，从原位置抽离
             newTweakers.append(tweaker);
         }
         newTweakers += tweakers;                      // 统一追加到序列末尾
         m_tweakers = newTweakers;
     }
     ```
     最终在 `processMinecraftArgs()` 中依次展开为 `--tweakClass <tweaker_1> --tweakClass <tweaker_2> ...`。
  2. **标量属性的覆盖规则（Last Non-Empty Wins）**：
     `mainClass`、`appletClass`、`minecraftArguments`、`compatibleJavaName`、`mainJar` 均遵循**“非空则覆盖低优先级值，为空则继承低优先级值”**。例如：`net.minecraft` 设 `mainClass = "net.minecraft.client.main.Main"` -> `net.minecraftforge` (1.12.2) 将其覆盖为 `"net.minecraft.launchwrapper.Launch"` -> `optifine.OptiFine`（作为 Forge 插件补丁时不设 `mainClass` 或同样设为 `LaunchWrapper`）保持 `LaunchWrapper` 不变并仅追加 `+tweakers: ["optifine.OptiFineForgeTweaker"]`！

* **魔鬼细节 / 隐藏防崩点**：
  * **`net.minecraft` 核心身份与 `assetIndex` 防篡改铁锁（AWS S3 历史惨案教训，`VersionFile.cpp:L50-L58`）**：
    ```cpp
    // Only real Minecraft can set those. Don't let anything override them.
    if (isMinecraftVersion(uid)) { // uid == "net.minecraft"
        profile->applyMinecraftVersion(version);
        profile->applyMinecraftVersionType(type);
        // HACK: ignore assets from other version files than Minecraft
        // workaround for stupid assets issue caused by amazon: ...
        profile->applyMinecraftAssets(mojangAssetIndex);
    }
    ```
    为什么严禁除 `net.minecraft` 以外的任何组件覆盖 `mojangAssetIndex`？因为许多老旧 Forge `install_profile.json` 或第三方自定义补丁里残留了错误的 `"assets": "legacy"` 或指向失效 S3 节点的旧 `assetIndex`，一旦允许加载器组件覆盖 `assets`，原本正常的原版音效和语言文件就会瞬间全部变成哑巴！

---

#### 2.4 极客控制闭环：`Customize`（转私有补丁）与 `Revert`（恢复基准）状态机及原子持久化

* **上游源码定位**：
  * `launcher/minecraft/Component.cpp:L85-L95, L178-L198, L318-L370` -> `Component::getVersionFile()`, `isCustom()`, `customize()`, `revert()`
  * `launcher/minecraft/PackProfile.cpp:L73-L98, L165-L186, L246-L270, L519-L545, L984-L1016` -> `savePackProfile()`, `scheduleSave()`, `customize()`, `revertToBase()`, `setComponentVersion()`, `disableInteraction()`
  * `launcher/minecraft/ComponentUpdateTask.cpp:L102-L143` -> `loadComponent()`

* **核心机制拆解**：
  ```mermaid
  stateDiagram-v2
      [*] --> MetaBacked: 新建/加载组件 (patches/<uid>.json 不存在)
      MetaBacked: 共享只读态 (m_metaVersion != null, m_file == null)
      MetaBacked: 跟随全局 Meta 更新与主版本级联升级
      CustomBacked: 实例私有态 (m_file != null, m_metaVersion == null)
      CustomBacked: 读写 instances/<id>/patches/<uid>.json (锁定版本免受级联覆盖)

      MetaBacked --> CustomBacked: customize() -> QSaveFile 原子导出当前 VersionFile 至 patches/<uid>.json
      CustomBacked --> MetaBacked: revert() -> 删除 patches/<uid>.json，按保留的 m_version 重绑全局 Meta
      CustomBacked --> MetaBacked: setComponentVersion() -> 先自动触发 revert() 再切换新版本
  ```
  1. **双源透明切换（`Component::getVersionFile()`）**：
     加载组件时（`loadComponent()`，`ComponentUpdateTask.cpp:L110`），优先探测实例私有目录 `instances/<id>/patches/<uid>.json` 是否存在：存在则进入 `CustomBacked` 态（若文件内 `uid` 与 `mmc-pack.json` 不一致还会自动修正回写），否则绑定全局 `Meta::Index`。
  2. **无损回退的秘密**：
     `mmc-pack.json` 中同时持久化了基准字段 `m_version`（`"version": "3.3.3"`）与显示缓存 `m_cachedVersion`。即便用户在 `Customize` 后把私有 JSON 里的版本号改得面目全非，点击 `Revert` 时只需删掉 `patches/<uid>.json`，组件即可精确回退至 `m_version` 记录的原始基准版本！

* **魔鬼细节 / 隐藏防崩点**：
  1. **未加载成功严禁触发保存，防空列表覆写毁档（`PackProfile.cpp:L255-L259`）**：
     `scheduleSave()` 第一行强制检查 `if (!d->loaded) return;`——如果启动时因为磁盘故障或格式错误导致 `mmc-pack.json` 解析失败，绝不允许内存中的空 `d->components` 触发定时器反写回磁盘把用户的组件栈彻底清空！
  2. **5000ms 防抖合并 + `QSaveFile` 临时文件原子提交 + 析构强制刷盘（`PackProfile.cpp:L77-L98, L174-L185`）**：
     用户在 UI 上连续拖动调整组件顺序或连点勾选框时，5 秒单次定时器将多次 I/O 合并为一次 `QSaveFile::commit()`（底层写临时文件再原子重命名），而在 `~PackProfile()` 析构与 `reload()` 前显式调用 `saveNow()` 确保零状态丢失。
  3. **运行期组件交互锁（`PackProfile.cpp:L79, L599, L649, L1018-L1026`）**：
     构造时绑定 `BaseInstance::runningStatusChanged -> PackProfile::disableInteraction`，游戏运行期间禁止在 UI 启停修改组件，配合实例互斥锁防止运行期环境撕裂。

---

#### 2.5 MorphCraft 吸纳落位方案：`instance_components` 表 Schema 补强与合并引擎 Rust 设计

* **对照 `SPECIFICATION.md` 第 4.3 节 `instance_components` 表的 Schema 补强建议**（将在 `00_SYNTHESIS_PLAN.md` 汇总提请扩充）：
  当前 `SPECIFICATION.md` 已前瞻性地设计了 `instance_components (instance_id, component_uid, component_name, version, priority_order, enabled, custom_patch_json)`，与 Prism 架构高度契合！结合本次源码深挖，建议补充 **3 个关键状态列**：
  ```sql
  CREATE TABLE instance_components (
      instance_id TEXT NOT NULL,
      component_uid TEXT NOT NULL,       -- 强校验正则 ^[a-zA-Z0-9-_]+(\.[a-zA-Z0-9-_]+)*$
      component_name TEXT NOT NULL,
      version TEXT NOT NULL,             -- 原始基准版本（即使启用了 custom_patch_json 也保留，用于一键 Revert！）
      priority_order INTEGER NOT NULL,   -- 显式递增栈序（如 lwjgl=-20, minecraft=0, intermediary=10, loader=20, liteloader=30, optifine=40, jarmod=100+）
      enabled INTEGER NOT NULL DEFAULT 1,
      important INTEGER NOT NULL DEFAULT 0,       -- [建议新增] 1 表示核心主组件 (如 net.minecraft)，不可删除/禁用，变更版本时触发级联重解析
      dependency_only INTEGER NOT NULL DEFAULT 0, -- [建议新增] 1 表示自动注入的前置组件 (如 org.lwjgl3 / intermediary)，无依赖者时自动 GC 回收
      volatile_flag INTEGER NOT NULL DEFAULT 0,   -- [建议新增] 配合 dependency_only 标记可自动安全卸载的过渡依赖
      custom_patch_json TEXT,            -- NULL 为标准合成/内置态；非 NULL 为极客 Customize 覆写态（JSON 直接存 SQLite 事务列，比零散小文件更防断电损坏！）
      PRIMARY KEY (instance_id, component_uid),
      FOREIGN KEY (instance_id) REFERENCES instances(id) ON DELETE CASCADE
  );
  ```
* **Rust 核心合并引擎接口设计（落位 `crates/core-types/src/component.rs` & `crates/core-launcher/src/profile_merger.rs`）**：
  ```rust
  /// Maven 五段式坐标，复刻并强化 GradleSpecifier
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
  pub struct MavenCoordinate {
      pub group_id: String,
      pub artifact_id: String,
      pub version: String,
      pub classifier: Option<String>,
      pub extension: String, // 默认 "jar"
  }

  impl MavenCoordinate {
      /// 同槽位去重键：(group_id, artifact_id, classifier)
      pub fn slot_key(&self) -> (&str, &str, Option<&str>) {
          (&self.group_id, &self.artifact_id, self.classifier.as_deref())
      }
  }

  /// 目标 JVM 运行时上下文（严格绑定所选 Java 二进制真实架构，而非宿主 OS 架构！）
  #[derive(Debug, Clone)]
  pub struct TargetJvmContext {
      pub os: OsPlatform,         // Windows | MacOs | Linux
      pub jvm_arch: CpuArch,      // X86_64 | X86 | Arm64 | Arm32
      pub java_major: u32,
  }

  impl TargetJvmContext {
      /// 仅 X86_64 / X86 允许回退匹配无架构后缀的旧式 Mojang OS 名，彻底阻断 ARM64 JVM 误载 x86 DLL/dylib
      pub fn is_legacy_x86_arch(&self) -> bool {
          matches!(self.jvm_arch, CpuArch::X86_64 | CpuArch::X86)
      }
  }

  /// 库合并覆写策略：修复 Prism 无法在自定义补丁中强制降级普通库的缺陷
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum LibraryMergePolicy {
      HigherVersionWins, // 标准组件间合并：高语义版本原地替换，保持原 Classpath 拓扑位置
      ForceOverride,     // 极客 custom_patch_json 显式指定：无视版本号高低强制原地替换
  }
  ```

---

### 3. 启动流水线（`launcher/minecraft/launch/` & `libraries/launcher/`）十一大隐藏防崩点深度解剖

按 `MinecraftInstance::createLaunchTask()`（`MinecraftInstance.cpp:L1145-L1281`）的真实执行拓扑顺序，我们将扫描出的 **11 个硬核跨平台救命机制** 逐一拆解如下：

#### 3.1 `ModMinecraftJar` & `MMCZip::createModdedJar`：逆序先入为主归并、`META-INF` 剥离与 FML 签名豁免

* **上游源码定位**：
  * `launcher/minecraft/launch/ModMinecraftJar.cpp:L43-L96` -> `ModMinecraftJar::executeTask()`, `ModMinecraftJar::finalize()`
  * `launcher/MMCZip.cpp:L52-L163` -> `MMCZip::mergeZipFiles()`, `MMCZip::createModdedJar()`
  * `launcher/minecraft/MinecraftInstance.cpp:L538-L541` -> `MinecraftInstance::extraArguments()`

* **核心机制与魔鬼防崩细节**：
  1. **为什么必须逆序遍历 `jarMods`（`for (auto i = mods.crbegin(); i != mods.crend(); i++)`，`MMCZip.cpp:L97`）？**
     直接向已存在的大 Zip（`minecraft.jar`）里反复覆盖同名 Zip Entry 开销极大且容易损坏中央目录。Prism 采用了**“单遍流式构建新 Zip + `QSet<QString> addedFiles` 先入为主过滤”**的高性能算法：
     * 先**从后往前（高优先级 -> 低优先级）**遍历所有启用的 `jarMods` 写入新的 `bin/minecraft.jar`，每写入一个内部路径就登记进 `addedFiles`，后续低优先级 JarMod 中的同名 `.class` 自动被 `if (contained.contains(filename)) return f->skip();` 跳过；
     * 最后才合入原版 `sourceJarPath`（`minecraft.jar`），并传入过滤器 `[](const QString key) { return !key.contains("META-INF"); }` **彻底剥离原版 `META-INF/`（防止 `SecurityException: SHA1 digest error` 数字签名校验崩溃）**！
     * 一旦中途任何一步 I/O 失败，立即关闭句柄并调用 `FS::deletePath(targetJarPath)` 销毁半成品残骸；且游戏退出触发 `ModMinecraftJar::finalize()` 时自动删除临时 `bin/minecraft.jar`，绝不污染全局共享库池！
  2. **FML 证书与补丁差异豁免参数自动联动（`MinecraftInstance.cpp:L538-L541`）**：
     只要检测到 `jarMods` 非空，`extraArguments()` 自动向 JVM 注入：
     `-Dfml.ignoreInvalidMinecraftCertificates=true -Dfml.ignorePatchDiscrepancies=true`
     没有这两个参数，在装有 Forge 的 1.6~1.12 实例上注入任何 JarMod（如老版 OptiFine / 字体修复补丁）都会被 FML 自检直接自杀退出！

---

#### 3.2 `LauncherPartLaunch` & `EntryPoint.java`：`stdin` 管道脚本握手机制与零命令行 Token 暴露

* **上游源码定位**：
  * `launcher/minecraft/launch/LauncherPartLaunch.cpp:L65-L239` -> `LauncherPartLaunch::executeTask()`, `on_state()`, `proceed()`, `abort()`
  * `launcher/minecraft/MinecraftInstance.cpp:L804-L900` -> `MinecraftInstance::createLaunchScript()`
  * `libraries/launcher/org/prismlauncher/EntryPoint.java:L74-L166` -> `EntryPoint.listen()`, `parseLine()`
  * `libraries/launcher/org/prismlauncher/launcher/impl/StandardLauncher.java:L59-L99` -> `StandardLauncher.launch()`

* **核心机制与魔鬼防崩细节**：
  1. **彻底根除操作系统进程列表（`ps aux` / 任务管理器）泄漏正版 `--accessToken` 隐患**：
     传统启动器直接执行 `javaw ... net.minecraft.client.main.Main --username xxx --accessToken eyJhbGci...`，导致本机任何普通权限进程（包括恶意网页探针、第三方软件）只需读取系统进程命令行即可偷走玩家微软正版 Session Token！
     Prism 采取了极客级的**两阶段 `stdin` 管道注入机制**：
     * 启动器拉起的命令行主类固定为 `org.prismlauncher.EntryPoint`（`NewLaunch.jar`），**命令行参数中完全不包含任何游戏参数、用户名或 `--accessToken`**！
     * 子进程启动进入 `Running` 状态后（`LauncherPartLaunch.cpp:L191-L198`），启动器通过标准输入管道 `m_process.write(m_launchScript.toUtf8())` 以纯 UTF-8 流喂入键值对脚本（`mainClass`、`param`、`userName`、`sessionId`、`windowParams`、`traits` 等），待所有前置准备确认无误后发送 `"launch\n"`（若用户在拉起瞬间点取消则发送 `"abort\n"` 优雅终止）！
     * 同时完美绕过了 Windows `CreateProcessW` 32,767 字符长度限制以及旧版 Java 在中文 Windows ANSI 环境下命令行含特殊字符玩家名/世界名时的编码乱码！
  2. **兼容读取启动参数的特殊 Mod（`\u001F` Unit Separator 系统属性透传，`StandardLauncher.java:L84-L95`）**：
     由于主类变成了 `EntryPoint`，少数通过 `ManagementFactory.getRuntimeMXBean()` 或反射探查主类的辅助 Mod 可能会找错入口。`StandardLauncher` 贴心地在反射 `MethodHandle.invokeExact` 调用真正 `mainClass` 之前，导出了两个系统属性（使用 ASCII 控制符 `\u001F` 单元分隔符避免空格歧义，且不会包含敏感参数于 OS 进程表）：
     `org.prismlauncher.launch.mainclass` 与 `org.prismlauncher.launch.gameargs`（外加 `SystemProperties.java` 中的 `minecraft.launcher.brand`、`multimc.instance.title` 等生态兼容属性）。

---

#### 3.3 Windows 中文/特殊 Unicode 路径防崩（`FS::getPathNameInLocal8bit`）与 Java 18+ `JEP 400` 日志编码自适应

* **上游源码定位**：
  * `launcher/FileSystem.cpp:L1800-L1829` -> `FS::shortPathName()`, `FS::fitsInLocal8bit()`, `FS::getPathNameInLocal8bit()`
  * `launcher/minecraft/launch/LauncherPartLaunch.cpp:L45-L48, L104-L116` -> `m_process` 编码初始化与 `-Djava.library.path` / `-cp` 路径清洗

* **核心机制与魔鬼防崩细节**：
  1. **按需无损往返探测 + Win32 `GetShortPathNameW` 8.3 短路径降级（`FileSystem.cpp:L1812-L1828`）**：
     在 Windows 下，当系统用户名含特殊 Unicode 字符（例如日韩欧文混排在简体中文 GBK 代码页机器上，或旧版 Java 8 `LauncherHelper` 用 ANSI API 解析 `-cp` 与 `-Djava.library.path`）时，JVM 启动瞬间会报 `Error: Could not find or load main class` 或 `UnsatisfiedLinkError`。
     Prism 并没有无脑对所有路径调短路径，而是先执行**本地 8-bit 编码无损往返测试**：
     ```cpp
     bool fitsInLocal8bit(const QString& string) {
         return string == QString::fromLocal8Bit(string.toLocal8Bit());
     }
     ```
     仅当路径无法在当前系统本地代码页中无损往返时，才调用 Win32 `GetShortPathNameW` 将 `-Djava.library.path` 和 `-cp` 中的每一项转换为纯 ASCII `PROGRA~1` 8.3 短路径（注意 `FileSystem.cpp:L1800-L1806` 精确处理了 `GetShortPathNameW` 成功时不计 `\0`、失败时计入 `\0` 的长度陷阱！）。
     *(MorphCraft 强化提示：现代 Windows 11 非系统盘经常默认关闭 NTFS `8dot3name` 生成，导致 `GetShortPathNameW` 原样返回长路径；因此 MorphCraft 在复刻此逻辑的基础上，对 Java 9+ 额外结合 UTF-8 `@argfile` 参数文件，并在 Java 8 下检测到非系统盘关闭 8.3 且路径跨代码页时，将 `natives` 自动提取至 `%TEMP%\morphcraft-natives-<hash>` 纯 ASCII 目录兜底！)*
  2. **Java 18+ (`JEP 400`) 控制台日志流编码分水岭（`LauncherPartLaunch.cpp:L47`）**：
     `m_process(parent->instance()->getJavaVersion().defaultsToUtf8() ? QStringConverter::Utf8 : QStringConverter::System)`
     Java 18 起因 `JEP 400` 默认 `Charset.defaultCharset()` 强制为 `UTF-8`，而 Java 8 / 11 / 17 在中文 Windows 上 `System.out` 默认输出 `GBK`（系统本地代码页）！如果启动器日志捕获管道一刀切按 UTF-8 解码，Java 8/17 下的中文 Mod 报错和聊天日志会全部变成 `` 替换符！根据目标 Java 版本切换管道解码器（或同时显式注入 `-Dfile.encoding=UTF-8` / `-Dsun.stdout.encoding=UTF-8` 并做好旧版兼容）是中文玩家体验的关键细节。

---

#### 3.4 显卡与显示服务器四大救命 Hack：Intel 核显 `HeapDumpPath` 欺骗、Wayland 无 `xrandr` 防崩、D-Bus Switcheroo 与 `Zink`

* **上游源码定位**：
  * `launcher/minecraft/MinecraftInstance.cpp:L113-L154, L613-L627, L711-L756` -> `switcherooSetupGPU()`, `javaArguments()`, `createLaunchEnvironment()`

* **核心机制与魔鬼防崩细节**：
  1. **Windows Intel 核显驱动白名单欺骗（`MCL-767`，`MinecraftInstance.cpp:L613-L618`）**：
     ```cpp
     #ifdef Q_OS_WIN32
     args << QString("-XX:HeapDumpPath=MojangTricksIntelDriversForPerformance_javaw.exe_minecraft.exe.heapdump");
     #endif
     ```
     许多笔记本的 Intel 核显 Windows 显卡驱动在内部硬编码了一个荒唐的启发式逻辑：它不认 `javaw.exe` 是 3D 游戏，只有扫描进程完整命令行字符串里包含 `"minecraft.exe"` 子串时，才会为该进程激活针对 Minecraft 的 OpenGL 性能与驱动 Bug 规避 Profile！借用无害的 `-XX:HeapDumpPath=..._minecraft.exe.heapdump` 塞入该魔术字符串，零副作用白嫖 Intel 驱动游戏模式！
  2. **Linux 纯 Wayland / 精简桌面下 LWJGL 2 缺 `xrandr` 闪退免疫（`MinecraftInstance.cpp:L620-L627`）**：
     LWJGL 2（1.12.2 及更早版本）在 Linux 初始化显示模式时会盲目调用外部 `xrandr` 可执行程序而不检查其是否存在，在现代纯 Wayland 发行版或未装 `x11-xserver-utils` 的机器上直接抛异常崩端。Prism 检测到组件栈含 `"org.lwjgl"` 且 `findExecutable("xrandr").isEmpty()` 时，自动注入 `-DLWJGL_DISABLE_XRANDR=true` 强制其平稳回退至 `xf86videomode`！
  3. **Linux 双显卡笔记本 D-Bus `SwitcherooControl` 动态探测与回退（`MinecraftInstance.cpp:L113-L154, L736-L746`）**：
     开启独显开关时，优先通过系统 D-Bus 查询 `net.hadess.SwitcherooControl` 获取当前机器真实的离散独显环境变量对（完美兼容 AMD / Intel Arc / NVIDIA 多卡拓扑）；若系统未运行 `switcheroo-control`，则自动注入通用组合拳：`DRI_PRIME=1` + `__NV_PRIME_RENDER_OFFLOAD=1` + `__VK_LAYER_NV_optimus=NVIDIA_only` + `__GLX_VENDOR_LIBRARY_NAME=nvidia`。
  4. **Mesa `Zink` (OpenGL-over-Vulkan) 一键转换开关（`MinecraftInstance.cpp:L748-L754`）**：
     针对部分开源驱动 OpenGL 兼容层崩溃场景，提供一键注入 `__GLX_VENDOR_LIBRARY_NAME=mesa`、`MESA_LOADER_DRIVER_OVERRIDE=zink`、`GALLIUM_DRIVER=zink`、`LIBGL_KOPPER_DRI2=1`，将 Minecraft 的 OpenGL 调用实时转译至 Vulkan 执行。

---

#### 3.5 `ExtractNatives`：macOS Java 8+ `.jnilib` -> `.dylib` 后缀热重写与 `finalize()` 净空

* **上游源码定位**：
  * `launcher/minecraft/launch/ExtractNatives.cpp:L31-L92` -> `replaceSuffix()`, `unzipNatives()`, `ExtractNatives::executeTask()`, `ExtractNatives::finalize()`

* **核心机制与魔鬼防崩细节**：
  1. **macOS `.jnilib` 历史断代修复（`ExtractNatives.cpp:L52-L54, L70-L71`）**：
     远古 LWJGL 2 的 macOS 原生库包内文件扩展名为 Apple Java 6 时代的 `liblwjgl.jnilib` / `openal.jnilib`。然而自 Java 8 起，macOS 上的 OpenJDK `System.loadLibrary()` 默认只识别 `.dylib` 后缀！`ExtractNatives` 在 `javaVersion.major() >= 8` 时，在流式解压过程中实时将所有 `.jnilib` 后缀重命名为 `.dylib` 落盘，一举救活 macOS 上的全部远古版本！
  2. **退出即焚防残留污染（`ExtractNatives.cpp:L85-L91`）**：
     游戏进程结束后触发 `ExtractNatives::finalize()`，直接递归清空 `instances/<id>/natives/` 目录，确保玩家下次切换 LWJGL 版本或切换 32/64/ARM64 Java 时，绝不会加载到上一次遗留的异构动态库。

---

#### 3.6 远古时代三大深水区：`LegacyLauncher` 反射改目录、`LegacyFrame` Demo 陷阱与强退守护、`OnlineFixes` 皮肤像素重绘

* **上游源码定位**：
  * `libraries/launcher/legacy/org/prismlauncher/legacy/LegacyLauncher.java:L80-L154` -> `LegacyLauncher.launch()`, `findMinecraftGameDirField()`
  * `libraries/launcher/legacy/org/prismlauncher/legacy/LegacyFrame.java:L98-L189` -> `LegacyFrame.start()`, `ForceExitHandler`
  * `libraries/launcher/legacy/org/prismlauncher/legacy/fix/online/OnlineFixes.java:L45-L80`, `SkinFix.java:L54-L178`, `OnlineModeFix.java:L44-L65`
  * `launcher/minecraft/MinecraftInstance.cpp:L641-L644` -> Java 9+ 模块化反射放行

* **核心机制与魔鬼防崩细节**：
  1. **远古原版无视 `--gameDir` 串档污染系统 `.minecraft` 的反射绝杀（`LegacyLauncher.java:L89-L95, L129-L153`）**：
     Minecraft 1.5.2 及更早的 Alpha/Beta 版本根本没有 `--gameDir` 参数，其代码内部把存档和配置路径硬编码在了一个 `private static File` 字段中（默认永远指向 `%APPDATA%\.minecraft`，导致多实例严重串档毁档！）。`LegacyLauncher` 在加载 `mainClass` 后立即遍历所有声明字段，精准定位唯一一个 **`private static` 且非 `final` 的 `java.io.File` 静态字段**，通过 `setAccessible(true)` 将其强行覆写为当前实例的隔离 `gameDir`，同时设置 `System.setProperty("minecraft.applet.TargetDirectory", gameDir)`！
  2. **`LegacyFrame` 的三个魔鬼防呆细节（`LegacyFrame.java:L130-L188`）**：
     * **必须传 `launcher.setParameter("haspaid", "true")`**：部分远古版本如果不传 `"haspaid": "true"`，单人模式的世界存档功能会被静默禁用！
     * **`12w16a ~ 12w18a` Demo 参数存在性陷阱（`LegacyFrame.java:L135-L138`）**：最早引入试玩模式的快照只检查 `getParameter("demo") != null`，**哪怕你传 `"demo": "false"` 它也会强制把正版玩家锁进试玩模式**！因此非 Demo 启动时必须彻底省略 `"demo"` 参数键！
     * **Paulscode 音频死锁 30s 强退守护（`ForceExitHandler`）**：远古 Minecraft 点窗口右上角关闭时，音频线程经常死锁导致 `javaw.exe` 变成无窗口后台僵尸进程（进而死死锁住 Windows 实例目录文件！）。`LegacyFrame` 在 `windowClosing` 时启动守护线程并在 `applet.stop()/destroy()` 后显式调用 `System.exit(0)` 确保进程干净回收。
  3. **`OnlineFixes` 64x64 双层 / Alex 3px 细臂皮肤实时像素裁剪重绘 + Java 9+ `--add-opens`（`SkinFix.java:L92-L133`）**：
     远古版客户端只认识 `64x32` 单层 Steve (4px 宽手臂) PNG，直接加载现代 Mojang API 返回的 `64x64` 双层或 `Slim` (Alex 3px) 皮肤会出现全身贴图错位甚至黑块崩溃！`OnlineFixes` 通过 `URL.setURLStreamHandlerFactory` 劫持游戏对 `www.minecraft.net/skin/`、`s3.amazonaws.com/MinecraftSkins/`、`skins.minecraft.net` 的 HTTP 请求：
     * 实时转向现代 Mojang UUID/Profile API 拉取高清皮肤流；
     * 在内存中用 `Graphics2D` 将 `(0, 32, 56, 16)` 第二层装饰图层 Alpha 混合拍平到第一层，若 `texture.isSlim()` 则将 3px 手臂像素块向右平移拉伸重绘为 Classic 4px 布局，最后 `getSubimage(0, 0, 64, 32)` 裁剪为标准 `64x32` PNG 封装进内存 `ByteArrayUrlConnection` 喂给游戏！
     * 同时 `OnlineModeFix.java` 将已停服的 `http://www.minecraft.net/game/joinserver.jsp` 透明重写至仍存活的 `https://session.minecraft.net/game/joinserver.jsp`；并在宿主为 Java 9+ 模块化 JVM 时由 `MinecraftInstance.cpp:L641-L644` 自动补齐 `--add-opens java.base/java.net=ALL-UNNAMED` 防止反射访问网络底层抛 `InaccessibleObjectException`！

---

#### 3.7 文件、资源与内存五大前置护栏：`MCL-3732`、1.5.2 FML 预置、虚拟 Assets 重构、70% 空闲内存预警与 32 位上限拦截

* **上游源码定位**：
  * `launcher/minecraft/launch/CreateGameFolders.cpp:L18-L21`
  * `launcher/minecraft/update/LegacyFMLLibrariesTask.cpp:L17-L109` & `launcher/minecraft/VersionFilterData.cpp:L8-L53`
  * `launcher/minecraft/launch/ReconstructAssets.cpp:L21-L33` & `launcher/minecraft/AssetsUtils.cpp:L117-L263`
  * `launcher/minecraft/launch/EnsureAvailableMemory.cpp:L28-L110`
  * `launcher/minecraft/launch/VerifyJavaInstall.cpp:L45-L90`
  * `launcher/minecraft/launch/ClaimAccount.cpp:L7-L26`

* **核心机制与魔鬼防崩细节**：
  1. **`CreateGameFolders` 预建 `server-resource-packs` 免疫 `MCL-3732`**：每次启动前强制确保 `.minecraft/server-resource-packs/` 目录存在，彻底规避 MC 1.8~1.12 客户端进服自动下载服务器资源包时因父目录不存在直接抛 `FileNotFoundException` 断连退出的官方陈年 Bug。
  2. **`LegacyFMLLibrariesTask` 拯救 1.3.2 ~ 1.5.2 Forge**：当组件栈含 `+traits: ["legacyFML"]` 且安装了 `net.minecraftforge` 时，对照 `fmlLibsMapping` 检查 `.minecraft/lib/` 下是否齐全 `argo`、`guava`、`asm-all`、`bcprov-jdk15on`、`deobfuscation_data_1.5.x.zip`、`scala-library.jar`，缺失则由启动器提前从镜像源下载并拷贝到位（国内可对接 BMCLAPI 镜像），阻止 FML 启动期访问早已停服的旧链接自杀。
  3. **`ReconstructAssets` 双模式远古声音/图标还原**：解析 `assets/indexes/<id>.json` 中的 `"virtual": true`（1.7.2 等，还原至共享 `assets/virtual/<id>/`）与 `"map_to_resources": true`（1.5.2 及更早版本，直接还原至实例 `.minecraft/resources/`！），并将解析到的最终路径同时绑定至 `${game_assets}` 占位符。*(MorphCraft 优化点：Prism 此处用的是 `original.copy(assetPath)` 物理拷贝，我们在同盘下可直接复用 `core-storage` 的只读 Hardlink 瞬间建树，零额外磁盘开销且秒级完成！)*
  4. **`EnsureAvailableMemory` 物理空闲内存 `70%` 警戒线与 macOS Memory Pressure 感知**：在 Windows/Linux 上，若 `max_mem_mb * 0.7 > available_ram_mb`（macOS 上则查询系统内核 `MacOSHardwareInfo::memoryPressureLevel()` 是否处于 `Warning` / `Critical`），在拉起 JVM 前主动弹窗预警，避免用户给 16G 内存且开满浏览器的电脑硬分 14G `-Xmx` 导致系统假死黑屏或 JVM `Native memory allocation (mmap) failed`。
  5. **`VerifyJavaInstall` 32 位 JVM `2048 MiB` 寻址红线与 `ClaimAccount` 账号生命周期锁**：检测到 `javaArchitecture == "32" && maxMemAlloc > 2048` 立即输出显式错误诊断（MorphCraft 在 `auto` 内存模式下更应直接将 32 位 Java 的 `-Xmx` 封顶在 `1024~1536 MiB` 并温和提示切换 64 位托管 Java）；同时在运行期通过 `ClaimAccount` 持有账号引用锁，防止游戏途中账号被误删或并发刷新导致令牌失效。

---

#### 3.8 MorphCraft 吸纳落位方案：`crates/core-launcher` 模块化启动流水线编排

我们将上述 11 大防崩机制完整吸纳进 `crates/core-launcher/src/pipeline/` 的强类型异步 `LaunchStep` 流水线中，按阶段精准落位：

* **Phase 1（原版全版本极速稳健启动）直接落地**：
  1. `PreCreateDirsStep`：确保 `.minecraft/` 与 `.minecraft/server-resource-packs/` (`MCL-3732`) 就绪；
  2. `JavaVerifyAndMemoryGuardStep`：校验 `compatible_java_majors`（不匹配自动无感切换/拉取 `store/runtimes/` 托管 Java），执行 32 位 `1536 MiB` 封顶保护与 `max_mb * 0.7 > free_ram_mb` 内存过载温和预警；
  3. `ReconstructLegacyAssetsStep`：针对 `virtual` / `map_to_resources` 索引，使用 `core-storage` **只读硬链接（跨盘自动降级 Copy）**秒级构建虚拟资源目录；
  4. `ExtractNativesStep`：基于 `TargetJvmContext`（绑定所选 Java 真实架构 + `is_legacy_x86_arch()` 防护门禁）提取对应平台 Natives 至实例独立 `natives/` 目录，macOS Java 8+ 自动执行 `.jnilib -> .dylib` 改名，并在游戏进程退出 Guard (`Drop` / post-exit) 中自动净空目录；
  5. `EnvAndJvmArgsStep`：Windows 自动注入 Intel 核显 `-XX:HeapDumpPath=MojangTricksIntelDriversForPerformance_javaw.exe_minecraft.exe.heapdump` 及短路径/UTF-8 `@argfile` 防乱码处理；macOS 按 `FirstThreadOnMacOs` trait 注入 `-XstartOnFirstThread`；Linux 自动检测 `xrandr` 缺失注入 `-DLWJGL_DISABLE_XRANDR=true` 并支持 D-Bus Switcheroo / PRIME 独显环境变量与可选 `Zink` 模式；日志流读取器按 `java_major >= 18` 动态自适应 `UTF-8` 与系统本地编码（Windows `GBK`）。
* **Phase 2（全加载器与远古复合组件栈）落地**：
  6. `LegacyFmlLibsStep` & `ModMinecraftJarStep`：按内置 `fmlLibsMapping` 表走 BMCLAPI 镜像自动补齐 1.3.2~1.5.2 `.minecraft/lib/`；存在 `jarMods` 时采用**逆序先入为主流式归并 + 剥离 `META-INF`** 生成临时 `bin/minecraft.jar`，将主 Jar 严格置于 `-cp` 末尾并自动补齐 `-Dfml.ignoreInvalidMinecraftCertificates=true -Dfml.ignorePatchDiscrepancies=true`。
* **Phase 5（极客安全控制与怀旧完美兼容）落地**：
  7. 引入轻量级 `morphcraft-launch-wrapper.jar`（遵循 `GPL-3.0` 附独立链接例外），实现 **`stdin` UTF-8 管道凭据喂入（零命令行 `--accessToken` 暴露）**、远古 `private static File` 反射隔离防串档、`12w16a` Demo 参数规避、关闭窗口防音频线程死锁强退守护，以及可选的远古 `OnlineFixes` `64x64/Slim -> 64x32` 皮肤实时重绘代理！


---

## Stage 3-B：整合包无损原地升级三向合并算法、元数据索引与 CurseForge 禁下文件自动捕获引擎

### 0. `launcher/modplatform/`、`launcher/minecraft/mod/` 与 `BlockedModsDialog` 模块拓扑全景

在整合包导入/原地升级、多平台资源索引与受限文件捕获领域，Prism Launcher 构建了一套围绕**隔离暂存区构建（`InstanceStaging`） + 平台清单留存差集对比 + Packwiz `.index/*.pw.toml` 单资源元数据追踪 + `BlockedModsDialog` 目录监控认领**的完整流水线：

```text
PrismLauncher/
├── libraries/murmur2/src/
│   └── MurmurHash2.h/.cpp                      # 【CF 指纹核心】两遍 4 MiB 流式读取、过滤 [\t,\n,\r,' '] 空白字节的 seed=1^size MurmurHash2
└── launcher/
    ├── BaseInstance.h/.cpp                     # 实例托管整合包 6 元组持久化 (ManagedPack, ManagedPackType/ID/Name/VersionID/VersionName)
    ├── InstanceTask.h/.cpp                     # 实例构建/覆盖抽象基类：scheduleToDelete (.disabled 双杀与 saves/ 弹窗确认)、m_overrideExisting
    ├── InstanceImportTask.h/.cpp               # ZIP/MRPACK 多格式嗅探分发器 (Modrinth / Technic / Flame / MultiMC) 与解压后 User +rw 权限修复
    ├── InstanceList.cpp                        # InstanceStaging 隐藏 .tmp/<uuid6> 暂存区、Windows 杀软抢锁指数退避提交 (500ms~8s) 与 WatchLock
    ├── ResourceDownloadTask.h/.cpp             # 单资源更新安全事务：先下新文件过 Hash 校验，downloadSucceeded 后再删旧文件并迁移光影配置 .txt
    ├── modplatform/
    │   ├── ModIndex.h/.cpp                     # 跨平台统一模型 (IndexedPack, IndexedVersion, Dependency) 与 Quilt<->Fabric 核心前置互换表
    │   ├── ResourceAPI.h/.cpp                  # 统一检索/版本/依赖抽象层 (getDependencyVersion 时间倒序选优、weak_ptr 防循环引用泄漏)
    │   ├── EnsureMetadataTask.h/.cpp           # 本地野生资源反查指纹生成 .pw.toml (Modrinth SHA-512 /version_files & CF Murmur2 /fingerprints)
    │   ├── helpers/
    │   │   ├── OverrideUtils.h/.cpp            # 整合包 overrides 路径清单生成与读取 (flame/overrides.txt, mrpack/overrides.txt & client-overrides.txt)
    │   │   └── HashUtils.h/.cpp                # 异步线程池 Hasher (Md4/Md5/Sha1/Sha256/Sha512/Murmur2 统一流式封装)
    │   ├── packwiz/
    │   │   └── Packwiz.h/.cpp                  # mods/.index/<slug>.pw.toml 读写引擎 (含 x-prismlauncher-lock-update 等扩展字段与大小写容错寻址)
    │   ├── flame/
    │   │   ├── PackManifest.h/.cpp             # CurseForge manifest.json 解析 (以 fileId 为 Key 构建 QMap<int, Flame::File>)
    │   │   ├── FileResolvingTask.h/.cpp        # 批量解析 CF fileIds -> 自动向 Modrinth 按 SHA-1 跨平台静默借种 (FallbackMRBlockedMods) -> 拉取 classId
    │   │   ├── FlameInstanceCreationTask.h/.cpp# CF 整合包首次创建与原地升级差异计算、UntrustedMods 拦截、BlockedModsDialog 唤起与非 mods 资源归位
    │   │   ├── FlameAPI.h/.cpp                 # CF REST v1 封装 (含多加载器下省略 modLoaderType 参数的兼容性绕过策略)
    │   │   └── FlameCheckUpdate.h/.cpp         # CF 单资源更新检查与禁下更新 recoverUrl (/download/<fileId>) 拼装
    │   ├── modrinth/
    │   │   ├── ModrinthInstanceCreationTask.*  # .mrpack 创建与原地升级 SHA-512 差集计算、双 URL 队列降级重试、EnsureMetadataTask 批量锁定写入
    │   │   ├── ModrinthAPI.h/.cpp              # Modrinth REST v2 封装 (含 Pre-Release 版本号双向归一化与 version_id/project_id 双模依赖查询)
    │   │   └── ModrinthCheckUpdate.h/.cpp      # Modrinth 按加载器优先级轮询批量更新 (/version_files/update)
    │   └── atlauncher/ & ftb/ & import_ftb/ & technic/
    │       ├── ATLPackInstallTask.cpp          # ATLauncher 声明式 Deletes + Keeps (保护 options.txt / servers.dat) 升级清理与 MD5 BlockedMods 捕获
    │       ├── FTBPackInstallTask.cpp          # FTB API 单并发限流 (setMaxConcurrent(1)) 与内嵌 CF 受限文件捕获
    │       └── TechnicPackProcessor.cpp        # 远古 bin/modpack.jar / version.json / 1.21 NeoForge --fml.neoForgeVersion 参数嗅探转组件栈
    ├── minecraft/mod/
    │   ├── Resource.h/.cpp                     # 资源基类：.disabled 原子重命名切换、软硬链接计数识别、连带 .index 元数据销毁
    │   ├── ResourceFolderModel.h/.cpp          # 目录监听 + QMutex 串行化后台扫描队列 + 游戏运行期启停防崩确认框
    │   └── tasks/
    │       ├── ResourceFolderLoadTask.h/.cpp   # 先读 .index/*.pw.toml 再绑实体文件 (.disabled 剥离匹配)、首轮扫描自动清理 NotInstalled 孤儿元数据
    │       ├── LocalResourceUpdateTask.h/.cpp  # 写入 .pw.toml 并对 Windows '.' 开头目录设 HIDDEN | NOT_CONTENT_INDEXED (含 10.0.1 误隐藏修复)
    │       ├── LocalModParseTask.h/.cpp        # 流式解析 neoforge.mods.toml / mods.toml (+ MANIFEST.MF ${file.jarVersion} 展开) / fabric / quilt / nilmod
    │       └── GetModDependenciesTask.h/.cpp   # 必选前置递归求解器：4 集合记忆化破环、20 层深度熔断、Quilt->Fabric 回退与无元数据骨架名防重装检测
    └── ui/
        ├── pages/instance/ManagedPackPage.*    # 实例内整合包版本切换、更新日志 /linkout 双重解码安全跳转与原地升级触发入口
        └── dialogs/BlockedModsDialog.h/.cpp    # 受限文件一键打开浏览器 + Downloads / CentralModsDir 实时监听 + 拖拽注入 + SHA-1/MD5 校验认领
```

---

### 1. 整合包原地升级（In-place Modpack Update）的差异合并机制、Overrides 盲区真相与组件栈联动

#### 1.1 首次安装时的基准留存体系（`ManagedPack`、`manifest`、`overrides.txt` 与 `.index` 更新锁）

* **上游源码定位**：
  * `launcher/BaseInstance.cpp:L164-L238` -> `BaseInstance::setManagedPack()`, `isManagedPack()`, `getManagedPackID()`
  * `launcher/modplatform/flame/PackManifest.cpp:L37-L57` -> `loadManifestV1()`
  * `launcher/modplatform/flame/FlameInstanceCreationTask.cpp:L351-L390, L820-L828` -> `FlameCreationTask::createInstance()`, `validateOtherResources()`
  * `launcher/modplatform/modrinth/ModrinthInstanceCreationTask.cpp:L170-L210, L461-L475` -> `ModrinthCreationTask::createInstance()`, `ensureMetaLoop()`
  * `launcher/modplatform/helpers/OverrideUtils.cpp:L9-L61` -> `Override::createOverrides()`, `Override::readOverrides()`
  * `launcher/minecraft/mod/tasks/LocalResourceUpdateTask.cpp:L30-L71` & `launcher/ui/dialogs/ResourceUpdateDialog.cpp:L434-L448`

* **核心机制拆解**：
  Prism 在首次导入安装 CurseForge 或 Modrinth 整合包时，**并不会缓存体积庞大的旧版整合包 `.zip` / `.mrpack` 原包，也没有记录任何 `overrides` 文件的内容哈希**，而是在实例目录下落盘四类轻量级基准状态：
  1. **实例配置级来源锚点（`instance.cfg`）**：通过 `setManagedPack(type, id, name, versionId, version)` 写入 `ManagedPack=true`、`ManagedPackType`（`"flame"` / `"modrinth"` / `"ftb"` / `"atlauncher"`）、项目 ID 与当前版本 ID/名称。注意对于玩家直接拖入本地 ZIP 且无从得知平台 Project ID 的整合包，`m_managedId` 为空，但仍会记录 `ManagedPackType`，允许后续在 `ManagedPackPage` 通过本地新 ZIP 文件或自定义直链（`ManagedPackURL`）执行同格式原地升级（`ManagedPackPage.cpp:L81-L101`）。
  2. **原始平台托管清单快照**：
     * **CurseForge**：将包内 `manifest.json` 移入 `<instance_root>/flame/manifest.json`。注意 `loadManifestV1`（`PackManifest.cpp:L48`）是以 **`file.fileId`（而非 `projectId`！）作为 `QMap<int, Flame::File>` 的主键**。
     * **Modrinth**：将包内 `modrinth.index.json` 移入 `<instance_root>/mrpack/modrinth.index.json`，保留每个托管文件的目标相对路径 `path`（反斜杠统一转 `/`）、`env.client` 与 `hashes.sha512`。
  3. **纯路径级 Overrides 账本（`overrides.txt`）**：
     在将暂存区解压出的 `overrides/`（以及 Modrinth 专属的 `client-overrides/`）合并进游戏根目录前，调用 `Override::createOverrides()` 递归遍历其中所有普通文件，将**纯相对路径字符串**按行写入 `<instance_root>/flame/overrides.txt`（或 `<instance_root>/mrpack/overrides.txt` 与 `client-overrides.txt`）。
  4. **随包 Mod 的 `.index/*.pw.toml` 自动建档与单更锁定（`x-prismlauncher-lock-update = true`）**：
     整合包安装末尾，CurseForge 并发执行 `LocalResourceUpdateTask(..., /*lockUpdate=*/true)`，Modrinth 执行 `EnsureMetadataTask` 并开启 `setUpdateLock(true)`，在 `mods/.index/<slug>.pw.toml` 中统一打上 `x-prismlauncher-lock-update = true` 标记。当玩家日常在实例 Mod 页点击“检查全部 Mod 更新”时，`ResourceUpdateDialog::onMetadataEnsured()`（`ResourceUpdateDialog.cpp:L437`）检测到 `resource->lockUpdate() == true` 会**自动跳过所有随包安装的模组**，仅检查玩家自己额外添加的辅助 Mod，防止玩家手滑单独升级随包核心 Mod 破坏整合包魔改配方（KubeJS/CraftTweaker）的版本耦合！

---

#### 1.2 托管资源差集求解与 Overrides 合并真相（对比场景 A/B 的完整状态流转表）

* **上游源码定位**：
  * `launcher/modplatform/flame/FlameInstanceCreationTask.cpp:L169-L275, L834-L867` -> `FlameCreationTask::executeTask()`, `finishInstall()`
  * `launcher/modplatform/modrinth/ModrinthInstanceCreationTask.cpp:L87-L164, L530-L574` -> `ModrinthCreationTask::executeTask()`, `finishInstall()`
  * `launcher/InstanceTask.cpp:L112-L134` -> `InstanceTask::scheduleToDelete()`
  * `launcher/InstanceList.cpp:L1122-L1178` -> `InstanceList::commitStagedInstance()`
  * `launcher/FileSystem.cpp:L1272-L1292` -> `FS::overrideFolder()`

* **核心机制拆解（真实源码逐行核查！）**：
  当整合包从 `v1.2` 原地升级到 `v1.3` 时，Prism 全程先在独立暂存目录 `m_stagingPath`（`<instances_root>/.tmp/<6位UUID>`）内准备新版增量文件，同时构建一张指向旧实例游戏根目录（`oldMinecraftDir`）的待删绝对路径表 `m_filesToRemove`；待新包所有 Mod 下载完毕后，在 `finishInstall()` 中集中执行 `QFile::remove` 清理旧文件，最后由 `commitStagedInstance()` 调用 `FS::overrideFolder(destination, m_stagingPath)` 将暂存区递归覆盖进旧实例目录。

  针对 **`mods/` 托管文件（场景 A）** 与 **`config/` / `kubejs/` Overrides 文件（场景 B）**，逐行核查源码还原出的**真实状态判定矩阵**如下：

  | 资源域与细分变更场景 | Prism 上游真实源码判定逻辑与落地行为 | 源码实证与隐藏缺陷揭示（为何 MorphCraft 必须超越它） |
  | :--- | :--- | :--- |
  | **场景 A-1：随包 Mod 在 `v1.2 -> v1.3` 未变更** | **零重下、零删除**：CF 按 `oldFile->fileId == file->fileId` 求交集（`FlameInstanceCreationTask.cpp:L185`），Modrinth 按 `oldFile.hash == file.hash` (`SHA-512`) 求交集（`ModrinthInstanceCreationTask.cpp:L104`），命中即同时从 `oldFiles`（待删集）与新待下集中双双抹除。 | 若玩家此前将该未变更的随包 Mod 设为了 `.jar.disabled`，由于它既不被删也不重下，**玩家的禁用状态得以侥幸保留**；但 Modrinth 仅比对 `hash` 未比对 `path`，若包作者仅移动了文件路径而未改内容会被误判跳过。 |
  | **场景 A-2：随包 Mod 在 `v1.3` 被作者移除或升级了新版（文件名改变）** | **精准清理旧文件，绝不误删玩家手拖辅助 Mod**：留在 `oldFiles` 差集中的旧条目调用 `scheduleToDelete(..., checkDisabled = true)`（CF 需先调 `FlameAPI::getFiles(fileIds)` 反查旧 `fileId` 对应的 `fileName`，`L218-L253`）；新文件下载至暂存区后覆盖入库。**玩家自行拖入的辅助 Mod 因不在旧 `manifest` 与旧 `overrides.txt` 中，100% 完好保留！** | **隐藏缺陷 1**：删旧 Mod 时**没有同步清理 `mods/.index/<old_slug>.pw.toml`**（依赖下次打开实例 Mod 页触发 `ResourceFolderLoadTask` 的 `m_clean_orphan` 延迟擦屁股）。<br>**隐藏缺陷 2**：若离线或 CF API 故障导致 `getFiles` 失败，弹窗警告继续后会导致新旧两个版本 `.jar` 并存崩溃（`L265-L273`）。 |
  | **场景 A-3：玩家禁用了随包 Mod（`.jar.disabled`），且 `v1.3` 作者升级了该 Mod** | **双杀旧文件防冲突，但丢失禁用偏好**：`scheduleToDelete(..., checkDisabled = true)`（`InstanceTask.cpp:L126-L133`）会**同时把 `<path>` 和 `<path>.disabled` 加入 `m_filesToRemove`**，彻底删干净旧版 `.jar.disabled`；但随后下载 `v1.3` 新版时（除非它是 `required == false` 可选 Mod 再次弹窗未勾选），**会一律恢复为启用态 `.jar`**！ | 源码 `FlameInstanceCreationTask.cpp:L204` 明确留有 `FIXME: We may want to do something about disabled mods.`——玩家明明禁用了随包小地图/音效 Mod，每次升完整合包又被强行启用。 |
  | **场景 A-4：玩家手动升级了某个随包 Mod（文件名已变）** | **双版本并存崩端隐患**：`scheduleToDelete` 只按 `v1.2` 旧清单文件名尝试删除（`finishInstall` 遇到 `!QFile::exists(path)` 直接 `continue` 跳过，`ModrinthInstanceCreationTask.cpp:L559`），不会删掉玩家手换的高版本 `.jar`，但仍会把 `v1.3` 清单里的版本下进来！ | 由于没有在升级合并阶段按包内 `mod_id` / `projectId` 做二次碰撞拦截，`mods/` 下会同时出现玩家手升版与整合包新版两个同 `mod_id` 文件，启动即报 Duplicate Mod 崩溃！ |
  | **场景 B：Overrides 配置文件冲突（`config/create.toml`、`options.txt`、`kubejs/`）** | **【重大源码真相：Prism 根本没有三向哈希合并，而是“旧账本全删 + 新包无脑全盖”！】**<br>源码 `FlameInstanceCreationTask.cpp:L203` 与 `ModrinthInstanceCreationTask.cpp:L135` 赫然写着：<br>`// TODO: Currently 'overrides' will always override the stuff on update. How do we preserve unchanged overrides?`<br>其实际执行流为：<br>1. 遍历旧版 `overrides.txt`（及 `client-overrides.txt`）中的**全部路径**排入 `m_filesToRemove` 先行物理删除（唯一例外：`saves/` 前缀触发 `askIfShouldDeleteSaves` 询问玩家是否保留存档，`InstanceTask.cpp:L116-L124`）；<br>2. 将 `v1.3` 的 `overrides/` 通过 `FS::overrideFolder`（`fs::copy_options::overwrite_existing`）全量强行覆盖！ | 因为 `overrides.txt` 只存了路径没存 `v1.2` 初始基准 SHA-256：<br>1. **哪怕上游 `v1.2 -> v1.3` 根本没改 `options.txt` 或 `config/create.toml`（只是随包原样打包），玩家本地辛苦改好的键位、画质和魔改配置也会在升级瞬间被无情洗白重置！**<br>2. 唯一能幸免的只有“从头到尾从未出现在任何一版 `overrides/` 目录里”的纯玩家自建配置文件。<br>*(对比参考：`ATLPackInstallTask.cpp:L170-L280` 至少通过硬编码 `VersionKeeps` 白名单保住了 `options.txt` 与 `servers.dat`)*。 |

---

#### 1.3 加载器/MC 跨版本升级时的 `PackProfile` 重建隐患与暂存区（`InstanceStaging`）六大魔鬼细节

* **上游源码定位**：
  * `launcher/modplatform/flame/FlameInstanceCreationTask.cpp:L415-L565` & `ModrinthInstanceCreationTask.cpp:L213-L245`
  * `launcher/InstanceList.cpp:L962-L1178` -> `class InstanceStaging`, `getStagedInstancePath()`, `commitStagedInstance()`
  * `launcher/ExponentialSeries.h:L15-L36`
  * `launcher/FileSystem.cpp:L1272-L1292`
  * `launcher/minecraft/mod/tasks/LocalResourceUpdateTask.cpp:L40-L49`

* **核心机制拆解与魔鬼防崩细节 / 上游隐藏 Bug 挖掘**：
  1. **组件栈（`PackProfile`）与 `instance.cfg` 全量覆写破坏自定义补丁的深层隐患**：
     在 `FlameCreationTask::createInstance()`（`L451-L465`）与 `ModrinthCreationTask::createInstance()`（`L213-L233`）中，Prism 在暂存目录 `m_stagingPath` 下**从零新建**了 `instance.cfg` 与 `MinecraftInstance m_newInstance`，调用 `components->buildingFromScratch()` 重新写入新版 `net.minecraft` 与新版 ModLoader 版本。当最后 `commitStagedInstance()` 调用 `FS::overrideFolder(destination, m_stagingPath)` 时，暂存区新生成的 **`mmc-pack.json` 与 `instance.cfg` 会直接覆盖旧实例根目录下的同名文件**！
     * **正面效果**：整合包从 `Forge 47.2.0` 升到 `Forge 47.3.0`（甚至从 `Forge` 换到 `NeoForge`、跨 MC 小版本升级）都能自动切换加载器版本。
     * **致命副作用**：**玩家此前在旧实例 `PackProfile` 中手动添加的自定义组件（如 LWJGL 降级/升级补丁、OptiFine JarMod、自定义 Java Agent）或旧 `instance.cfg` 中的个性化 JVM 参数、专属 Java 路径、Hooks 命令与累计游玩时间 `totalTimePlayed`，会被暂存区空白新建的 `mmc-pack.json` 与 `instance.cfg` 直接冲掉！**（MorphCraft 依托 SQLite 分表存储将彻底根绝此问题！）
  2. **对抗 Windows 杀毒软件抢锁的指数退避提交器（`InstanceStaging::commitWithRetry()`，`InstanceList.cpp:L1038-L1082`）**：
     源码第 1072 行注释一针见血地指出了 Windows 启动器最大噩梦：*“the whole reason why this uses an exponential backoff retry scheme is antivirus on Windows... causes that horrible failure that is NTFS to lock files in place because they are open.”*
     * 暂存目录统一建在目标实例同分区的 `<root>/.tmp/<6位UUID>`，并在 Windows 下立即调用 `SetFileAttributesA(..., FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED)`（`L1116`），**禁止 Windows Search 索引服务介入扫描半成品目录抢锁**！
     * 提交合并时先加 `WatchLock lock(m_watcher, targetDir)` 冻结实例目录监听器，若因 Windows Defender / 火绒后台扫描刚下完的 `.jar` 导致移动或覆盖失败，利用 `ExponentialSeries(min=1, max=16, exponent=2)` 驱动 `QTimer(sleepTime * 500ms)`，依次按 **`500ms -> 1000ms -> 2000ms -> 4000ms -> 8000ms`** 异步退避重试，直至杀软释放句柄！
  3. **`OverrideUtils.cpp:L25` 致命字符串切分截断 Bug（警示案例！）**：
     看 `OverrideUtils.cpp:L25` 提取相对路径的写法：
     `auto overrideFilePath = entry.absoluteFilePath().split(name).last().remove(0, 1);`（其中 `name` 为 `"overrides"`）！
     **一旦整合包内部恰好有名为 `overrides` 的嵌套子文件夹或文件**（例如 `overrides/kubejs/server_scripts/overrides/recipes.js` 或 `overrides/config/armor_overrides.json`），`.split("overrides").last().remove(0, 1)` 会按**最后一个** `"overrides"` 切分，把路径截断成畸形的 `recipes.js` 或 `.json`，导致升级时删错甚至删不掉旧文件！（在 Rust 中必须使用 `entry_path.strip_prefix(override_root)` 严格按路径组件剥离前缀！）
  4. **CurseForge 升级漏查 `classId` 导致旧光影/材质包永久残留 Bug（`FlameInstanceCreationTask.cpp:L218-L253`）**：
     首次安装时，`FileResolvingTask::getFlameProjects()` 会根据项目 `classId` 将光影和材质包的 `targetFolder` 修正为 `"shaderpacks"` / `"resourcepacks"`；加上 `validateOtherResources()`（`L729-L815`）还会对下载后的压缩包做二次内容嗅探归位（如把误放进 `mods/` 的数据包移入 `datapacks/` 并自动开启 `GlobalDataPacksEnabled`，把地图压缩包自动解压安装进 `saves/`）。**但在原地升级删除旧文件分支（`L236-L253`），代码只调了 `FlameAPI::getFiles` 没调 `getProjects`，导致所有 `oldFiles` 的 `targetFolder` 全是默认构造值 `"mods"`**——旧版整合包里的随包光影和资源包因去 `mods/` 下找删除目标而全部漏删残留！
  5. **旧实例 `.minecraft` vs `minecraft` 目录名自适应对齐（`FlameInstanceCreationTask.cpp:L114`）**：
     `m_rootPath = QFileInfo(inst->gameRoot()).fileName();`——历史实例的游戏目录可能叫 `.minecraft` 也可能叫 `minecraft`，升级前动态读取旧实例真实的 `gameRoot()` 文件夹名赋给 `m_rootPath`，避免升级把新文件写进 `minecraft/` 而游戏实际启动还在读 `.minecraft/`！
  6. **怪异版号清洗、`.index` 误隐藏惨案修复与 `.tmp` 空间泄漏**：
     * **版号脏数据清洗**：`FlameInstanceCreationTask.cpp:L438-L443` 专门剥离了早期 NeoForge 奇葩的 `"1.20.1-"` 冗余前缀；`L458-L462` 用正则 `[.]+$` 剥离了部分野生整合包 `manifest.json` 里写出的 `"1.20.1."` 幽灵尾随点。
     * **Windows 目录隐藏属性惨案修复（`LocalResourceUpdateTask.cpp:L41-L48`）**：Prism 10.0.1 曾无脑对 `indexDir` 调 `SetFileAttributesW(..., FILE_ATTRIBUTE_HIDDEN)`，结果对不设 `.index` 子目录、直接以自身作为 `indexDir` 的 `shaderpacks` 目录误设成了系统隐藏文件夹！现代码专门加上 `if (indexDir.dirName().startsWith('.'))` 判断，并对非 `.` 开头目录显式刷回 `FILE_ATTRIBUTE_NORMAL` 自愈。
     * **覆盖升级后 `.tmp` 暂存区未清理泄漏（`InstanceList.cpp:L1154-L1168`）**：新建实例走 `FS::move(path, destination)` 暂存目录自然消失；但原地升级走 `FS::overrideFolder(destination, path)` 是**复制覆盖**，成功后竟漏掉了 `FS::deletePath(path)`，导致 `.tmp/<uuid6>` 白白残留整份整合包副本！

---

#### 1.4 MorphCraft 吸纳落位方案：补齐 `instance_override_baselines` 实现真·三向无损合并与组件栈增量事务演进

通过解剖 Prism 的 `TODO` 痛点与覆写缺陷，我们发现当前 `SPECIFICATION.md` 第 4.3 节中 `instance_files` 仅追踪了入驻 CAS 池的 `mods / resourcepacks / shaderpacks`（含 `origin`、`enabled`、`version_locked`），而**缺少对不入 CAS 池的可写 `config/ & kubejs/ & options.txt` 随包初始基准哈希的记录表**！

我们在 `crates/core-db` 与 `crates/core-modplatform/src/updater/` 中进行**跨代级超越重构**（原生 Rust 实现，不移植 C++ 代码）：

1. **反向补齐 `SPECIFICATION.md` 4.3 节核心数据库 Schema**：
   * 在 `cas_blobs` 表新增 `murmur2_fingerprint INTEGER` 字段（建索引），文件入池单次流式读取同时算出 `SHA-256 + SHA-1 + CF Murmur2`。
   * 在 `instance_files` 表补充可选冗余关联列 `upstream_project_id TEXT` 与 `upstream_file_id TEXT`（加速同项目跨版本演进配对，即使离线无缓存也能瞬间关联）。
   * **新增第 8 张核心表 `instance_override_baselines`（真·三向无损合并的基石）**：
     ```sql
     -- 8. 整合包 Overrides 原始基准指纹表（支撑 config/、kubejs/、options.txt 真·三向无损合并）
     CREATE TABLE instance_override_baselines (
         instance_id TEXT NOT NULL,
         relative_path TEXT NOT NULL,      -- 严格规范化相对路径（禁止 '..'，统一 '/' 分隔，如 'config/create-client.toml'）
         pack_version_id TEXT NOT NULL,    -- 写入该基准时的整合包版本标识
         baseline_sha256 TEXT NOT NULL,    -- 整合包原始下发时的未修改内容 SHA-256 (Base Hash)
         file_size INTEGER NOT NULL,
         updated_at INTEGER NOT NULL,
         PRIMARY KEY (instance_id, relative_path),
         FOREIGN KEY (instance_id) REFERENCES instances(id) ON DELETE CASCADE
     );
     ```

2. **MorphCraft 整合包无损原地升级（In-place Update）真·三向合并完整算法（`ThreeWayPackUpdater`）**：
   * **Step 0（强制时间机器护航）**：执行任何合并前，自动调用 `core-storage` 生成一份 `instance_snapshots`（`trigger_reason = "整合包原地升级 v1.2 -> v1.3 前自动快照"`，秒级备份 `instance_files`、`instance_components`、`instance_override_baselines` 清单及 `config/` `tar.zst` 归档）。
   * **Step 1（CAS 托管资源合并：`mods/`、`resourcepacks/`、`shaderpacks/`）**：
     以 `instance_files` 中 `origin = 'modpack'` 的记录作为旧基准集 `OldModpackSet`：
     * **绝对保护区**：所有 `origin = 'user'`（玩家自加 Mod/光影）及 `version_locked = 1` 的记录默认原样保留。
     * **继承玩家启停偏好（修复 Prism `FIXME`）**：若某随包 Mod 在 `v1.2` 被玩家设为禁用（`enabled = 0`，磁盘为 `.jar.disabled`），当 `v1.3` 通过相同 `upstream_project_id` 或相同 `cas_blobs.mod_id` 匹配到新版文件时，**自动在新版记录上继承 `enabled = 0`（直接硬链接映射为 `<new_mod>.jar.disabled`）**！
     * **拦截同 `mod_id` 手动升级双版本崩端**：将 `v1.3` 新增/更新的随包 Mod 入池解析出 `mod_id` 后，与实例内保留的 `origin = 'user'` 或 `version_locked = 1` 模组的 `mod_id` 做碰撞校验；一旦发现玩家已手动装有更高版本的同 `mod_id` 模组，自动跳过或禁用整合包低版本副本并在升级报告中温和提示，绝不制造双版本启动崩溃！
   * **Step 2（可写配置区 `Overrides` 真·三向哈希合并：对比旧基准 `B` vs 本地磁盘现值 `L` vs 新包文件 `N`）**：
     ```rust
     pub enum OverrideMergeDecision {
         /// L == B && N != B -> 玩家未改过该配置，上游 v1.3 更新了它：安全静默覆盖为 N，更新 baseline = N
         FastForwardToNew,
         /// L != B && N == B -> 玩家本地改过键位/配置，且上游 v1.2->v1.3 原样打包未动它（占 90%+ 场景！）：
         /// 100% 无损保留玩家本地文件 L，baseline 维持 B (= N)！彻底终结每次升包配置被洗白的噩梦！
         KeepUserModified,
         /// L == B && N == None -> 玩家未改，上游在 v1.3 移除了废弃配置或旧 KubeJS 脚本：安全物理删除 L 并移除 baseline
         CleanRemovedUpstream,
         /// L != B && N == None -> 玩家改过，但上游移除了该文件：保留本地文件 L 并删除 baseline（降级转为纯用户自定义文件）
         DetachToUserFile,
         /// L != B && N != B && L != N -> 真冲突（玩家与上游在 v1.3 同时修改了同一文件）：
         /// - 对 options.txt / servers.dat 等个人偏好保护名单：默认保留 L，将 N 旁路存为 <file>.pack-new 备查，baseline 更新为 N；
         /// - 对 config/ 与 kubejs/ 魔改文件：在升级差异预览抽屉列出冲突，默认采用新版 N 保证整合包脚本不崩，同时将玩家旧文件自动备份为 <file>.user.bak（且随时可通过快照一键回滚）！
         ConflictBackupAndApplyNew,
     }
     ```
   * **Step 3（`instance_components` 组件栈增量事务演进，绝不冲掉实例设置与极客补丁）**：
     原地升级绝不覆盖 `instances` 主表的 `jvm_max_mb`、`extra_jvm_args`、`java_override_path`、Hooks 与 `total_playtime_sec`！仅在 SQLite 事务中增量更新 `net.minecraft` 与整合包声明的主加载器 `component_uid`（若整合包从 `1.20.1 Forge` 升至 `1.21.1 NeoForge`，精准移除旧主加载器 `net.minecraftforge` 并插入 `net.neoforged`），完整保留玩家自定义的 `custom_patch_json` 与额外组件；若跨 MC 大版本导致某玩家自加组件（如旧版 OptiFine）的 `mc_version` 约束失配，自动将其标记为 `enabled = 0` 并在升级摘要提示，零数据丢失！
   * **Step 4（同盘 `.tmp` 原子合并与必达清理 Guard）**：采用 `StagingDirGuard` (`Drop` trait 自动递归清理 `.tmp/<uuid>`，修复 Prism 覆盖模式下遗忘清理 `.tmp` 的空间泄漏 Bug)，文件替换遇到 Windows 杀软占用 `os error 32` 时复用 `500ms ~ 8000ms` 指数退避重试。

---

### 2. CurseForge 禁第三方下载（`downloadUrl == null`）的三层兜底链路与 `Downloads` 自动捕获状态机

#### 2.1 第一层静默借种（`FallbackMRBlockedMods`）与第二层官网 `/download/<fileId>` 精确拼装

* **上游源码定位**：
  * `launcher/modplatform/flame/FileResolvingTask.cpp:L94-L185` -> `Flame::FileResolvingTask::netJobFinished()`
  * `launcher/modplatform/flame/FlamePackIndex.cpp:L25-L34` -> `Flame::Parse::loadIndexedPack()`
  * `launcher/modplatform/flame/FlameInstanceCreationTask.cpp:L603-L645` -> `FlameCreationTask::idResolverSucceeded()`
  * `launcher/modplatform/flame/FlameCheckUpdate.cpp:L101-L195` -> `FlameCheckUpdate::collectBlockedMods()`
  * `launcher/ui/pages/instance/ManagedPackPage.cpp:L59-L70` & `launcher/ui/pages/modplatform/ResourcePage.cpp:L581-L598`

* **核心机制拆解**：
  当 CurseForge 作者开启“禁止第三方启动器通过 API 直链下载”时，CurseForge REST v1 `/mods/files` 返回的 JSON 中 `downloadUrl` 字段为 `null`（但**依然完整返回了 `fileName`、`fileLength`、`fileFingerprint` 以及 `hashes` 数组中的 `algo: 1` (`sha1`) 和 `algo: 2` (`md5`) 校验值**，`FlameModIndex.cpp:L11-L21, L111-L120`）！Prism 对此设计了**先静默借种、再精准跳页**的两级前置消解：
  1. **第一层（杀手级体验优化！）：基于 SHA-1 的 Modrinth 跨平台静默替补（`FallbackMRBlockedMods`，默认 `true`）**：
     在 `FileResolvingTask::netJobFinished()`（`L109-L176`）中，Prism 收集所有 `downloadUrl` 为空但具备 `sha1` 哈希的受限条目，一次性向 Modrinth 发起批量哈希反查请求 `ModrinthAPI::currentVersions(hashes, "sha1")`（`POST https://api.modrinth.com/v2/version_files`）。**只要该模组作者（或合规镜像发布者）在 Modrinth 上传过字节完全一致的同一构建包（SHA-1 100% 吻合），Prism 直接提取 Modrinth 返回的 CDN `downloadUrl` 填入内存清单，当场解除封锁，全程静默直连下载，玩家甚至感知不到该 Mod 在 CurseForge 禁了三方下载！**
  2. **第二层：零猜测的官网下载落地页 URL 拼装规则与特殊 Slug 避坑**：
     对于 Modrinth 上确实不存在的纯 CurseForge 独占禁下文件，Prism 绝不靠本地显示名称去“猜” Slug 或硬编码 `/minecraft/mc-mods/` 路径（因为整合包 `files[]` 中经常混有禁三方下载的材质包 `/texture-packs/`、光影 `/shaders/` 或数据包 `/customization/`），而是：
     * 先调 `FlameAPI::getProjects(addonIds)`（`POST /v1/mods`）获取项目官方结构中的 `data.links.websiteUrl`（`FlamePackIndex.cpp:L31`，已由 CurseForge 官方按真实 `classId` 分类与合法化转义后的 Slug 拼好，如 `https://www.curseforge.com/minecraft/mc-mods/optifine-something`）；
     * 再按固定模板拼装直达下载触发页：
       `QString("%1/download/%2").arg(result.pack.websiteUrl, QString::number(result.fileId))`（`FlameInstanceCreationTask.cpp:L612`）。

* **魔鬼细节 / 隐藏防崩点**：
  1. **防止 `websiteUrl` 尾随斜杠导致双斜杠路由失效**：部分历史 CurseForge 项目的 `links.websiteUrl` 末尾可能自带 `'/'`（注意 Prism 在 `FlamePackIndex.cpp:L60-L72` 中专门对 `issuesUrl` / `sourceUrl` / `wikiUrl` 做了 `if (endsWith('/')) chop(1)`，却漏了对第 31 行的 `websiteUrl` 做 `chop(1)`！在 MorphCraft 中拼接 `/download/<fileId>` 前必须强制 `.trim_end_matches('/')`，否则拼出 `//download/<id>` 极易在 Cloudflare / Next.js 前端路由重定向时丢失 5 秒自动下载计时器）。
  2. **CurseForge `/linkout?remoteUrl=` 双重 Percent 编码剥离与协议注入防护（`ManagedPackPage.cpp:L59-L68` & `ResourcePage.cpp:L581-L598`）**：
     CurseForge 返回的 HTML 描述与 Changelog 中所有外部链接均被篡改为无 Scheme 的相对路径 `/linkout?remoteUrl=https%253a%252f%252f...`（双重 URL 编码！）。Prism 拦截点击后执行**两次解码**（`QUrlQuery::FullyDecoded` + `QUrl::fromPercentEncoding`），并**严格校验解码后的 `scheme` 只能是 `"http"` 或 `"https"`**，防止恶意项目描述内嵌 `file://`、`javascript:` 或自定义注册表协议触发远程代码执行（RCE）！

---

#### 2.2 第三层 `BlockedModsDialog` 目录监听、文件名预筛致命盲区（浏览器 `(1)` 重命名漏抓真相）与 `Murmur2` 空白过滤哈希

* **上游源码定位**：
  * `launcher/ui/dialogs/BlockedModsDialog.h:L38-L96` & `launcher/ui/dialogs/BlockedModsDialog.cpp:L46-L430`
  * `launcher/modplatform/helpers/HashUtils.cpp:L83-L164` -> `Hashing::hash()`, `Hashing::Hasher::executeTask()`
  * `libraries/murmur2/src/MurmurHash2.cpp:L18-L106` -> `Murmur2::hash()`, `FourBytes_MurmurHash2()`
  * `launcher/Application.cpp:L699-L702`

* **核心机制拆解**：
  当存在无法跨平台借种的受限文件时，`BlockedModsDialog` 模态阻塞当前安装任务并启动三路捕获机制：
  1. **监听目录范围（`setupWatch()` & `watchPath()`，`BlockedModsDialog.cpp:L192-L224`）**：
     * 默认同时监听 **`DownloadsDir`**（默认取 `QStandardPaths::DownloadLocation` 系统下载目录，递归开关 `DownloadsDirWatchRecursive` 默认为 `false` 以防用户下载目录子文件夹过多撑爆 Linux `inotify` 上限）与 **`CentralModsDir`**（全局共享模组目录，强制 `watchRecursive = true`）。
     * 支持用户点击 `"Open Missing"` 一键调用 `QDesktopServices::openUrl` 在默认浏览器批量打开所有未匹配文件的 `/download/<fileId>` 页面，也支持手动点 `"Add Download Folder"` 追加监听路径或**直接将下载好的 `.jar` 拖入对话框窗口（`dropEvent` `L95-L118`）**。
  2. **认领匹配与全齐自动放行流水线**：
     * 目录发生变动触发 `QFileSystemWatcher::directoryChanged` -> 先调 `validateMatchedMods()`（`L379-L397`）校验此前已认领的文件是否依然存在（若被用户误删或被杀毒软件隔离消失，立刻回退为 `matched = false` 红色未找到状态！） -> 调 `scanPath()` 扫描候选文件排入 `m_pendingHashPaths` -> 后台线程池 `ConcurrentTask("MakeHashesTask")` 异步流式计算哈希（CurseForge 整合包传 `"sha1"`，ATLauncher 传 `"md5"`） -> `checkMatchHash()` 忽略大小写比对命中后标记 `mod.matched = true` -> 一旦 `std::ranges::all_of(m_mods, matched)` 全部凑齐，`update()`（`L173-L175`）**自动触发 `accept()` 关闭对话框**，无缝恢复后续安装！
  3. **可选清理 `Downloads` 临时副本的安全边界（`BlockedModsDialog.cpp:L289-L300` & `FlameInstanceCreationTask.cpp:L708-L716`）**：
     当全局设置 `MoveModsFromDownloadsDir == true`（默认 `false`）时，**仅当匹配文件的绝对路径前缀确实位于系统 `DownloadsDir` 目录之内**（`QFileInfo(path).absoluteFilePath().startsWith(downloadDir)`）时才置 `mod.move = true` 执行 `FS::move` 剪切清理；若文件来自 `CentralModsDir` 或用户从其他备份盘拖入，强制保持 `FS::copy` 复制，绝不偷删用户的本地模组母本！
  4. **CurseForge 专属 `Murmur2` 空白过滤指纹算法精确还原（`MurmurHash2.cpp:L18-L106` & `HashUtils.cpp:L104-L108`）**：
     在 `EnsureMetadataTask::flameVersionsTask()` 反查本地未知 `.jar` 的 CurseForge 身份时，必须计算 CF 特制的归一化 32 位无符号 MurmurHash2 指纹：
     * **空白字符剥离规则**：凡遇到字节值为 **`9` (`\t`)、`10` (`\n`)、`13` (`\r`)、`32` (`' '`)** 的四个 ASCII 空白字节一律跳过不计入哈希流！
     * **两遍 `4 MiB` 缓冲流式计算**：因 MurmurHash2 初始化种子必须先知道有效总字节数 `size`（`h = 1 ^ size`，固定 `seed = 1`，乘数常量 `m = 0x5bd1e995`，右移常量 `r = 24`），`Murmur2::hash()` 第一遍以 `4 MiB` 缓冲流式扫描统计剔除空白后的精确 `size`，调用 `seek(0)` 回到文件头后，第二遍每凑满 4 个非空白字节按小端序 `uint32_t` 混入状态机，无需将几十 MB 的大型 Mod 一次性读入内存！

* **魔鬼细节 / 隐藏防崩点（挖出 Prism 的重大漏抓 Bug！）**：
  1. **macOS TCC 隐私授权弹窗时序防呆（`BlockedModsDialog.cpp:L64-L70`）**：
     构造函数故意使用 `QTimer::singleShot(0, this, ...)` 将 `setupWatch()` 延迟到窗口真正渲染上屏之后执行——否则在 macOS 上访问 `~/Downloads` 会立刻触发系统级“允许访问下载文件夹”TCC 弹窗，若此时 `BlockedModsDialog` 还没画出来，玩家看到莫名其妙的权限请求极易点“拒绝”导致永久监听失效！
  2. **软链接环（Symlink Loop）死循环免疫（`watchPath()`，`L207-L223`）**：递归监听子目录时全程强制转换 `canonicalFilePath()` 并检查 `m_watcher.directories().contains(toWatchPath)`，防止软链接指向祖先目录引发无限递归崩溃。
  3. **【重磅发现】浏览器重名自动改名 `OptiFine_1.20.1 (1).jar` 导致 Prism 彻底瞎掉漏抓的真相（`checkValidPath()`，`L244, L317-L376`）**：
     为什么社区常有玩家反馈“明明在浏览器把受限 Mod 下进 `Downloads` 了，Prism 却死活识别不到”？逐行细读 `scanPath()` -> `checkValidPath()` 真相大白：
     * Prism 为了省算力，**并没有对监听目录里新出现的 `.jar` 直接算 Hash，而是先用 `checkValidPath(file)` 做了一道死板的文件名门槛拦截**！
     * 它的宽松匹配 `laxCompare`（`L329-L350`）仅将 `'-', '+', '.', '_'` 四种字符替换为空格后做字符串全等比对。
     * **一旦用户 `Downloads` 目录里以前下过同名文件（或手快点了两次下载），Chrome / Edge / Firefox 会自动将新下好的文件命名为 `OptiFine_1.20.1 (1).jar`（或中文 Windows 复制产生的 ` - 副本.jar`）**——此时 `fsName` 变成 `"optifine 1 20 1 (1) jar"`，与 `metaName` `"optifine 1 20 1 jar"` **不相等**！`checkValidPath()` 直接返回 `false` 跳过该文件，后台 `Hasher` 根本没机会启动！（只有玩家手动把 `OptiFine_1.20.1 (1).jar` 拖进弹窗触发 `dropEvent`，因为第 106 行 `dropEvent` 直接调了 `addHashTask(filePath)` 绕过了 `checkValidPath`，才能靠 SHA-1 认领成功！）
  4. **小端序强转隐患（`MurmurHash2.cpp:L72`）**：`uint32_t k = *reinterpret_cast<const uint32_t*>(data);` 存在未对齐内存读取 UB 与大端序架构结果错误隐患，Rust 重构时必须使用 `u32::from_le_bytes(chunk)`。

---

#### 2.3 Windows 独占写锁/杀软抢锁竞态盲区剖析与 MorphCraft `BlockedDownloadWatcher` 防崩状态机设计

* **Prism 在 Windows 浏览器下载落盘瞬间的两大竞态盲区（`BlockedModsDialog.cpp:L184-L189` & `HashUtils.cpp:L83-L85`）**：
  核查 `BlockedModsDialog::directoryChanged()` 与 `Hashing::hash()` 可发现，Prism **完全没有对刚出现在 `Downloads` 目录的文件做任何“句柄锁探测”或“写入完成稳定性退避重试”**：
  1. **盲区 1（杀毒软件 / SmartScreen 瞬间抢占独占锁导致永久失联）**：Chrome/Edge 将 `.crdownload` 重命名为 `.jar` 的同一毫秒，触发 `directoryChanged`，与此同时 Windows Defender SmartScreen 或火绒/360 立刻以独占模式打开该 `.jar` 查毒；`Hasher` 线程调用 `device->open(QFile::ReadOnly)` 撞上 `ERROR_SHARING_VIOLATION` 直接返回 `""` 并触发 `Hasher::failed` 静默丢弃。**由于此后 `Downloads` 目录不会再有目录项增删事件（不会再触发 `directoryChanged`），哪怕 500ms 后杀软释放了文件锁，Prism 也再也不会去重算这个文件，界面永久卡死在红色 `✘ Not Found`！**
  2. **盲区 2（非临时后缀下载器边写边读半截脏哈希）**：若用户使用某些直接创建目标 `.jar` 流式追加写入的下载工具，`QFileSystemWatcher::directoryChanged` **仅在文件首次创建的瞬间触发一次**（后续单纯往文件追加字节不改变目录项，Windows/Qt 目录级 Watcher 不会重复报警），`Hasher` 立刻打开读到半截 `0 KB / 512 KB` 数据算出错误 SHA-1 判定不匹配后直接放弃，待几秒后文件真正写完却无人唤醒重算！

* **MorphCraft 吸纳落位方案：`crates/core-modplatform/src/curseforge/blocked_watcher.rs` 四级免打扰与零漏抓捕获引擎**
  1. **四级渐进消解流水线（最大化免去手工开浏览器！）**：
     * **L1 本地 CAS 池秒级命中**：先拿 CurseForge API 返回的 `(sha1)` 查询本地 SQLite `cas_blobs` 表——只要玩家以前装别的整合包下过同款文件，**0 网络请求直接从 `store/blobs/` 硬链接建链放行**！
     * **L2 国内 `MCIM` 镜像 + Modrinth `/v2/version_files` SHA-1 双通道静默借种**：默认优先向 `MCIM` 镜像与 Modrinth 批量查询该 `sha1` 的直链，命中并流式校验 `SHA-1` 一致后直接入驻 CAS 池。
     * **L3 内置一键辅助跳页**：仅对全网无镜像的硬核独占文件展示受限下载抽屉，精确拼装 `website_url.trim_end_matches('/') + "/download/" + file_id`（支持一键分批打开系统默认浏览器，或唤起受控 Tauri 辅助 WebView 窗口）。
     * **L4 `notify` 跨平台低开销文件事件监控 + 拖拽直投**：基于 Rust `notify` crate 监听系统 `Downloads` 目录（macOS 同样遵循弹窗渲染后再挂载 Watcher 的 TCC 权限时序防呆，并用规范化 `canonicalize` 集合免疫符号链接环）。
  2. **彻底根治 `(1)` 重命名漏抓与 Windows 抢锁/半截文件的 `FileStabilityProbe` 状态机**：
     * **废除脆弱文件名门槛，改用 `扩展名过滤 + O(1) 期望字节数预筛`**：
       1. 直接忽略 `.crdownload`、`.part`、`.download`、`.opdownload`、`.tmp` 等浏览器未完成临时后缀；
       2. **完全无视文件名是否带 `(1)`、`(2)`、` - 副本` 甚至乱码文件名**！只要扩展名属于 `.jar` / `.zip` / `.litemod`，立即读取 `std::fs::metadata` 的 `file.len()` 与待捕获列表中的 CurseForge `fileLength` 比对（若 API 提供了精确 `fileLength`，字节数不等说明要么不是目标文件、要么还在半截写入中，连 `File::open` 都不用调，0 磁盘读取开销瞬间完成预筛；若某平台未提供 `fileLength`，则只要在监控期间新建/修改即放行算 Hash）！
     * **带指数退避与稳定窗口的文件探针（`FileStabilityProbe`）**：
       ```rust
       /// 针对监控目录内新捕获/写入变更候选文件的防抢锁、防半截哈希状态机
       pub struct CandidateProbe {
           pub path: PathBuf,
           pub last_seen_size: u64,
           pub attempt: u8,          // 最大重试 10 次（150ms -> 300ms -> 600ms -> 1.2s ... 覆盖 ~15s 慢速网与杀软扫描窗口）
           pub next_poll_at: Instant,
       }
       ```
       当 `notify` 捕获到 `Create` / `Modify` / `Rename` 事件时，将其推入异步 `CandidateProbe` 池：
       * 若打开文件遇到 Windows `ERROR_SHARING_VIOLATION (32)` / `ERROR_LOCK_VIOLATION (33)`（浏览器尚未释放写句柄或杀毒软件正在查毒），或发现当前 `file_size` 仍在增长 / 小于最小期望体积，**绝不丢弃**，自动按 `150ms * 2^attempt`（封顶 `2000ms`）推迟 `next_poll_at` 继续轮询；
       * 待连续两次采样体积稳定且成功以共享读打开流式校验 `SHA-1`（或 `MD5` / `Murmur2`）100% 匹配后，**立即流式写入 `store/blobs/` 设为 `readonly = true` 入库**；
       * 若用户开启“认领后自动清理 `Downloads` 临时文件”且 `candidate_path.starts_with(&downloads_dir)` 为真，在入池成功后异步删除原文件（若此时杀软又锁住了删除权限，后台静默延迟 2s 清理，绝不阻塞主安装进度！）。

---

### 3. Mod 依赖递归求解（`GetModDependenciesTask`）、跨加载器兼容边界与 `.index` 元数据生命周期

#### 3.1 四集合记忆化防环、20 层深度熔断与跨加载器兼容边界（1.20.1 NeoForge/Forge 与 Quilt/Fabric API 自动互换回退）

* **上游源码定位**：
  * `launcher/minecraft/mod/tasks/GetModDependenciesTask.h:L42-L92` & `GetModDependenciesTask.cpp:L38-L339`
  * `launcher/minecraft/PackProfile.cpp:L1028-L1080` -> `getModLoaders()`, `getSupportedModLoaders()`, `getSupportedModLoadersOrOverride()`
  * `launcher/modplatform/ModIndex.h:L319-L335` -> `ModPlatform::getOverrideDeps()`
  * `launcher/modplatform/flame/FlameAPI.cpp:L251-L259, L387-L425` & `launcher/modplatform/ResourceAPI.cpp:L94-L163`

* **核心机制拆解**：
  1. **只拉必选前置 + 四集合先占式记忆化破除循环依赖死锁（`GetModDependenciesTask.cpp:L129-L195`）**：
     * 过滤条件仅保留 `verDep.type == ModPlatform::DependencyType::REQUIRED`（跳过 `OPTIONAL` / `EMBEDDED` / `TOOL` / `INCLUDE`）。
     * 在 `prepareDependencyTask(dep, provider, level)` 发起异步网络请求**之前**（第 192 行），**立即将构造好的占位节点 `pDep` 先行推入 `m_packDependencies`**！随后任何子任务在 `getDependenciesForVersion()` 中都会依次校验四个集合：
       1. 当前节点单次扫描局部列表 `cDependencies`；
       2. 用户本次已主动勾选待下载的顶层列表 `m_selected`；
       3. 实例内已装资源（含 `mods/` 及全部 `resourceLists()`）的 `.index` 元数据列表 `m_mods`；
       4. 全局已入队递归前置列表 `m_packDependencies`。
       无论是直接循环依赖 `A <-> B`、三角环 `A -> B -> C -> A` 还是复杂菱形依赖网，第二次遇到同一 `(provider, addonId / versionId)` 时立即命中集合短路跳过，**从根源上保证有向图遍历绝不死循环且同一前置最多只发一次 API 请求**！
     * **20 层硬深度熔断（`L105, L229-L233`）**：初始传入 `level = 20`，每递归下钻一层 `level - 1`；若遭遇恶意构造的超长依赖链触及 `level == 0`，立即打印警告并 `removePack` 安全中止。
     * **Modrinth 无 `project_id` 仅 `version_id` 依赖兼容（`L136, L234-L243`）**：Modrinth 允许依赖项仅指定精确 `version_id` 而留空 `project_id`；解析器先调 `/v2/version/<id>` 拉回版本实体反推出真实 `addonId`，再二次执行 `getOverride` 替换检查与项目详情补全。
  2. **跨加载器兼容边界的精确制导（`PackProfile::getSupportedModLoaders()`，`PackProfile.cpp:L1050-L1061`）**：
     * **`NeoForge` 与 `Forge` 的 `1.20.1` 历史分水岭门禁**：
       `if (getComponentVersion("net.minecraft") == "1.20.1" && loaders.contains(ModLoaderType::NeoForge)) { loaders.insert(ModLoaderType::Forge); }`
       **严格限定仅当 MC 版本精确等于 `"1.20.1"` 时**，NeoForge 实例才自动兼容下载 Forge 模组与前置；`1.20.2+` 起因 NeoForge 重构包名破坏二进制兼容，严格隔离绝不混装！
     * **`Quilt` 与 `Fabric` 的核心前置双向代换与自动回退（`ModIndex.h:L319-L335`, `GetModDependenciesTask.cpp:L112-L126, L213-L222`）**：
       `Quilt` 实例默认兼容 `Fabric` 模组，且内置 `getOverrideDeps()` 双向映射表（涵盖双平台的 **Fabric API <-> QSL/QFAPI**、**Fabric Language Kotlin <-> QKL**）：在 Quilt 下拉取依赖 Fabric API 的模组时，优先自动替换为 QFAPI；**更绝的是（`L213`），如果某刚发布的新 MC 快照/正式版上 QFAPI 尚未跟进导致查询为空，状态机自动捕获空结果并无缝 Fallback 回退下载原版 Fabric API**！同时极客还可通过 `OverrideModDownloadLoaders` 开关（如安装了 **Sinytra Connector** 信雅互联的 Forge/NeoForge 实例）手动解锁跨生态下载 Fabric 模组！

* **魔鬼细节 / 隐藏防崩点**：
  * **CurseForge `/mods/{id}/files` 接口单加载器参数陷阱绕过（`FlameAPI.cpp:L251-L258` vs `ResourceAPI.cpp:L138`）**：
    CurseForge 搜索接口支持数组 `modLoaderTypes=[1,6]`，但**获取单项目文件列表接口 `/mods/{id}/files` 的 `modLoaderType` 参数只能传单个整数**！一旦当前实例处于多兼容加载器状态（如 `1.20.1 NeoForge + Forge` 或 `Quilt + Fabric`，`args.loader.size() > 1`），如果只传主加载器就会漏掉仅标记了兼容加载器的前置！Prism 在 `args.loader.size() != 1` 时**故意省略 `&modLoaderType=` 参数**，拉取该 MC 版本下全部文件（`pageSize=10000`），再在本地内存通过 `args.loader.intersects(file.loaders)` 过滤并按 `RFC 3339` `date` 倒序挑选最新可用文件！

---

#### 3.2 本地包内元数据解析（`LocalModParseTask` `${file.jarVersion}` 展开）、`.index` 孤儿自洁与防重装双层匹配

* **上游源码定位**：
  * `launcher/minecraft/mod/tasks/LocalModParseTask.cpp:L125-L685` -> `ReadMCModTOML()`, `processZIP()`
  * `launcher/minecraft/mod/tasks/ResourceFolderLoadTask.cpp:L57-L158` -> `ResourceFolderLoadTask::executeTask()`
  * `launcher/minecraft/mod/ResourceDownloadTask.cpp:L103-L128` -> `ResourceDownloadTask::downloadSucceeded()`
  * `launcher/FileSystem.cpp:L1830-L1855` -> `FS::getUniqueResourceName()`

* **核心机制与魔鬼防崩细节**：
  1. **Forge / NeoForge `${file.jarVersion}` 与 Gradle 烂尾宏展开绝活（`LocalModParseTask.cpp:L599-L640`）**：
     大量现代 Forge / NeoForge 模组的 `META-INF/mods.toml` 或 `META-INF/neoforge.mods.toml` 里写的版本号根本不是数字，而是字面量占位符 **`"${file.jarVersion}"`**！`processZIP()` 在单遍流式扫描 ZIP 中央目录时：
     * 一旦在 `mods.toml` 读到 `version == "${file.jarVersion}"`，并不终止扫描，而是继续在包内定位 `META-INF/MANIFEST.MF`，按行提取 `Implementation-Version: ` 字段回填真实版本号！
     * **防奇葩作者烂构建兜底（`L632`）**：有些模组作者写错了 `build.gradle`，导致 `MANIFEST.MF` 里印出了 `"task ':jar' property 'archiveVersion'"` 这种荒唐字符串，Prism 专门拦截该特征串并对齐 Forge 官方运行期行为将其归一化为 `"NONE"`！
     * 此外针对 `mcmod.info` 中偷懒没改模板名字的 `"Example Mod"` 自动忽略回退文件名（`L42`），针对内嵌了 `nilloader` 本体的独立 Agent NilMod 专门排除 `"nilloader.nilmod.css"` 防止张冠李戴（`L660`）。
  2. **`.jar` 与 `.jar.disabled` 同名并存冲突自愈（`ResourceFolderLoadTask.cpp:L75-L83` & `FileSystem.cpp:L1830-L1855`）**：
     当玩家先禁用了 `sodium.jar.disabled`，随后又手拖了一个同名 `sodium.jar` 进目录时，若不处理会导致下次禁用新版时覆盖报错。`FS::getUniqueResourceName()` 检测到剥离 `.disabled` 后的启用态同名文件已存在时，自动将旧禁用文件安全重命名为 `sodium.jar.duplicate`（递增 `duplicate2`...），优先保障启用态模组正常运行！
  3. **`.disabled` 元数据无缝桥接与孤儿 `.pw.toml` 自洁（`ResourceFolderLoadTask.cpp:L94-L128`）**：
     * 加载目录时先扫描 `.index/*.pw.toml` 建立初始期望表（状态置为 `NotInstalled`），再扫描实体文件：若实体文件处于 `.disabled` 禁用态，自动 `chopped(9)` 匹配原文件名将 `.pw.toml` 元数据无缝转移绑定至禁用态 `Resource` 对象！
     * 若玩家在外部资源管理器直接手动删掉了某个 `.jar`，首轮目录加载（`m_clean_orphan == true`）完毕后所有仍停留在 `NotInstalled` 状态的孤儿 `.pw.toml` 会被自动清理销毁（修复 `PolyMC#996` 幽灵已安装假象）！
  4. **单资源更新“先下后删”原子保护与光影配置跟随迁移（`ResourceDownloadTask.cpp:L103-L128`）**：
     升级单个 Mod 或光影包时，哪怕新旧文件名不同，也绝不在下载前删旧文件；唯有新文件通过 `ChecksumValidator` 落盘触发 `downloadSucceeded()` 后，才调用 `uninstallResource(oldFilename, /*preserveMetadata=*/true)` 删掉旧版实体文件；**且若当前更新的是光影包（`ShaderPackFolderModel`），还会自动将玩家调好的同名前缀光影配置文件 `<oldShader>.zip.txt` 重命名迁移为 `<newShader>.zip.txt`（Iris / OptiFine 光影配置约定）**，极其细腻！
  5. **防重装双层匹配与 Prism 留下的跨平台盲区（`GetModDependenciesTask.cpp:L319-L339`）**：
     * 对无 `.index` 元数据的手拖野生 `.jar`，Prism 用 `isLocalyInstalled`（忽略 `'-','+','.','_'` 全等）直接跳过，并用 `maybeInstalled`（`excludeDigits = true` 把 `'0'~'9'` 数字也抹平为空格对比字母骨架，例如 `geckolib-forge-1.20.1-4.4.2.jar` 与 `geckolib-forge-1.20.1-4.4.9.jar` 均归一为 `"geckolib forge jar"`）在确认弹窗中**默认取消勾选疑似已装前置**防撞车。
     * **但 Prism 存在跨平台失明短板**：其 `m_mods` 元数据比对锁死了 `i->provider == providerName`（`L158`）！若玩家先从 Modrinth 装了 `Cloth Config`，再从 CurseForge 装一个依赖 `Cloth Config` 的模组，因两者 `provider` 不同且在双平台发布的 JAR 文件名骨架可能不同，Prism 极易漏判导致重复安装同一模组的双平台包！

---

#### 3.3 MorphCraft 吸纳落位方案：`crates/core-modplatform` 跨平台 CAS + `mod_id` 统一依赖求解器与版权合规登记

1. **落位模块与四维一体防重装依赖求解器（`crates/core-modplatform/src/resolver.rs`）**：
   我们在吸纳 Prism“先占式集合防环 + 20 层深度熔断 + `1.20.1` NeoForge/Forge 边界 + Quilt/Fabric 核心前置双向互换回退 + CurseForge 多加载器省略 `modLoaderType` 本地过滤 + 光影 `.zip.txt` 配置自动跟随迁移”全部精华的基础上，利用 MorphCraft 的 **SQLite `cas_blobs` + `MCIM` 跨平台映射库** 彻底补齐 Prism 的跨平台失明短板：
   * 在判断某个前置依赖 `Dep` 是否已在当前实例安装时，按**四维优先级**依次短路判定：
     1. **同平台 Project ID 匹配**：`cas_blobs.upstream_source == dep.provider && cas_blobs.upstream_project_id == dep.project_id`；
     2. **MCIM / 双平台交叉 ID 映射匹配**：通过 `MCIM` 返回的 `{ curseforge_id <-> modrinth_id }` 双向绑定关系，精准识别“已从 Modrinth 装过该前置，无需再从 CurseForge 重装”；
     3. **包内真实 `mod_id` 匹配（降维打击！）**：所有入驻 `cas_blobs` 的本地手拖 `.jar` 在入库瞬间均已由 Rust 版 `mod_metadata_parser`（完整复刻 `neoforge.mods.toml` / `mods.toml` + `MANIFEST.MF` `${file.jarVersion}` 展开、`fabric.mod.json`、`quilt.mod.json`、`mcmod.info`、`litemod.json`）提取出权威 `mod_id`（及包内自带的 JiJ 嵌套 Jar-in-Jar 子模组 `mod_id` 清单！）；将待下前置解析出的目标 `mod_id` 与当前实例已启用模组的 `mod_id` 集合比对，彻底杜绝任何改名野生包或跨平台包的重复安装崩端！
     4. **无数字骨架名启发式兜底（`skeleton_name_match`）**：针对极少数不含标准描述文件的特殊核心库/加载器插件，保留去分隔符与数字骨架比对作为最后一道 `maybe_installed` 弹窗温和取消勾选护栏。
2. **协议合规与 `THIRD_PARTY_NOTICES.md` 登记清单**：
   * `libraries/murmur2/` 明确声明置于 **Public Domain（公有领域）**（Austin Appleby 原作及增量流式改造均放弃版权），我们在 `crates/core-storage/src/hash/murmur2.rs` 中用纯安全 Rust (`u32::from_le_bytes` 修复端序与对齐 UB) 原生实现单遍 `SHA-256 + SHA-1 + Murmur2` 复合流式哈希器。
   * `launcher/modplatform/*`、`launcher/minecraft/mod/*` 与 `launcher/ui/dialogs/BlockedModsDialog.*` 为 **`GPL-3.0-only`**（部分早期文件含 MultiMC `Apache-2.0` 声明）。MorphCraft 全程采用 Rust (`edition = "2024"`) 结合 SQLite CAS 与 `instance_override_baselines` 架构做**跨语言净室级原生重构实现**（不复制任何 C++/Qt 源码），保持主工程 `GPL-3.0-or-later` 兼容性，并在 `THIRD_PARTY_NOTICES.md` 中鸣谢登记 Prism Launcher Contributors (`Sefa Eyeoglu`, `flowln`, `Trial97`, `Rachel Powers`, `TheKodeToad`, `Jamie Mansfield`) 与 MultiMC Contributors 的架构参考贡献。

---

## Stage 3-C：极客级 Hooks 控制链、单实例多开 CLI 直连、彩色日志模型与 mclo.gs 隐私脱敏规范

### 0. 本切片核心源码拓扑

```text
PrismLauncher/
├── libraries/
│   ├── LocalPeer/                                      # 【单实例进程锁与本地 IPC 转发层 (BSD-3-Clause)】
│   │   ├── include/LocalPeer.h                         # ApplicationId 哈希命名空间与 LocalPeer 声明
│   │   └── src/
│   │       ├── LocalPeer.cpp                           # QLocalServer / QLocalSocket (Named Pipe / Unix Socket) + 4字节定长帧 + "ack" 同步确认
│   │       └── LockedFile_{win,unix}.cpp               # Windows 命名内核 Mutex (CreateMutexW) / Unix 文件锁防双进程并发写盘
│   └── launcher/org/prismlauncher/
│       ├── EntryPoint.java                             # JVM stdin 启动脚本接收器（决定 Wrapper 必须透传 stdin！）
│       └── utils/logging/Log.java                      # 进程内引导层 !![LEVEL]! 跨进程着色前缀协议
└── launcher/
    ├── main.cpp                                        # Windows 控制台流挂载 (WindowsConsoleGuard) 与启动返回码分派
    ├── Application.h/.cpp                              # CLI 参数矩阵解析、LocalPeer 抢锁转发、无主窗口引用计数生命周期 (m_openWindows + m_runningInstances)
    ├── ApplicationMessage.h/.cpp                       # 单实例 IPC JSON 指令帧 (activate / import / launch)
    ├── LaunchController.h/.cpp                         # 实例专属账号决议 (decideAccount)、令牌并发刷新复用、离线自动降级与崩溃开窗控制
    ├── Commandline.h/.cpp                              # 【防吞反斜杠核心】跨平台引号感知拆词器 splitArgs 与 $VAR / ${VAR} 状态机展开器
    ├── LoggedProcess.h/.cpp                            # QProcess 异步行缓冲解码封装与进程状态机
    ├── MessageLevel.h/.cpp                             # 11 级日志严重度枚举及 !![LEVEL]! / 启动器日志前缀剥离器
    ├── Usable.h                                        # 非阻塞引用计数锁基类 Usable 与 RAII UseLock
    ├── java/JavaUtils.cpp                              # CleanEnviroment() 危险环境变量清洗、AppImage 库隔离与 Linux IBus 剥离
    ├── launch/
    │   ├── LaunchStep.h/.cpp & LaunchTask.h/.cpp       # 顺序启动步进状态机、逆序 finalize() 清理链、双通道 XML 解析与实时会话脱敏
    │   ├── LogModel.h/.cpp                             # 固定容量环形日志缓冲区 (默认 100,000 行) 与溢出熔断模型
    │   └── steps/
    │       ├── LaunchCommand.h/.cpp                    # Pre-Load / Pre-Launch / Post-Launch 子进程执行器
    │       ├── LookupServerAddress.cpp                 # _minecraft._tcp.<host> DNS SRV 记录异步解析步
    │       └── QuitAfterGameStop.cpp                   # 游戏正常退出后自动关闭启动器步
    ├── logs/
    │   ├── LogParser.h/.cpp                            # Log4j2 XMLLayout 流式解析器与多格式/多行异常堆栈级别推断机 (guessLevel)
    │   └── AnonymizeLog.h/.cpp                         # 剪贴板与日志上传前置隐私脱敏正则清洗器
    ├── net/PasteUpload.h/.cpp                          # mclo.gs / 0x0.st / hastebin / paste.gg 四后端上传协议封装
    ├── minecraft/
    │   ├── MinecraftInstance.cpp                       # 环境变量注入 (getVariables / createLaunchEnvironment)、15 步启动流水线编排、会话脱敏词典
    │   ├── ShortcutUtils.h/.cpp & FileSystem.cpp       # 跨平台快捷方式生成 (.lnk COM IShellLink / .desktop AppImage&Flatpak / .app Bundle) 与删实例联动回收
    │   ├── auth/{AccountList,MinecraftAccount}.h/.cpp  # 账号持久化、后台 1h 定时刷新队列、20s 步进节流与游戏运行期禁刷令牌保护
    │   └── launch/
    │       ├── ClaimAccount.h/.cpp                     # 启动期挂载 UseLock 锁定活跃账号防止后台刷新踢线
    │       ├── LauncherPartLaunch.h/.cpp               # WrapperCommand 包装执行、stdin 脚本下发与 CloseAfterLaunch 监听
    │       └── MinecraftTarget.cpp                     # IPv4 / IPv6 ([::1]:port) 服务器地址与单人存档目标解析
    └── ui/
        ├── GuiUtil.cpp                                 # mclo.gs 25,000 行头尾保留截断器 (truncateLogForMclogs) 与剪贴板强制脱敏钩子
        ├── pages/instance/{LogPage,OtherLogsPage}.cpp  # 实时控制台染色代理 (LogFormatProxyModel) 与历史 .log / .log.gz 流式读取器
        └── widgets/LogView.cpp                         # 控制台视图滚动吸附与增量文本块插入器
```

---

### 1. 四段式 Hooks（`Pre-Load` / `Pre-Launch` / `Wrapper` / `Post-Exit`）执行引擎与跨平台安全拆词机制

#### 1.1 启动流水线时序、环境变量矩阵与“先拆词后展开 + 免 Shell 直调”防注入设计

* **上游源码定位**：
  * `launcher/BaseInstance.cpp:L145-L150, L178-L196` -> `OverrideCommands`, `getPreLoadCommand()`, `getPreLaunchCommand()`, `getWrapperCommand()`, `getPostExitCommand()`
  * `launcher/minecraft/MinecraftInstance.cpp:L663-L758, L1147-L1275` -> `MinecraftInstance::getVariables()`, `createEnvironment()`, `createLaunchEnvironment()`, `createLaunchTask()`
  * `launcher/java/JavaUtils.cpp:L78-L138` -> `CleanEnviroment()`
  * `launcher/Commandline.h:L31-L60` & `launcher/Commandline.cpp:L44-L164` -> `Commandline::splitArgs()`, `Commandline::expandVariables()`, `Commandline::process()`, `Commandline::quoteForSplitCommand()`
  * `tests/Commandline_test.cpp:L8-L35` -> `CommandlineTest::test_splitArgs_data()`

* **核心机制拆解**：
  1. **不止三段，实为四段式流水线时序（`MinecraftInstance.cpp:L1147-L1275`）**：
     细读 `createLaunchTask()` 可发现，Prism 在传统的三段式之外，还专门前置了一道 **`Pre-Load`（元数据加载前钩子）**：
     * **阶段 ① `Pre-Load` (`L1185-L1189`)**：在 `CreateGameFolders` 与 `LookupServerAddress` 之后、**`MinecraftLoadAndCheck`（读取 `mmc-pack.json` 与组件补丁）之前**运行！专为 `packwiz` 动态同步脚本或 `git pull` 整合包配置更新脚本设计——允许外部脚本先修改模组甚至改写组件补丁 JSON，再由启动器加载最新元数据。
     * **阶段 ② `Pre-Launch` (`L1231-L1235`)**：在 `AutoInstallJava` -> `CheckJava` -> `VerifyJavaInstall` -> `ClaimAccount` -> `Libraries/Assets` 在线补全 -> `ModMinecraftJar` -> `ScanModFolders` -> `EnsureAvailableMemory` 全部就绪后、`ExtractNatives` 与拉起 JVM 前一刻运行。
     * **阶段 ③ `Wrapper` (`LauncherPartLaunch.cpp:L134-L150`)**：在真正拉起游戏进程时，将 Java 可执行路径及其全部 JVM 参数作为尾部参数，交由外部包装器程序（如 Linux `gamemoderun`、`mangohud`、`optirun`、`prime-run`、`bwrap` 或 Windows 沙盒工具）直接 `exec` 包裹启动。
     * **阶段 ④ `Post-Exit` (`L1261-L1265`，日志阶段名标记为 `"Post-Launch"`)**：排在 `LauncherPartLaunch` 之后、`QuitAfterGameStop` 之前执行。
  2. **净室级基础环境清洗（`CleanEnviroment()`，`JavaUtils.cpp:L78-L138`）与注入变量全集（`MinecraftInstance.cpp:L663-L758`）**：
     在构造子进程环境前，`CleanEnviroment()` 首先遍历宿主 `systemEnvironment()` 做三道排雷清洗：
     * **彻底剔除 8 个全局污染 Java 变量**：`JAVA_ARGS`、`CLASSPATH`、`CONFIGPATH`、`JAVA_HOME`、`JRE_HOME`、`_JAVA_OPTIONS`、`JAVA_OPTIONS`、`JAVA_TOOL_OPTIONS`（防止玩家电脑里装过的破解工具、老旧开发环境残留 `-Xmx256M` 把游戏直接压崩！）；
     * **剥离启动器自身打包隔离路径**：凡存在 `LAUNCHER_<VAR>` 对照变量时，自动从 `LD_LIBRARY_PATH`、`LD_PRELOAD`、`QT_PLUGIN_PATH`、`QT_FONTPATH` 中精确减去启动器 AppImage/便携包注入的私有库目录，防止启动器自带的旧版 `libstdc++` / OpenSSL 污染外部 Hook 程序（如系统 `python`、`git`）或游戏进程；
     * **Linux 输入法防卡死剥离**：若 `XMODIFIERS` 含 `@im=ibus`，自动剥离该子串规避老版本 LWJGL 在 Linux IBus 框架下键盘锁死的顽疾。
     随后 `getVariables()` 与 `createLaunchEnvironment()` 同时向 **OS 进程环境变量字典** 与 **命令行模板展开字典** 注入以下键值：

     | 变量名 | 注入时机 | 值来源与格式细节 |
     | :--- | :--- | :--- |
     | `INST_NAME` | 全阶段 Hooks & 游戏 | `name()`（实例显示名称，可能含空格、中文引号、`&`、`|` 等任意字符） |
     | `INST_ID` | 全阶段 Hooks & 游戏 | `id()`（实例在 `instances/` 下的目录名） |
     | `INST_DIR` | 全阶段 Hooks & 游戏 | `QDir::toNativeSeparators(QDir(instanceRoot()).absolutePath())`（Windows 下自动转为 `\` 原生分隔符） |
     | `INST_MC_DIR` | 全阶段 Hooks & 游戏 | `QDir::toNativeSeparators(QDir(gameRoot()).absolutePath())`（指向实际 `minecraft` 或 `.minecraft` 目录） |
     | `INST_JAVA` | 全阶段 Hooks & 游戏 | `QDir::toNativeSeparators(QDir(JavaPath).absolutePath())` |
     | `INST_JAVA_ARGS` | 全阶段 Hooks & 游戏 | `javaArguments().join(' ')`（单空格拼接的 JVM 参数串） |
     | `NO_COLOR` | 全阶段 Hooks & 游戏 | 固定 `"1"`（遵循 `no-color.org` 规范，抑制外部 CLI 工具与现代加载器吐出 ANSI 转义序列弄脏日志解析器！） |
     | `DYLD_INSERT_LIBRARIES` | 仅 macOS（若存在 `STEAM_DYLD_INSERT_LIBRARIES`） | 透传 Steam Overlay 动态库以支持 macOS 下通过 Steam 添加非 Steam 游戏呼出社区覆盖层 |
     | 自定义 `Env` JSON | 全阶段 Hooks & 游戏 | 实例或全局设置中的用户自定义环境变量键值对（可覆盖上述默认项） |
     | `LD_PRELOAD` / `MANGOHUD` / `DRI_PRIME` / `__NV_*` / `GALLIUM_DRIVER=zink` | **仅 `createLaunchEnvironment()`** | Linux 下按需挂载 `libMangoHud_{dlsym,opengl,shim}.so`、通过系统 D-Bus `net.hadess.SwitcherooControl` 查询独显环境变量（失败回退 `DRI_PRIME=1` + NVIDIA Prime 四联变量），或启用 Mesa Zink Vulkan 转译层 |

  3. **核心安全玄机：它是环境变量传值还是字符串拼接？为何完美免疫空格分裂与 `& |` 命令注入？（`Commandline.cpp:L91-L152`）**
     Prism 采用了 **“OS 环境变量注入 + 先拆词（`splitArgs`）、后单参数内变量替换（`expandVariables`）+ 免 Shell `QProcess::start(program, args)` 直调”** 的双重安全架构：
     ```cpp
     QStringList process(const QString& cmd, const QProcessEnvironment& dict) {
         auto splited = splitArgs(cmd);          // 第 1 步：先对未展开的原始命令模板拆词！
         for (auto& arg : splited) {
             arg = expandVariables(arg, dict);   // 第 2 步：在每个已定界的独立 token 内部展开 $VAR / ${VAR}！
         }
         return splited;                         // 第 3 步：takeFirst() 取 program，其余作为 argv 数组直传 OS API！
     }
     ```
     * **防空格分裂与防命令注入原理**：假设玩家给实例起名为 `My Pack "1.20" & calc.exe`，并在 `Pre-launch` 中裸写了未加引号的 `python backup.py $INST_NAME $INST_MC_DIR`：
       1. 第 1 步 `splitArgs` 看到的是字面量 `"$INST_NAME"`（不含空格），拆出固定 4 个槽位：`["python", "backup.py", "$INST_NAME", "$INST_MC_DIR"]`；
       2. 第 2 步 `expandVariables` 在槽位 `argv[2]` 内部原地替换为 `My Pack "1.20" & calc.exe`——**因为拆词早已结束，即便玩家没写双引号，含空格的实例名或 `C:\Users\Alice Smith\...` 路径也绝不会裂变成多个参数**！
       3. 第 3 步 `m_process.start(program, args)` 底层直接调用 Unix `execve` 或 Windows `CreateProcessW`（由 Qt 按 Win32 `argv` 规则自动转义包裹双引号），**全程不经过 `/bin/sh -c` 或 `cmd.exe /c` 解析**，因此 `& calc.exe`、`| rm -rf`、`` `id` `` 全部沦为传给 `backup.py` 的纯普通字符串字面量，从架构根源上消灭了命令注入漏洞！（注：唯一的负作用已在 `CustomCommands.ui:L157` 警告：若在命令中写 `$INST_JAVA_ARGS`，整个参数串会挤在单个 `argv[i]` 槽位中而不会二次拆开）。
  4. **对比 Stage 1-C Modrinth `shlex` 吞 Windows 反斜杠 Bug：Prism `Commandline::splitArgs()` 是如何保住 Windows 路径的？（`Commandline.cpp:L45-L89`）**
     我们在 Stage 1-C 抓到 Modrinth 在 Windows 上先展开 `$INST_DIR` 再丢进 POSIX `shlex::split`，导致未加单引号的 `C:\Users\new\hook.exe` 中的 `\` 被当成通用转义符全部吞光。对比看 Prism 的手写状态机 `Commandline::splitArgs()`：
     * **引号外部（`inquotes.isNull()`，`L73-L84`）**：**根本不把 `\` 当作转义符**！只有空白字符触发分词、`"` 或 `'` 触发进入引号态，反斜杠 `\` 直接落入 `else { current += cchar; }` 原样保留！因此裸写 `C:\Users\new\test\run.exe` 零损通过。
     * **引号内部（`!inquotes.isNull()`，`L60-L71`）**：极其克制的**条件前瞻转义**！源码注释明确写道：
       ```cpp
       // a backslash only escapes the matching quote or another backslash, so Windows paths survive intact
       if (cchar == '\\' && i + 1 < args.length() && (args.at(i + 1) == inquotes || args.at(i + 1) == '\\')) {
           escape = true;
       }
       ```
       即在 `"C:\Users\test user\glfw3.dll"` 中，由于 `\U`、`\t`、`\g` 后面的字符既不是匹配的闭合引号 `"` 也不是 `\`，反斜杠一律原样保留（见单元测试 `tests/Commandline_test.cpp:L17-L27`）！同时允许用 `\"` 转义内嵌引号、用 `\\` 表示字面量反斜杠。

---

#### 1.2 `Pre-launch` 失败中断、`Wrapper` 包装约束与 `Post-exit` 崩溃跳过真相（含多处上游隐藏缺陷！）

* **上游源码定位**：
  * `launcher/launch/steps/LaunchCommand.cpp:L39-L106` -> `LaunchCommand::executeTask()`, `LaunchCommand::onState()`, `LaunchCommand::abort()`
  * `launcher/minecraft/launch/LauncherPartLaunch.cpp:L134-L202` -> `LauncherPartLaunch::executeTask()`, `LauncherPartLaunch::on_state()`
  * `launcher/launch/LaunchTask.cpp:L94-L127` -> `LaunchTask::onStepFinished()`, `LaunchTask::finalizeSteps()`

* **核心机制与魔鬼细节 / 隐藏防崩点（挖出 5 个极易踩坑的真相！）**：
  1. **`Pre-Load` / `Pre-Launch` 超时、非零退出码中断与 `stderr` 回显链路（`LaunchCommand.cpp:L43-L92`）**：
     * **无内置超时熔断，支持手动强杀**：`LaunchCommand` **没有设置任何自动超时定时器**（因为玩家可能在 `Pre-Load` 里挂载了耗时的云存档同步或大型构建脚本），但实现了 `canAbort() -> true` 与 `abort() -> m_process.kill()`，允许玩家随时在进度弹窗点击 Abort 强杀卡死的钩子进程。
     * **实时流回显与非零即停**：构造时将 `LoggedProcess::log` 直连至 `LaunchTask::onLogLines`，子进程的 `stdout`（`MessageLevel::StdOut`）与 `stderr`（`MessageLevel::StdErr`）实时刷入实例日志缓冲区。一旦子进程出现 `FailedToStart`（找不到程序/无执行权限）、`Crashed`、`Aborted` 或正常退出但 **`m_process.exitCode() != 0`**，`onState()` 立即打印 `MessageLevel::Fatal` 级别的 `"%1 command failed with code %2.\n\n"` 并触发 `emitFailed(error)`——`LaunchTask` 当场终止后续启动步骤，同时 `LaunchController::onFailed()`（`LaunchController.cpp:L476`）检测到 `ShowConsoleOnError == true` 自动弹出日志控制台窗口，让玩家一眼看到钩子脚本的 `stderr` 报错！
  2. **`Wrapper` 包装机制与极隐蔽的 **`stdin` 管道透传生死线**（`LauncherPartLaunch.cpp:L134-L157, L204-L229`）**：
     * **参数拼装与前置可执行探测**：`LauncherPartLaunch` 对 `WrapperCommand` 拆词替换后弹出首项 `wrapperCommand`，先调 `QStandardPaths::findExecutable(wrapperCommand)` 校验程序是否存在（不存在立即报 `The wrapper command "%1" couldn't be found.` 阻断启动，避免落入 `QProcess` 模糊报错），随后执行 `args.prepend(javaPath)`，最终调用 `m_process.start(wrapperCommand, wrapperArgs + args)`，拼装形态等价于：
       `<wrapper_bin> [wrapper_args...] <java_bin> [jvm_args...] -Djava.library.path=<natives> -cp <NewLaunch.jar;libs...;minecraft.jar> org.prismlauncher.EntryPoint`
     * **Linux 原生 GameMode C API 免 Wrapper 直连优化（`L151-L157`）**：在 Linux 下若开启了 `EnableFeralGamemode`，Prism 并不傻傻拼装 `gamemoderun` 字符串包装器，而是在 JVM 启动拿到 `pid` 后直接通过 C 客户端库调用 `gamemode_request_start_for(static_cast<pid_t>(pid))`，避免多层 Wrapper 嵌套干扰进程树管理！
     * **【魔鬼防崩点 1】`Wrapper` 必须原样透传 `stdin` 给子 JVM！**：因为 Prism 为隐藏进程命令行里的 `--accessToken`，在 `m_process` 进入 `Running` 态时通过 **`m_process.write(m_launchScript.toUtf8())` 及 `"launch\n"` 向包装器进程的标准输入（`stdin`）喂入启动脚本**（`L206, L221`）！如果玩家配置的自定义 Windows/Linux 包装脚本在拉起子进程 Java 时重定向或关闭了 `stdin`（例如某批处理包装器没透传句柄），`org.prismlauncher.EntryPoint` 会永远卡在 `BufferedReader.readLine()` 等待 `launch` 指令，表现为主界面进度条永远卡死不弹窗！
  3. **【重磅源码真相】游戏崩溃或被强杀时，Prism 的 `Post-exit` **根本不会执行**，且 **`INST_EXITCODE` 至今是未修复的 `FIXME`**！（`LauncherPartLaunch.cpp:L170-L201` & `LaunchTask.cpp:L103-L115`）**：
     * 核查 `LauncherPartLaunch::on_state()`：当游戏异常崩溃（`LoggedProcess::Crashed`）、被用户点击 Kill 强杀（`LoggedProcess::Aborted`）或退出码非零（`if (exitCode != 0) { emitFailed("Game crashed."); return; }`）时，`LauncherPartLaunch` 全部调用了 **`emitFailed("Game crashed.")`**！
     * 再看 `LaunchTask::onStepFinished()`：由于 `Post-Launch` (`getPostExitCommand()`) 被当作普通的正向顺序 `LaunchStep` 排在 `LauncherPartLaunch` 后面（而非挂载在逆序清理钩子 `LaunchStep::finalize()` 中），一旦 `LauncherPartLaunch` `wasSuccessful() == false`，状态机直接跳入 `finalizeSteps(false, ...)` 宣告整个 `LaunchTask` 失败退出——**导致游戏一旦崩溃或被强杀，玩家配置的 `Post-exit` 清理脚本（如关闭本地配套联机代理、卸载虚拟盘、恢复屏幕分辨率/电源计划）被彻底跳过，造成后台残留泄漏**！（顺带一提：排在最后的 `QuitAfterGameStop` 也会因失败被跳过，这一点反而是合理的——游戏崩了不能把启动器也关了，否则玩家看不到崩溃报告）。
     * 更劲爆的是看 `LauncherPartLaunch.cpp:L196-L198` 的原味注释：
       ```cpp
       // FIXME: make this work again
       //  m_postlaunchprocess.processEnvironment().insert("INST_EXITCODE", QString(exitCode));
       //  run post-exit
       ```
       当年 MultiMC 将内置的 `m_postlaunchprocess` 重构拆分为独立 `LaunchCommand` Step 时，把注入 `INST_EXITCODE` 的代码注释掉了再也没补回来！因此当前 Prism 的 `Post-exit` 根本拿不到游戏的退出码环境变量！
  4. **【上游隐藏缺陷 2】Windows 目录路径末尾反斜杠吞闭合引号陷阱（`Commandline.cpp:L63`）**：
     在 `splitArgs` 引号内分支中，由于 `\` 遇到匹配引号 `"` 会触发 `escape = true`，如果 Windows 用户手写了带末尾反斜杠的引号路径 `"D:\Games\MC\" --flag`，末尾的 `\"` 会被解析成字面量 `"`，导致闭合引号被吞掉、把后面的 `--flag` 错误吞入同一个路径参数中！
  5. **【上游隐藏缺陷 3 & 4】`LaunchCommand` 构造期过早快照环境变量导致 `$INST_JAVA` 滞后 & UI 文档工作目录描述失实**：
     * `LaunchCommand` 在构造函数（`LaunchCommand.cpp:L43`，即流水线尚未开始的 `createLaunchTask` 时刻）就调用了 `m_process.setProcessEnvironment(instance->createEnvironment())`；如果在后续 `AutoInstallJava` 步骤中自动下载并更新了实例的 `JavaPath`，`Pre-Launch` 与 `Post-Exit` 命令行参数里的 `$INST_JAVA`（在 `executeTask` 时动态读取）是最新的，但子进程继承的 OS 环境变量 `INST_JAVA` 却还是启动前的空值或旧值！
     * `CustomCommands.ui:L157` 界面提示写着 `"All will be run in the launcher's working folder"`，但实际上 `MinecraftInstance.cpp:L1187, L1233, L1263` 对三个 Hook 全部显式调用了 `step->setWorkingDirectory(gameRoot())`（实例 `.minecraft` 目录）！

---

#### 1.3 MorphCraft 吸纳落位方案：`crates/core-launcher/src/hooks.rs` 四段式零注入防崩执行器

1. **数据库 Schema 补强建议（反向补充 `SPECIFICATION.md` 第 4.3 节 `instances` 表，汇入 `00_SYNTHESIS_PLAN.md`）**：
   * 在现有 `pre_launch_hook`、`wrapper_command`、`post_exit_hook` 基础上：
     * 建议新增 **`pre_load_hook TEXT`**（元数据组装前钩子，满足极客同步脚本需求）；
     * 建议新增 **`post_exit_policy TEXT NOT NULL DEFAULT 'always'`**（枚举 `'always'` [默认无论正常退出、崩溃还是被强杀均保证在 `Drop`/清理阶段执行，彻底修复 Prism 崩溃漏清理痛点！] | `'on_success_only'` [仅 `exit_code == 0` 执行]）；
     * 建议新增 **`hook_timeout_sec INTEGER`**（`NULL` 或 `0` 表示不限时可手动 `CancellationToken` 强杀，非零则支持 `tokio::time::timeout` 防无人值守挂死）。
2. **跨平台安全拆词与展开引擎设计（`crates/core-launcher/src/hooks.rs`，Phase 5）**：
   * **严格保留“先拆词、后在独立 Token 内展开变量、最后直传 `tokio::process::Command`（禁用 Shell）”铁律**！
   * **改良版跨平台拆词器 `split_hook_command(raw: &str) -> Result<Vec<String>, HookParseError>`**：
     * 继承 Prism `Commandline::splitArgs` 的核心精髓：**引号外单反斜杠 `\` 绝不转义**；双引号/单引号内仅当 `\` 紧跟 `\\` 或闭合引号时才视作转义；
     * **修复末尾反斜杠吞引号痛点 + 未闭合引号显式报错**：若检测到整个命令存在未闭合引号（往往源于用户手写了 `"D:\Path\"`），直接返回精确列号语法错误提示而非静默吞并后续参数；同时在变量展开器 `expand_vars_in_token` 中**原生同时兼容 `$VAR`、`${VAR}` 以及 Windows 玩家习惯的 `%VAR%` 三种语法**！
     * **Windows `.bat` / `.cmd` 与无黑框特判**：在 Windows 上每次**在 `execute` 执行当刻**动态生成最新 `CleanEnvironment`（确保拿到 `AutoInstallJava` 落定后的真实 `INST_JAVA`），统一附加 `CREATE_NO_WINDOW (0x08000000)`；若首个可执行文件解析后扩展名为 `.bat` / `.cmd`，使用 Rust 标准库 1.77+ `CVE-2024-24576` 安全转义的 `Command::new(&bat_path).args(&expanded_args)`（严禁拼接原始字符串进 `cmd /c`）。
     * **真正补全 `$INST_EXIT_CODE` 与 `$INST_EXIT_REASON`**：在游戏进程结束后，无论 `exit_code == 0`、非零崩溃还是用户手动点击终止，均向 `Post-exit` 钩子的环境变量字典与模板字典准确注入 `INST_EXIT_CODE`（如 `"0"`、`"-1073741819"`、`"-1"`）与 `INST_EXIT_REASON`（`"normal"` | `"crashed"` | `"killed"`）！

---

### 2. 实例专属账号绑定、运行期令牌防踢锁（`ClaimAccount`）、单实例 `LocalPeer` IPC 与 CLI 静默直连

#### 2.1 实例专属账号决议、并发刷新复用与双开正版防踢锁（`ClaimAccount` / `UseLock`）

* **上游源码定位**：
  * `launcher/minecraft/MinecraftInstance.cpp:L261-L262` & `launcher/ui/widgets/MinecraftSettingsWidget.cpp:L495-L508` -> `UseAccountForInstance`, `InstanceAccountId`
  * `launcher/LaunchController.cpp:L80-L203, L283-L373` -> `LaunchController::decideAccount()`, `decideLaunchMode()`, `login()`, `reauthenticateAccount()`
  * `launcher/Usable.h:L15-L48` -> `class Usable`, `class UseLock`
  * `launcher/minecraft/launch/ClaimAccount.h/.cpp` -> `class ClaimAccount`
  * `launcher/minecraft/auth/MinecraftAccount.cpp:L129-L141, L206-L280` -> `MinecraftAccount::refresh()`, `shouldRefresh()`, `incrementUses()`, `decrementUses()`
  * `launcher/minecraft/auth/AccountList.cpp:L570-L669` -> `AccountList::fillQueue()`, `requestRefresh()`, `tryNext()`

* **核心机制拆解**：
  1. **专属账号 vs 全局默认账号的四级降级决议链（`LaunchController::decideAccount()`，`L80-L127`）**：
     ```mermaid
     flowchart TD
         A["启动触发 LaunchController::decideAccount()"] --> B{"CLI --profile 或右键 'Launch As'<br/>已显式传入 m_accountToUse?"}
         B -- 是 --> Z["直接采用显式指定账号"]
         B -- 否 --> C{"实例 InstanceAccountId 非空<br/>且在 AccountList 中按 profileId 查到?"}
         C -- 是 --> D["采用该实例绑定的专属账号"]
         C -- "否 (未绑定 或 绑定的账号已被删除!)" --> E["静默回退至全局默认账号 accounts->defaultAccount()"]
         E --> F{"全局存在至少一个拥有正版授权的账号?<br/>anyAccountIsValid()"}
         F -- 否 --> G["弹窗提示无正版账号，引导跳转全局账号管理页"]
         F -- 是 --> H{"m_accountToUse 仍为空?<br/>(玩家取消了全局默认勾选)"}
         H -- 是 --> I["弹出 ProfileSelectDialog 让玩家现场选号<br/>(带 '设为全局默认' 复选框)"]
         H -- 否 --> Z
     ```
     * **账号被删兜底**：当实例绑定的专属账号在全局账号管理中被玩家删除后，`findAccountByProfileId(instanceAccountId)` 返回 `-1`，状态机不会报错崩端，而是**平滑回退至全局默认账号**（若连全局默认账号也未勾选，则弹窗请玩家现场选一个账号）。
     * **离线账号正版资格校验（`decideLaunchMode()`，`L139-L154`）**：Prism 有正版验证反盗版门禁——即使当前实例绑定了**离线账号（`AccountType::Offline`）**，启动器仍会去后台检索 `AccountList` 中是否至少登录过一个 `ownsMinecraft() == true` 的微软正版账号作为资格背书（否则强制降级为 `--demo` 试玩模式）。*（注：MorphCraft 面向国内全生态环境，依 `SPECIFICATION.md` Phase 1 规范直接原生支持离线账号、Yggdrasil 外置登录与微软正版账号三权平等直接启动，不设正版连坐锁）。*
  2. **Token 过期 / 网络断连 / 刷新失败的四态分流（`decideLaunchMode()`，`L159-L202`）**：
     * **并发刷新单飞去重（Single-Flight Refresh）**：`MinecraftAccount::refresh()`（`MinecraftAccount.cpp:L129-L132`）首行判断 `if (m_currentTask) return m_currentTask;`！若此时后台 1 小时定时队列（`AccountList::tryNext()`，每刷完一个账号间隔 `20s` 防微软 API `429` 限流，`AccountList.cpp:L662-L669`）或另一个正在启动的实例**已经在刷新同一个账号**，`LaunchController` 绝不重复发起第二次 OAuth2 请求（**极其关键：微软 OAuth2 Refresh Token 轮换机制下，并发双刷极易触发令牌重放风控或竞争覆写死锁！**），而是直接用 `ProgressDialog::execWithTask(task.get())` 订阅等待同一个正在飞行的 `AuthFlow` 任务！
     * **断网自动无感转离线启动**：若刷新遇到网络不可达或认证服务器 `5xx` 宕机（`AccountState::Offline` / `STATE_OFFLINE`，区分于凭据失效的硬错误），启动器保留账号缓存不清空，自动将本次启动模式降级为 `LaunchMode::Offline`，弹出预填了该正版玩家名的 `ChooseOfflineNameDialog` 确认后直接离线进单人/离线服！
     * **硬失效原地重登恢复**：若遇到 Refresh Token 彻底过期（`Expired`）、Client ID 变更（`Disabled`）或报错（`Errored`），弹出 `reauthenticateAccount()` 唤起 `MSALoginDialog` 原地重新授权替换旧账号，并返回 `LaunchDecision::Undecided` 循环重试无缝继续刚才的启动任务！
  3. **重磅揭秘：玩家同时双开两个绑定同一正版账号的实例时，`ClaimAccount` 到底锁了什么？（`ClaimAccount.cpp:L7-L26`, `MinecraftAccount.cpp:L206-L220`）**
     * 很多开发者只看类名 `ClaimAccount` 与 `UseLock`，误以为它是“禁止同一正版账号双开实例的互斥锁”。**逐行核查 `Usable.h:L15-L47` 真相完全相反**：
       `UseLock` 内部只是一个**非阻塞的原子引用计数器（`std::size_t m_useCount`）**！玩家同时双开两个绑定同一正版账号的实例时，**绝不会被拦截**（`m_useCount` 变为 `2`，账号列表显示 `"Steve (in use)"`），完美满足模组开发者双开客户端测材质/局域网联机的刚需。
     * **那 `ClaimAccount` 真正拯救的致命崩溃/踢线痛点是什么？** 看 `MinecraftAccount::shouldRefresh()`（`MinecraftAccount.cpp:L208-L216`）的黄金注释：
       ```cpp
       /*
        * Never refresh accounts that are being used by the game, it breaks the game session.
        */
       if (isInUse()) {
           return false;
       }
       ```
       **真相大白**：当实例 A 已经拿着当前 `access_token` 进入正版游戏后，如果启动器后台的每小时自动刷新定时器触发了，或者玩家此时又点开了绑定同一账号的实例 B 触发了启动前刷新——向 Mojang/Microsoft 重新申请新 `access_token` 的操作可能会导致旧会话异常或内存态撕裂！有了 `ClaimAccount` 在实例 A 运行全程持有的 `UseLock`（直至 `LaunchTask::finalizeSteps` 逆序调用 `ClaimAccount::finalize()` 才释放，哪怕游戏崩溃也 100% 保证析构归零！），`isInUse()` 为 `true`，**后台定时刷新与实例 B 的启动检查都会立即跳过刷新，让实例 B 直接复用内存中尚在 24 小时有效期内的同一枚 `access_token`**（且默认在空闲期提前 `12 小时` 预刷新，`now.secsTo(expiresTimestamp) < 12 * 3600`，确保进入游戏前令牌留有充足余量）！

* **魔鬼细节 / 隐藏防崩点（抓出上游 2 处细节隐患）**：
  1. **`ClaimAccount` 按可变昵称 `profileName` 查号隐患（`ClaimAccount.cpp:L11`）**：`ClaimAccount` 构造时写了 `accounts->getAccountByProfileName(session->player_name)` 而非按唯一 `internalId` 或 `profileId` UUID 查找；若列表里恰好有一个同名离线账号排在正版账号前面，就会锁错对象！MorphCraft 必须严格按 `account_id` 主键加锁。
  2. **`decideAccount()` 漏检 `UseAccountForInstance` 布尔开关（`LaunchController.cpp:L88-L94`）**：它直接读取 `InstanceAccountId` 字符串而未先判断 `UseAccountForInstance` 是否为 `true`（仅靠 UI 取消勾选时顺手清空字符串兜底）。在 MorphCraft 数据库 `instances.bound_account_id` 中直接以单列 `NULL` / 外键 `ON DELETE SET NULL` 表达，彻底消除双字段状态不一致！

---

#### 2.2 CLI 参数全矩阵、单实例 `LocalPeer` IPC 抢锁唤醒与无主窗口（Headless）生命周期管理

* **上游源码定位**：
  * `launcher/Application.cpp:L333-L398, L468-L518, L1381-L1525, L1560-L1669, L1762-L1768`
  * `launcher/ApplicationMessage.h/.cpp`
  * `libraries/LocalPeer/src/LocalPeer.cpp:L101-L225` & `LockedFile_win.cpp:L50-L197`
  * `launcher/minecraft/ShortcutUtils.cpp:L51-L248`, `launcher/FileSystem.cpp:L223-L268, L1109-L1272`, `launcher/DesktopServices.cpp:L94-L115`
  * `launcher/launch/steps/LookupServerAddress.cpp:L20-L92` & `launcher/minecraft/launch/MinecraftTarget.cpp:L19-L65`

* **核心机制拆解**：
  1. **CLI 命令行参数完整矩阵（`Application.cpp:L340-L398`）**：

     | CLI 参数 | 约束与组合校验 | 底层解析与跨版本行为细节 |
     | :--- | :--- | :--- |
     | `-d, --dir <directory>` | 全局独立生效 | 最高优先级覆盖数据根目录（高于环境变量 `PRISMLAUNCHER_DATA_DIR` 与便携模式 `UserData`/`portable.txt`） |
     | `-l, --launch <instance>` | 核心动作触发器 | 调用 `InstanceList::getInstanceById()`（`InstanceList.cpp:L648-L659`）：**同时兼容匹配实例文件夹名 `id()` 与不可变 `uuid()`**！ |
     | `-s, --server <address>` | **必须搭配 `--launch`**（否则 `stderr` 报错退出码 `1`） | 经 `MinecraftTarget::parse` 解析（原生支持 IPv6 `[::1]:25565` 方括号语法）；若端口为默认 `25565`，启动流水线自动插入 `LookupServerAddress` 步查询 **`_minecraft._tcp.<host>` DNS `SRV` 记录**（查询失败不阻断启动，回退原域名交由游戏自处理）；最终按组件 `+traits` 自动分流：**1.20+ (`23w14a`) 注入 `--quickPlayMultiplayer <host>:<port>`，1.19 及更早版本注入 `--server <host> --port <port>`**（远古 Applet 版写入 stdin 脚本 `serverAddress` / `serverPort`）！ |
     | `-w, --world <world>` | **必须搭配 `--launch`** | 在具备 `feature:is_quick_play_singleplayer` (1.20+) 的版本上注入 `--quickPlaySingleplayer <world>` 直进单人存档 |
     | `-a, --profile <profile>` | **必须搭配 `--launch`** | 按玩家名 `getAccountByProfileName` 强制覆盖本次启动使用的账号（找不到该账号则直接中止启动） |
     | `-o, --offline <name>` | **必须搭配 `--launch`** | 强制以 `LaunchMode::Offline` 及指定离线昵称免弹窗静默启动 |
     | `--show-window` | 常与 `--launch` 联用 | 默认 `--launch` 为无主窗口静默拉起；加上 `--show-window` 则在拉起游戏的同时打开启动器主窗口 |
     | `--show <instance>` | 独立生效 | 直接打开指定实例的独立配置/控制台窗口 `InstanceWindow` |
     | `-I, --import <url>` / `[URL...]` | 选项或位置参数 | 导入本地整合包路径、在线直链或系统自定义协议 `prismlauncher://` / `curseforge://` / `modrinth://` |
     | `--alive` | CI / 冒烟测试探针 | 启动就绪后在数据目录写入 `live.check` 文件记录 `appID` |

  2. **防双进程抢数据锁：`LocalPeer` 单实例检测与 IPC 指令转发协议（`Application.cpp:L468-L518`, `LocalPeer.cpp:L101-L225`）**：
     ```mermaid
     sequenceDiagram
         participant CLI as 新唤起的 CLI 进程 (Client)
         participant Lock as OS 内核锁 (%TEMP%/pl<hash>-lockfile)
         participant Pipe as QLocalServer (Named Pipe / Unix Socket)
         participant Host as 已在后台运行的主进程 (Host)

         Note over CLI: 1. 必须在打开日志文件/加载配置与数据库【之前】初始化 LocalPeer！
         CLI->>Lock: 尝试非阻塞获取 WriteLock (Win32 CreateMutexW / Unix flock)
         alt 抢锁成功 (当前无运行实例)
             CLI->>Pipe: server->listen("pl<sha1前12位>") (Unix 遇残留 EADDRINUSE 自动 unlink 重绑)
             Note over CLI: 晋升为 Host 主进程，轮转日志并执行 performMainStartupAction()
         else 抢锁失败 (已有同数据目录主进程在运行 -> isClient() == true)
             CLI->>Pipe: connectToServer() (最多重试 2 次，间隔 250ms，防主进程刚启动尚未 listen 竞态)
             CLI->>Host: 发送 [4字节大端长度 + ApplicationMessage JSON {"command":"launch","args":{...}}]
             Host-->>CLI: 读取完整帧后同步回写 3 字节 "ack" 并 waitForBytesWritten(1000ms)
             CLI->>CLI: 收到 "ack"，不碰任何日志文件/数据库，直接 m_status = Succeeded (exit 0)!
             Host->>Host: messageReceived() 解析 JSON -> 在同一进程内并发拉起第 2 个游戏实例！
         end
     ```
     * **为什么必须在初始化 Logger 之前执行 `LocalPeer` 拦截？（`Application.cpp:L470`）**：
       因为启动器启动时会轮转重命名 `PrismLauncher-0.log -> 1.log` 并以 `Truncate` 模式打开日志文件（在 MorphCraft 中还会连接 `db.sqlite` 并执行自动 Migration 写事务）。在日志与数据层初始化**之前**完成单实例抢锁，确保短命的 CLI 转发客户端进程**零磁盘写入、零文件锁争用**，收到 `"ack"` 后毫秒级干净退出！
  3. **无主窗口（Headless CLI）模式下的双计数器优雅生命周期（`Application.cpp:L334, L1381-L1417, L1617-L1669, L1762-L1768`）**：
     * 构造函数首行即执行 `Application::setQuitOnLastWindowClosed(false)`，彻底接管 Qt 默认的“关完窗口就退出进程”逻辑，改由两个正交计数器共同裁决退出条件：
       ```cpp
       bool Application::shouldExitNow() const {
           return m_runningInstances == 0 && m_openWindows == 0;
       }
       ```
     * **静默守护与异常自愈弹窗闭环**：当后台没有主进程、玩家直接双击桌面快捷方式（`--launch <uuid>`，不带 `--show-window`）时：
       1. 新进程晋升为 Host，`performMainStartupAction()` 调用 `launch()` 将 `m_runningInstances` 置为 `1`，而**不创建 `MainWindow`**（`m_openWindows == 0`）；
       2. 启动器在后台零窗口静默守护 JVM 进程（持续统计 `totalTimePlayed` 游戏时长、捕获日志流以备崩溃分析、等待游戏结束后触发 `Post-exit`）；
       3. **若游戏正常退出**：`controllerFinished()` 将 `m_runningInstances` 减为 `0`，检测到 `shouldExitNow() == true`（`0 == 0 && 0 == 0`），自动调用 `exit(0)` 功成身退，不留后台僵尸进程！
       4. **若游戏发生崩溃且 `ShowConsoleOnError == true`**：`LaunchController::onFailed()` 自动调用 `showInstanceWindow(instance, "console")` 弹出红色报错日志窗——此时 `m_openWindows` 变为 `1`！紧接着 `controllerFinished()` 把 `m_runningInstances` 减为 `0` 时，因为 `m_openWindows == 1`，**进程不会退出**，稳稳把崩溃控制台留在屏幕上供玩家查看或上传 `mclo.gs`，直到玩家手动关掉该日志窗触发 `on_windowClose()`（`m_openWindows -> 0`）才最终退出进程！
     * 此外还支持 **`CloseAfterLaunch`**（`LauncherPartLaunch.cpp:L51-L63`）：监听游戏日志流一旦匹配正则 `.*Setting user.+`（代表游戏主类已顺利拉起），立即调用 `APPLICATION->closeAllWindows()` 隐藏所有启动器窗口释放内存，待游戏退出时（`L178-L180`）再自动调用 `showMainWindow()` 唤回启动器！
  4. **三平台桌面/开始菜单快捷方式生成与删实例联动清扫（`ShortcutUtils.cpp:L51-L248`, `FileSystem.cpp:L1109-L1270`）**：
     * 快捷方式参数统一绑定不可变 **`--launch <instance_uuid>`**（玩家后续随意重命名实例或改目录名，桌面快捷方式依然 100% 有效！），并支持附加 `--server <addr>` / `--world <save>` / `--profile <account>`（直接生成“一键进某服务器”或“一键进某单人档”的专属桌面图标！）。
     * **Windows (`.lnk`)**：将实例图标导出为实例目录下的 `64x64` `icon.ico`，校验目标路径、图标路径与 `.lnk` 路径均 `< MAX_PATH (260)`，通过 Win32 COM `CoCreateInstance(CLSID_ShellLink)` -> `IShellLinkW` (`SetPath`, `SetArguments`, `SetWorkingDirectory`, `SetIconLocation`) -> `IPersistFile::Save` 生成原生快捷方式。
     * **Linux / BSD (`.desktop`)**：导出 `64x64` `icon.png`，按 FreeDesktop 规范转义 `Exec=` 中的 `\`, `$`, `"`, `` ` ``, `%` (`-> %%`) 并赋予 `+x` 可执行权限；**专门针对 AppImage 与 Flatpak 做了沙箱穿透适配**：
       * 若检测到当前二进制路径前缀为 `/tmp/.mount_`（AppImage 每次运行随机挂载的临时 FUSE 目录），自动读取 `$APPIMAGE` 环境变量替换真实 `.AppImage` 宿主机路径，防止重启电脑后临时挂载点消失导致快捷方式彻底失效（`ShortcutUtils.cpp:L98-L107`）！
       * 若检测到 `/.flatpak-info`（Flatpak 沙箱），自动将命令改写为 `flatpak run org.prismlauncher.PrismLauncher --launch <uuid>`（`L125-L128`）！
     * **macOS (`.app` 包装包)**：拦截 `/private/var/`（macOS Gatekeeper App Translocation 随机隔离沙箱目录，禁止在此状态下建死链），在目标位置生成完整的 `<Name>.app/Contents/{Info.plist, Resources/Icon.icns (1024x1024), MacOS/Run.command (#!/bin/bash)}` 原生应用包！
     * **快捷方式全生命周期追踪（`BaseInstance.cpp:L443-L505`, `InstanceList.cpp:L397, L488`）**：每次生成的快捷方式路径都会记入实例配置的 `shortcuts` JSON 数组中；**当玩家在启动器内删除该实例时，启动器自动遍历列表将桌面上关联的快捷方式一并移入回收站/物理删除**，绝不在玩家桌面上留下一堆失效白图标！

* **魔鬼细节 / 隐藏防崩点（抓出 3 个极难察觉的跨平台与上游坑！）**：
  1. **【Windows 奇葩坑】Qt 保存 `.ico` 会莫名篡改当前进程主窗口图标（`ShortcutUtils.cpp:L136-L150`）**：
     源码注释吐槽 `// part of fix for weird bug involving the window icon being replaced`——在 Windows 上调用 `QPixmap::save(&iconFile, "ICO")` 时会触发底层图标句柄副作用把启动器自己的任务栏图标顶掉，因此必须在写 `.ico` 前备份 `appIcon` 并在写完后重新 `setWindowIcon`（MorphCraft 在 Rust 后端用纯 Rust `image` crate 直接编码写入 `.ico` 文件，天然不碰 GUI 窗口句柄，彻底免疫此坑）。
  2. **【上游重大隐患 1】`ApplicationId::fromPathAndVersion` 把版本号混入单实例锁 Key（`Application.cpp:L472` & `LocalPeer.cpp:L101-L107`）**：
     Prism 计算单实例 Socket 名时拼入了版本号 `sha1(dataPath + "-" + version)`！这意味着如果后台正挂着旧版 `v9.1` 跑游戏，用户下载并双击了新版便携包 `v9.2` 指向同一个数据目录，**两个进程算出的锁名不同，新旧两个启动器会同时在同一个数据目录上并发运行**！在 MorphCraft 的 SQLite `db.sqlite` 架构下，单实例互斥标识**必须且只能对规范化后的 `canonical_data_dir` 计算哈希（严禁混入版本号）**！
  3. **【上游隐患 2 & 3】`isClient()` 分支漏转发 `--show <instance>`，以及 Windows `quoteArgs` 末尾反斜杠与双引号转义缺陷**：
     * `Application.cpp:L480-L512` 在 `m_peerInstance->isClient()` 分支中只判断了 `m_instanceIdToLaunch` 和 `m_urlsToImport`，**彻底忘了转发 `m_instanceIdToShowWindowOf` (`--show`)**——导致启动器已打开时执行 `prismlauncher --show MyPack` 只会激活主窗口而不会打开 `MyPack` 窗口！
     * `FileSystem.cpp:L223-L238` 的 `quoteArgs` 仅做了简单的 `arg.replace("\"", "\\\"")`，如果某个参数如 `--world` 名字末尾恰好带 `\`（虽少见但自定义路径如 `--dir "D:\MC\"` 极常见），拼进 `IShellLink::SetArguments` 后被 Windows `CommandLineToArgvW` 解析时同样会因 `\"` 吞掉闭合引号！

---

#### 2.3 MorphCraft 吸纳落位方案：`core-auth` 运行期会话护盾 + `src-tauri` 单实例/CLI Headless 编排

1. **`crates/core-auth/src/session_guard.rs`：单飞刷新锁 + 活跃游戏防踢引用计数护盾（Phase 1 & Phase 5）**：
   * 在数据库 `instances.bound_account_id` 外键设置 `REFERENCES accounts(id) ON DELETE SET NULL`——当绑定账号被删除时，SQLite 自动原子将其置为 `NULL`（无缝回退跟随全局默认账号）。
   * 内存中维护 `AccountRuntimeRegistry`：
     ```rust
     pub struct AccountRuntimeState {
         /// 单飞刷新互斥锁：同一账号并发启动多个实例时，仅首个协程发起网络刷新，其余协程直接 await 共享结果，严防微软 Refresh Token 轮换重放失效！
         pub refresh_mutex: tokio::sync::Mutex<()>,
         /// 活跃游戏进程持有计数（复刻并强化 Prism Usable / ClaimAccount）
         pub active_game_leases: AtomicUsize,
     }
     ```
     * 当 `active_game_leases.load(Ordering::Acquire) > 0` 时，后台定时预刷新任务（提前 12h 续期，多账号间插入 `5s~20s` 平滑抖动防限流）与新双开实例均**禁止刷新仍在有效期内（距硬过期 `> 5 min`）的令牌**，直接共享当前有效 `AccessToken`，并在 `ProcessGuard` 的 `Drop` 实现中无条件 `fetch_sub(1)` 确保游戏崩溃也绝不死锁泄漏！
2. **`src-tauri` 单实例 IPC、Headless 静默守护与快捷方式生命周期闭环（Phase 0 & Phase 5）**：
   * **基于数据目录作用域的单实例转发**：接入 Tauri v2 官方 `tauri-plugin-single-instance`（或针对多便携目录隔离需求，使用以 `blake3(canonical_data_dir)` 命名的本地 IPC Socket / Windows Named Pipe，**绝不混入版本号**），在连接 `db.sqlite` 与初始化 `tracing-appender` 滚动日志**之前**完成抢锁；若已有主进程存活，将完整 CLI 参数结构体 `CliInvocation { launch, server, world, profile, offline, show, show_window, import_urls }` 序列化转发给主进程并毫秒级 `exit(0)`（补齐 Prism 漏掉的 `--show` 转发！）。
   * **Tauri v2 无主窗口（Headless）生命周期**：在 `tauri::Builder::build()` 的 `app.run(|app_handle, event| { ... })` 中：
     * 若由 `--launch <id_or_uuid>` 启动且未传 `--show-window`，不创建主 WebView 窗口（**零 WebView2 内存开销静默拉起游戏！**），在 `RunEvent::ExitRequested { api, .. }` 中检查 `active_instances_count > 0 || open_windows_count > 0` 时调用 `api.prevent_exit()`；
     * 游戏正常退出且无打开窗口时自动退出进程；**游戏异常退出（`exit_code != 0`）时按需动态创建轻量崩溃诊断/日志窗口**，直至用户执行「一键修复重启」或关闭窗口后再优雅退出！
   * **跨平台快捷方式与联动清扫**：Windows 使用 `windows-rs` 原生调用 `IShellLinkW` + `IPersistFile`（配合标准 `CommandLineToArgvW` 逆向转义器正确倍增闭合引号前的末尾反斜杠 `\`！），Linux 自动识别 `$APPIMAGE` / Flatpak，macOS 生成 `.app` Bundle；并在 `instances` 表新增 `registered_shortcuts_json TEXT` 记录快捷方式路径，删实例时自动移入系统回收站（`trash` crate）。

---

### 3. 实时彩色日志多格式解析机、环形缓冲区防爆策略与 `mclo.gs` 隐私脱敏上传引擎

#### 3.1 兼顾 Log4j2 XML 流、多代文本格式与多行异常堆栈跟随染色的双通道解析状态机

* **上游源码定位**：
  * `launcher/launch/LaunchTask.h:L122-L129` & `LaunchTask.cpp:L189-L282` -> `m_stdoutParser`, `m_stderrParser`, `getLogModel()`, `parseXmlLogs()`, `onLogLine()`
  * `launcher/logs/LogParser.h:L29-L75` & `LogParser.cpp:L26-L372` -> `isPotentialLog4JStart()`, `LogParser::parseNext()`, `parseLog4J()`, `LogParser::guessLevel()`
  * `launcher/MessageLevel.h/.cpp` & `libraries/launcher/org/prismlauncher/utils/logging/Log.java:L74-L101` -> `MessageLevel::takeFromLine()` (`!![LEVEL]!`)
  * `launcher/launch/LogModel.h/.cpp`, `launcher/ui/pages/instance/{LogPage,OtherLogsPage}.cpp`, `launcher/ui/themes/ITheme.cpp:L72-L99`

* **核心机制拆解**：
  1. **`stdout` / `stderr` 双独立解析器实例与三层级别判定流水线（`LaunchTask.cpp:L204-L263`）**：
     现代 Minecraft（1.7+）默认通过 Log4j2 `XMLLayout` 向 `stdout` 输出 `<log4j:Event ...>` XML 块，但与此同时：JVM 自身输出、`NewLaunch.jar` 引导代理层、`System.out.println` / `System.err.println` 野生 Mod 打印以及未捕获的原生崩溃堆栈仍以**纯文本**混杂在同一条 `stdout` / `stderr` 流中！Prism 通过 `m_stdoutParser` 与 `m_stderrParser` 两个独立状态机实时混合分拣：
     * **第一层：Log4j2 XML 事件流提取（`LogParser::parseNext()` & `parseLog4J()`，`LogParser.cpp:L109-L335`）**：
       * 基于 `QXmlStreamReader`（禁用命名空间处理 `setNamespaceProcessing(false)` 以容忍未声明 `xmlns:log4j` 前缀的裸事件片段！）做元素深度计数（`depth` 归零代表凑齐完整 `</log4j:Event>`）；
       * 提取属性 `logger`、`timestamp`（毫秒级 Epoch 转本地 `HH:mm:ss`）、`level`（映射 `MessageLevel`）、`thread` 及子节点 `<log4j:Message><![CDATA[...]]></log4j:Message>`，统一格式化为标准行：`[HH:mm:ss] [thread/LEVEL] [logger]: message`，直接赋予精准的 `entry.level`！
       * 若当前行只是半截未闭合的 `<log4j:Event`，暂存入 `m_partialData` 返回 `Partial` 等待下一行拼接；若整行并非 XML 或 `<log4j:Event` 前面夹杂了野生前缀文本（如 `"stray output <log4j:Event..."`），先把前缀切出作为 `PlainText` 吐出，绝不丢字！
     * **第二层：引导代理层 `!![LEVEL]!` 显式带内标记剥离（`MessageLevel::takeFromLine()`，`MessageLevel.cpp:L23-L32` & `Log.java:L87-L94`）**：
       Prism 的 Java 引导层 `NewLaunch.jar` 不依赖任何第三方日志库，而是通过 `Log.java` 在输出的每一行（含多行消息的每个 `\n` 后）自动加上 `!![LAUNCHER]!`、`!![ERROR]!`、`!![FATAL]!` 前缀；C++ 端收到 `PlainText` 后调 `takeFromLine(msg)` 原地剥离 `!![...]` 前缀并直接还原精确颜色级别！
     * **第三层：纯文本多格式嗅探与**多行 Java 异常堆栈跟随染色算法**（`LogParser::guessLevel(line, previous)`，`LogParser.cpp:L337-L372`）**：
       当 `takeFromLine` 返回 `Unknown` 时，进入 `guessLevel(line, model->previousLevel())` 按严格优先级自上而下匹配：
       1. **现代 / Forge 标准文本头正则**：`^\[[^\]]+\] \[[^/]+/(?<level>[^\]]+)\]` —— 同时通杀原版 `[21:16:07] [Server thread/WARN]: ...` 与现代 Forge 带毫秒日期及 Logger 名的 `[25Jul2026 14:10:58.723] [main/ERROR] [net.minecraftforge.../LOADING]: ...`（见 `tests/XmlLogs_test.cpp:L39-L49`）！
       2. **远古 Forge / `java.util.logging` 标签匹配**：含 `[INFO]` / `[CONFIG]` / `[FINE]` / `[FINER]` / `[FINEST]` -> `Info`；含 `[SEVERE]` / `[STDERR]` -> `Error`；含 `[WARNING]` -> `Warning`；含 `[DEBUG]` -> `Debug`。
       3. **Java 异常起始行特征强制标红**：行内包含 `"Exception: "` 或 `"Throwable: "`，或行首为 `"Caused by: "` / `"Exception in thread"` -> **强制判定为 `MessageLevel::Error`（红色）**！
       4. **致命覆写告警**：行内包含 `"overwriting existing"` -> `MessageLevel::Fatal`（黑底红字高危警示，常见于 Mixin/ASM 恶性冲突）。
       5. **【多行堆栈持续染红的点睛之笔（`L368-L369`）】**：
          ```cpp
          if (line.startsWith("\t") || line.startsWith(" "))
              return previous;
          ```
          Java 标准 `Throwable.printStackTrace()` 输出的所有堆栈帧（`\tat net.minecraft...`、`\t... 13 more` 以及缩进的 `Suppressed: `）**全部以制表符 `\t` 或空格 `' '` 开头**！因为异常首行已被上一条规则（或上一条 `[ERROR]` 日志行）染成 `MessageLevel::Error`，紧随其后的每一行缩进堆栈帧都会命中 `startsWith("\t") || startsWith(" ")` **一路向下接力继承 `previous`（即 `Error` 或 `Fatal`）**，直到下一条不缩进的正常日志出现为止——这正是多行异常堆栈能整块保持鲜红高亮而不退化成普通白色文本的全部秘密！
  2. **主题自适应对比度配色表（`ITheme.cpp:L72-L99`）与内存环形缓冲区防爆策略（`LogModel.cpp:L3-L60`, `Application.cpp:L691-L697`）**：
     * **配色语义**：`Launcher` -> 紫色（`purple`）、`Debug` -> 绿色（`green`）、`Warning` -> 橙色（`orange`）、`Error` -> 红色（`red`）、`Fatal` -> **黑底红字**（`bg = black, fg = red`），其余 `Info`/`StdOut` 跟随主题默认前景色，并通过 `Rainbow::luma` 自动为深色主题混入 50% 提亮防刺眼。
     * **环形缓冲区上限与双模溢出防爆**：
       * 默认行数上限 `ConsoleMaxLines = 100,000` 行，使用固定大小 `QList<entry>` + `(m_firstLine + i) % m_maxLines` 模运算构建环形队列。
       * 默认开启 **`ConsoleOverflowStop = true`（溢出硬熔断）**：当某个劣化 Mod 每帧疯狂刷报错达到第 `99,999` 行时，`LogModel::append()` 在最后一行塞入 `MessageLevel::Fatal` 警告：*"Stopped watching the game log because the log length surpassed 100000 lines. You may have to fix your mods because the game is still logging to files and likely wasting harddrive space at an alarming rate!"*，随后彻底停止向 UI 模型追加新行，保护启动器内存与 CPU 不被刷爆；若用户关闭 `ConsoleOverflowStop`，则退化为淘汰最老首行的滑动环形缓冲区。
       * 在 `OtherLogsPage.cpp:L293` 查看磁盘历史 `.log` / `.log.gz`（流式分块解压读取）时，额外设有一道 **`12 MiB` 文件体积硬上限**，超出直接提示使用专业大文件编辑器打开，防止一次性撑爆内存。

* **魔鬼细节 / 隐藏防崩点（我们在 Prism 日志引擎中连续抓出的 5 个重磅真机 Bug / 精妙防呆！）**：
  1. **【精妙防呆】颜文字 `>w<` 与 `<log4j:eventually` 吞行死锁修复（`isPotentialLog4JStart`，`LogParser.cpp:L92-L107` & `tests/XmlLogs_test.cpp:L170-L185`）**：
     早期版本只要在行末看到 `<` 或 `<log` 前缀，就误以为是跨行拆分了 `<log4j:Event` 标签而把整行扣留在 `m_partialData` 里等待下一行——结果玩家在游戏聊天框发一句颜文字 **`happy >w<`** 或代码打印泛型 **`List<log>`**、单词 **`<log4j:eventually`**，该行日志就会被吞掉卡死直到下一条日志到来甚至报 XML 解析错误（Issue `#5825`）！`isPotentialLog4JStart()` 利用“Log4j2 `XMLLayout` 绝不会把 `<log4j:Event` 起始标签名本身拆成两行”的不变量，严格断言切片必须完整包含 `"<log4j:event"` 12 个字符，且第 13 个字符只能是**行尾、空白符、`>` 或 `/`**，彻底根治了 `<` 误伤！
  2. **【上游致命 Bug 1 — 跨语言重构切勿照搬！】`LogParser::parseLog4J()` 彻底漏解 `<log4j:Throwable>`，导致 XML 模式下所有 Java 异常堆栈人间蒸发！（`LogParser.cpp:L238-L275`）**：
     翻阅上游自己的真实测试集 `tests/testdata/TestLogs/TerraFirmaGreg-Modern-forge.xml.log:L2089-L2117` 可见，当 Mod 调用 `LOGGER.error("Couldn't parse...", exception)` 时，Log4j2 将摘要写入 `<log4j:Message>`，而把完整的 `JsonParseException` 及数十行 `\tat ...` 堆栈写在兄弟节点 **`<log4j:Throwable><![CDATA[...]]></log4j:Throwable>`** 中！
     然而 2025 年重写的 `LogParser::parseLog4J()` 在 `foundStart` 闭包里**只判断了 `log4j:Message`，对 `log4j:Throwable` 完全当作无操作跳过**！甚至在 `XmlLogs_test.cpp:L138-L143` 中，同一份启动日志纯文本版有 `945` 行，XML 版解析出来只剩 `869` 行——**整整 76 行最关键的崩溃异常堆栈被静默吃掉了**！MorphCraft 的 Rust XML 解析器必须同时提取 `<log4j:Throwable>` 并按父事件 `level` 逐行染色输出！
  3. **【上游隐藏 Bug 2】`LogModel::previousLevel()` 漏写环形回绕取模导致堆栈染色失效（`LogModel.cpp:L169-L175`）**：
     `previousLevel()` 写成了 `return m_content[m_numLines - 1].level;` 而非 `m_content[(m_firstLine + m_numLines - 1) % m_maxLines].level;`！一旦在循环滑动模式下日志超过 `m_maxLines` 发生回绕（`m_firstLine > 0`），`m_numLines - 1` 读到的是几万行之前的陈旧槽位，多行堆栈跟随染红瞬间失灵！
  4. **【上游隐藏 Bug 3】`LoggedProcess` 的 `stdout` 与 `stderr` 共用同一个 `m_leftover_line` 残行缓冲导致跨流串行（`LoggedProcess.h:L84` & `LoggedProcess.cpp:L59-L83`）**：
     `m_out_decoder` 和 `m_err_decoder` 虽然分开了，但未遇到 `\n` 的半截行残片 `m_leftover_line` 竟然只有一个共享成员变量！当 `stdout` 吐出半截 `<log4j:Event` 尚未换行、`stderr` 恰好插进来打印一行报错时，`on_stdErr()` 会把 `stdout` 的半截 XML 头强行拼到 `stderr` 文本头上并清空缓冲，导致两条流双双损坏！
  5. **【上游隐藏 Bug 4】`LogView::rowsRemoved` 是空 `TODO` 桩函数（`LogView.cpp:L170-L176`）**：
     这解释了为什么 Prism 被迫默认开启 `ConsoleOverflowStop = true`：因为一旦关掉溢出停止，底层 `LogModel` 虽然会环形淘汰旧行并发射 `rowsRemoved` 信号，但 UI 层的 `LogView`（基于 `QPlainTextEdit`）在 `rowsRemoved` 里只写了 `// TODO: some day... maybe`，UI 富文本文档里的 DOM/TextBlock 只增不减，挂机刷屏照样撑爆内存！

---

#### 3.2 双阶段日志隐私脱敏（Censor & Anonymize）全规则提取与 `mclo.gs` 头尾截断防 `413` 策略

* **上游源码定位**：
  * `launcher/minecraft/MinecraftInstance.cpp:L1034-L1054, L1266-L1268` & `launcher/launch/LaunchTask.cpp:L139-L147` -> `createCensorFilterFromSession()`, `LaunchTask::censorPrivateInfo()`
  * `launcher/logs/AnonymizeLog.h/.cpp` -> `anonymizeRules`, `anonymizeLog(QString& log)`
  * `launcher/ui/GuiUtil.cpp:L61-L178` -> `g_MaxMclogsLines`, `truncateLogForMclogs()`, `GuiUtil::uploadPaste()`, `GuiUtil::setClipboardText()`
  * `launcher/net/PasteUpload.h/.cpp` -> `PasteUpload::Type::make()`

* **核心机制拆解（逐条提取 Prism 全部 `3 + 7 = 10` 条脱敏规则及上传截断参数）**：
  Prism 将日志隐私脱敏分为**“运行期实时精确令牌擦除”**与**“出站期（复制剪贴板 / 上传 Paste）静态正则擦除”**两道关卡：

  1. **第一关：运行期会话凭据字面量擦除（`createCensorFilterFromSession`，实时作用于进入 `LogModel` 的每一行及打印的 JVM 参数）**：
     | 序号 | 匹配键来源（非空且非占位符时生效） | 替换掩码 | 针对场景 |
     | :--- | :--- | :--- | :--- |
     | **S1** | `session.session`（当 `!= "-"`，形如 `token:<access_token>:<uuid>`） | `<SESSION ID>` | 远古版启动参数与老 Mod 打印的完整会话串 |
     | **S2** | `session.access_token`（当 `!= "0"`，微软/Mojang JWT 令牌） | `<ACCESS TOKEN>` | 防止 `--accessToken` 或调试 Mod 泄露实时登录凭证被盗号 |
     | **S3** | `session.uuid`（玩家无横杠 Profile UUID） | `<PROFILE ID>` | 擦除实时控制台中的账号唯一 UUID |

  2. **第二关：出站期静态正则脱敏（`AnonymizeLog.cpp:L46-L61`，同时拦截 `PasteUpload::Type::make()` 上传与 `GuiUtil::setClipboardText()` 点 Copy 按钮复制！）**：
     | 序号 | 上游源码正则字面量（均带 `CaseInsensitiveOption`） | 替换目标字符串 | 目标隐私项与源码细节批注 |
     | :--- | :--- | :--- | :--- |
     | **R1** | `C:\\Users\\([^\\]+)\\` | `C:\Users\********\` | Windows 标准反斜杠用户主目录名 |
     | **R2** | `C:\/Users\/([^\/]+)\/` | `C:/Users/********/` | Windows 正斜杠（Java URI / Log4j 常见路径输出格式）用户主目录名 |
     | **R3** | `(?<!\\w)\/home\/[^\/]+\/` | `/home/********/` | Linux `/home/<user>/` 主目录（**注：上游源码写成 `"(?<!\\\\w)..."` 存在双重转义笔误，见下方防崩点！**） |
     | **R4** | `(?<!\\w)\/Users\/[^\/]+\/` | `/Users/********/` | macOS `/Users/<user>/` 主目录（同上存在 `\\\\w` 笔误） |
     | **R5** | `\(Session ID is [^\)]+\)` | `(Session ID is <SESSION_TOKEN>)` | 兜底擦除磁盘历史 `latest.log` 中经典的 `Setting user: xxx (Session ID is token:...)`（磁盘文件无运行期 `m_censorFilter`！） |
     | **R6** | `new refresh token: "[^"]+"` | `new refresh token: "<TOKEN>"` | 擦除上传启动器自身日志（`PrismLauncher-0.log`）时可能包含的 OAuth 刷新令牌调试记录 |
     | **R7** | `"device_code" :  "[^"]+"` | `"device_code" :  "<DEVICE_CODE>"` | 擦除启动器微软设备码登录流程的 JSON 响应字段 |

  3. **`mclo.gs`（及四后端 Paste 服务）上传协议与 `25,000` 行“保头保尾去中间”截断机制（`PasteUpload.cpp:L61-L237` & `GuiUtil.cpp:L61-L143`）**：
     * **默认上传端点与报文格式**：默认选中 `PasteUpload::Type::Mclogs`（其余备选为 `0x0.st` Multipart 表单、`https://hst.sh/documents` 纯文本、`https://api.paste.gg/v1/pastes` JSON 100天有效期）：
       * 请求：`POST https://api.mclo.gs/1/log`，请求头 `Content-Type: application/x-www-form-urlencoded`，请求体为 URL 编码表单 `content=<anonymized_log>`；
       * 响应解析：校验 JSON `{"success": true, "url": "https://mclo.gs/XXXXXXX"}`（若 `success == false` 提取 `obj["error"]` 弹窗报错），上传成功后自动调用 `setClipboardText(*pasteLink)` 写入系统剪贴板。
     * **为什么必须客户端前置头尾截断？（`GuiUtil.cpp:L61-L82, L121-L143`）**：
       `mclo.gs` 服务端硬限制单份日志最多保留 **`25,000` 行**（且单次请求原始体积上限 `10 MiB`）。如果直接把一份 80,000 行的刷屏崩溃日志原样发上去，要不因体积超限被网关直接返回 **HTTP `413 Payload Too Large`** 拒收，要不被 `mclo.gs` 服务端简单粗暴地只留前 25,000 行——**把日志最末尾真正有用的 `Crash Report` 和致命异常堆栈全部咔嚓截断丢弃**！
       因此 Prism 在检测到 `data.count("\n") > 25000` 时弹窗询问用户，执行 `truncateLogForMclogs` **头+尾双保留策略**：
       * **头部保留前 `10,000` 行**（`g_InitialMclogsLines = 10000`）：完整保留启动初期的 JVM 参数、操作系统/显卡驱动信息、完整 Mod 列表与 Mixin 注入日志；
       * **中间插入 25 行醒目分割横幅**：`"----- Middle portion omitted to fit mclo.gs size limits ----"`；
       * **尾部保留最后 `14,900` 行**（`g_FinalMclogsLines = 14900`，代码 `lines.mid(lines.size() - g_FinalMclogsLines - 1)` 实取 `14,901` 行，合计 `10000 + 25 + 14901 = 24,926 <= 25,000` 行）：100% 保住崩溃前夕的现场上下文与最终堆栈！

* **魔鬼细节 / 隐藏防崩点（Prism 脱敏与上传留下的 5 个真实隐私盲区与 `413` 漏洞！）**：
  1. **【上游正则笔误】`AnonymizeLog.cpp:L51, L53` 双重转义 `"(?<!\\\\w)"` Bug**：在 C++ 普通字符串字面量中，`"\\\\w"` 编译后传给正则引擎的是 `\\w`（匹配字面量反斜杠 `\` 加字母 `w`），而非作者本意想写的“前面不是单词字符 `(?<!\w)`”！导致若日志中出现 `file:///Users/alice/` 虽能碰巧命中（因为 `/` 不是 `\w`），但负向后行断言完全偏离了设计语义。
  2. **【中国 Windows 玩家高频漏脱敏盲区】死锁 `C:` 盘符、漏掉 JSON 双反斜杠 `C:\\Users\\`、Win32 `8.3` 短路径与 URL 编码中文名**：
     * 大量国内玩家将系统用户目录迁移在 `D:\Users\张三\`，Prism 硬编码 `C:\Users\` 直接漏穿！
     * 当 Crash Report 或 Mod 配置 JSON 打印转义路径 `"D:\\Users\\张三\\AppData\\..."`、Java `URI.toString()` 打印 Percent 编码路径 `file:/C:/Users/%E5%BC%A0%E4%B8%89/...`、或启动器为兼容老 Java 转换了 Win32 `8.3` 短路径（如 `C:\Users\ZHANGS~1\`）时，Prism 的 `R1/R2` 规则会出现漏网或只截断一半！
  3. **【凭据与网络隐私漏网盲区】漏掉 `--accessToken` 命令行对、Yggdrasil `authlib-injector` 令牌、代理账密与公网 IP / 主机名**：
     * 当玩家上传**历史磁盘崩溃报告（`crash-reports/*.txt` 或 `hs_err_pid*.log`）**时，内存中并没有当年那次启动的 `AuthSession`（第一关 `S1~S3` 不生效）！而 `hs_err_pid*.log` 的 `jvm_args` / `java_command` 段若记录了非 stdin 启动器留下的 `--accessToken <jwt>`、`-Dauthlibinjector.side=...`、HTTP/SOCKS5 代理认证串 `socks5://user:password@127.0.0.1:7890`、系统 `COMPUTERNAME` 主机名或联机好友直连公网 IP（如 `Connecting to 221.218.xx.xx, 25565` / `/[240e:xx:...]:25565`），Prism 的 7 条静态正则会**原封不动明文上传至公网 `mclo.gs`**！
  4. **【超长单行触发 HTTP `413` 拒收漏洞】`truncateLogForMclogs` 只算行数不算字节数（`GuiUtil.cpp:L66`）**：
     如果某个网络数据包报错 Mod 在 2,000 行日志里吐出了一行 `12 MiB` 的巨型 NBT/JSON Dump，行数 `2,000 < 25,000` 绕过截断，紧接着 `QUrlQuery` 将特殊字符 Percent-Encode 膨胀至 `20+ MiB`，直接撞上 `api.mclo.gs` 的 `10 MiB` 请求体硬上限触发 HTTP `413` 上传失败！
  5. **`mclo.gs` 新版 API v1 原生 `insights` 利用机会**：`mclo.gs` 服务端本身也是开源的 Minecraft 日志分析服务，除了 `/1/log` 返回链接外，我们本地 `Actionable Crash Fixer` 先做离线毫秒级诊断修复，仅当玩家主动点击「脱敏上传分享排障链接」且二次确认预览后才出站上传，严守隐私最小化原则。

---

#### 3.3 MorphCraft 吸纳落位方案：`crates/core-launcher/src/log_engine/` 多行染色状态机与全维度脱敏引擎

1. **落位模块与前后端职责切分（`crates/core-launcher/src/log_engine/{parser.rs, ring_buffer.rs, redactor.rs, uploader.rs}`，Phase 5）**：
   * **后端 Rust 双独立管道 + `VecDeque` 真·环形缓冲 + 20Hz 批量 IPC 推送**：
     * 吸取 Stage 1-C 与本切片 `LoggedProcess` 教训：**`stdout` 与 `stderr` 各自独占独立的 `64 KiB` 有界字节行缓冲（`UTF-8` 优先、`GB18030` 无损回退）与独立的 `StreamLogParser` 状态机**，绝不共用残行缓冲区！
     * 内存中使用 `VecDeque<LogLine>`（默认容量 `100_000` 行，分配单调递增 `seq_id: u64`），支持极客切换 `OverflowPolicy::SlidingWindow`（真正淘汰首行释放内存，前端 React 19 + `@tanstack/react-virtual` 同步按 `seq_id` 窗口裁剪数组，彻底消灭 Prism `LogView::rowsRemoved` 空实现的内存泄漏！）与 `OverflowPolicy::StopAtLimit`（刷屏熔断保护磁盘提醒）。
     * 日志流向前端推送同样复用 `task_bus` 同款 **`50ms` (20Hz) 批量聚合通道**（每 50ms 将新增的 `Vec<LogLine>` 一次性打包推送），即使 Mod 瞬间狂刷 5 万行也不会阻塞 WebView IPC！

2. **修复 `<log4j:Throwable>` 吞堆栈与回绕失灵的 Rust 多行染色状态机设计（`parser.rs`）**：
   ```rust
   #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
   #[repr(u8)]
   pub enum LogLevel {
       Trace,
       Debug,
       Info,
       Launcher,
       Warn,
       Error,
       Fatal,
       Unknown,
   }

   #[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
   pub struct LogLine {
       pub seq_id: u64,
       pub level: LogLevel,
       pub text: String, // 已过实时脱敏器的单行文本
   }

   /// 单流（stdout 或 stderr 各自独立持有一份）混合 XML + 多行堆栈状态机
   pub struct StreamLogParser {
       xml_partial_buf: String,
       last_emitted_level: LogLevel, // 直接存在解析器状态内，彻底免疫环形缓冲区回绕下标计算错误！
       default_stream_level: LogLevel,
   }
   ```
   * **核心解析与多行堆栈染色流转规则**：
     1. **精确 `<log4j:Event` 前缀门禁**：复刻 `isPotentialLog4JStart` 12 字符完整标签名 + 边界符（行尾/空白/`>`/`/`）校验，100% 免疫 `>w<` 颜文字与泛型 `<T>` 吞行；同时给 `xml_partial_buf` 施加 **`256 KiB` 累积上限保护**（若畸形 XML 迟迟不闭合，超限自动降级按纯文本冲刷吐出，防内存无限膨胀）。
     2. **完整提取 `<log4j:Message>` + `<log4j:Throwable>`（修复 Prism 上游重大漏栈 Bug！）**：使用 Rust 高性能零拷贝 `quick-xml::Reader`（关闭命名空间强校验）提取事件头 `[HH:mm:ss] [thread/LEVEL] [logger]: message` 作为首行（级别 `entry.level`），**紧接着若存在 `<log4j:Throwable>` 子节点，将其内部异常堆栈按 `\n` 逐行拆开，每一行全部直接赋予父事件的 `entry.level`（如 `LogLevel::Error` / `Fatal`）输出**，并同步更新 `self.last_emitted_level = entry.level`！
     3. **纯文本多代格式与多行异常接力染色 `classify_plain_line(line: &str, prev: LogLevel) -> LogLevel`**：
        * 剥离自定义带内前缀 `!![LEVEL]!`（若后续使用微型 Java 辅助代理）；
        * 匹配现代 Log4j / Forge / Fabric 头 `^\[[^\]]+\]\s*\[[^/\]]+/(TRACE|DEBUG|INFO|WARN|WARNING|ERROR|FATAL|CRITICAL)\]`；
        * 匹配远古 Forge / JUL 标签 `[SEVERE]` / `[STDERR]` -> `Error`、`[WARNING]` -> `Warn`、`[INFO]` / `[FINE*]` / `[CONFIG]` -> `Info`；
        * 匹配异常头：`line.starts_with("Exception in thread")`、`line.starts_with("Caused by: ")`、`line.starts_with("Suppressed: ")` 或含 `"Exception: "` / `"Error: "`（排除普通调试词误报） / `"Throwable: "` -> **`LogLevel::Error`**；含 `"overwriting existing"` 或 `"# A fatal error has been detected by the Java Runtime Environment"` -> **`LogLevel::Fatal`**；
        * **缩进堆栈帧接力继承**：凡 `line.starts_with('\t') || line.starts_with("  ") || line.trim_start().starts_with("at ") || line.trim_start().starts_with("... ")` 的堆栈延续行，直接返回 **`if matches!(prev, LogLevel::Error | LogLevel::Fatal | LogLevel::Warn) { prev } else { LogLevel::Error }`**——确保哪怕异常首行没有标准 `Exception:` 字样（如无消息体的裸 `java.lang.NullPointerException` 单类名行！注意 Prism 的 `line.contains("Exception: ")` 带了冒号空格，**遇到无 message 的裸 `java.lang.NullPointerException` 首行竟然会漏判成白色 `Unknown`**！我们补充匹配 `^[a-zA-Z0-9_$.]+(?:Exception|Error|Throwable)$` 彻底补死这最后一处盲区！），整段堆栈也能从头到尾完整染红！

3. **MorphCraft 全维度隐私脱敏规则总表（`redactor.rs` —— 严格落实 `SPECIFICATION.md` 第 6.2 节安全红线）**：
   所有复制日志、导出诊断包或上传 `mclo.gs` 的文本，均依次经过 **Layer 1（动态环境精确字面量替换，按长度降序匹配防子串撕裂）** 与 **Layer 2（预编译 `RegexSet` / `LazyLock<Vec<(Regex, &'static str)>>` 静态模式擦除）**：

   | 层级与规则 ID | 匹配模式 / 数据源 | 替换掩码 | 相比 Prism 的增强防漏点 |
   | :--- | :--- | :--- | :--- |
   | **L1-DynSession** | 当前及本周期活跃过的所有 `AuthSession`：`session_id` -> `access_token` -> `refresh_token` -> `yggdrasil_token`（按字符串长度**降序**排列优先替换最长串） | `<SESSION_ID>` / `<ACCESS_TOKEN>` | 修复 Prism `QMap` 字典序导致子串先被替换撕裂外层串的问题 |
   | **L1-DynPaths** | 运行期真实读取 `USERPROFILE` / `HOME` 路径及其 **4 种编码变体**：<br>① 原生反斜杠 `D:\Users\张三`<br>② 正斜杠 `D:/Users/张三`<br>③ JSON 双反斜杠 `D:\\Users\\张三`<br>④ Win32 `GetShortPathNameW` `8.3` 短路径 `D:\Users\ZHANGS~1` 及 URL Percent 编码 `%E5%BC%A0%E4%B8%89` | `<USER_HOME>` | **降维打击**：哪怕用户目录在 `E:\CustomHome\中文名` 或被转成 `8.3` 短路径 / URL / JSON 转义，100% 精准抹除零漏网！ |
   | **L1-DynHost** | 系统真实主机名 `COMPUTERNAME` / `HOSTNAME`（长度 `>= 3` 且不等于常见词如 `main`/`user`/`arch` 时生效）及当前系统登录用户名 `USERNAME`（仅在路径/环境变量上下文替换） | `<HOSTNAME>` / `<OS_USER>` | 防止 `hs_err_pid` 与启动器系统信息段暴露带真实姓名的电脑主机名（如 `ZHANGSAN-PC`） |
   | **L2-WinHome** | `(?i)[A-Za-z]:(?:\\\\|\\|/)+Users(?:\\\\|\\|/)+([^\\/:*?"<>|\r\n]+)(?:\\\\|\\|/)` | `$drive:\Users\********\` | 突破 Prism 硬编码 `C:` 限制，通杀 `C:`~`Z:` 任意盘符及单/双反斜杠、正斜杠混合路径 |
   | **L2-UnixHome** | `(?i)(?:^|[^A-Za-z0-9_])(/(?:home|Users)/[^/\s"']+/)` | `$prefix/********/` | 使用标准 Rust `regex` 线性时间无回溯捕获组替代 Prism 写错的 `(?<!\\\\w)` |
   | **L2-CliTokens** | `(?i)(--accessToken(?:\s+|=)|Session ID is\s+|new refresh token:\s*"|"device_code"\s*:\s*"|"access_token"\s*:\s*"|"refresh_token"\s*:\s*"|Authorization:\s*Bearer\s+)([^\s"',)\]]+)` | `${1}<REDACTED_TOKEN>` | 一网打尽历史 Crash Report / `hs_err_pid` 里的 `--accessToken`、OAuth JSON、Bearer 头与会话 ID |
   | **L2-Yggdrasil** | `(?i)(-javaagent:[^\s]*authlib-injector\.jar=)([^\s"]+)`（仅对 URL 内含凭据参数脱敏，保留皮肤站域名便于排障）及 `-Dauthlibinjector\.[^\s=]*token[^\s=]*=([^\s]+)` | 保留皮肤站根域名，抹除私密 Token 参数 | 兼容国内 LittleSkin 等外置登录排障需求的同时防止外置令牌泄露 |
   | **L2-ProxyAuth** | `(?i)((?:https?|socks4a?|socks5h?)://)([^/\s:@]+:[^/\s@]+)@` | `${1}<PROXY_AUTH>@` | 擦除国内玩家配置代理环境变量或报错 URL 中内嵌的 `user:pass@` 代理账号密码 |
   | **L2-EndpointIP** | 匹配联机上下文中的非回环 IPv4（校验四段 `0..=255`，**显式豁免 `127.0.0.1`、`0.0.0.0`、`localhost` 以免破坏本地端口排障，且要求带 `:port`、`/` 前缀或 `Connecting to` 上下文，绝不误伤 `1.20.1.4` 等四段式 Mod 版本号！**）及方括号 IPv6 `\[[0-9a-fA-F:]{3,}\](?::\d+)?` | `<REDACTED_IP>[:port]` | 保护玩家与好友 P2P / 私服公网 IP 免遭公开 Paste 扫描攻击，同时零误伤模组版本号 |

4. **`mclo.gs` 双重阈值（行数 + 字节数）安全上传器（`uploader.rs`）**：
   * 上传前默认在 UI 提供「脱敏预览抽屉」（高亮展示已被擦除的隐私项数量），玩家一键确认后发起异步请求：
   * **双重头尾截断防 `413`**：
     1. **单行超长截断**：任何单行超过 `32 KiB` 的异常巨型 NBT/Base64 Dump 行，保留前 `16 KiB` + `... [line truncated by MorphCraft, original XXX bytes]`，防止单行撑爆体积；
     2. **总行数 `25,000` 行截断**：超过 `25,000` 行时保留**头部 `10,000` 行 + 截断说明横幅 + 尾部 `14,900` 行**；
     3. **总 UTF-8 字节数 `8 MiB` 二次兜底**：截断行数后若总字节数仍超过 `8 MiB`（预留 URL 编码膨胀余量以严格控制在 `api.mclo.gs` `10 MiB` 限制内），按 `40% 头部 + 60% 尾部` 按行边界二次收缩，确保 **100% 永不触发 HTTP `413` 拒收且 100% 保留末尾致命崩溃堆栈**！

5. **协议合规与 `THIRD_PARTY_NOTICES.md` 登记清单**：
   * `libraries/LocalPeer/` 采用 **`BSD-3-Clause`**（`Copyright (C) 2013 Digia Plc and/or its subsidiary(-ies)`）；
   * `launcher/Commandline.*`、`launcher/launch/*`、`launcher/minecraft/launch/*` 主体继承 MultiMC **`Apache-2.0`** 并经 Prism Launcher Contributors 以 **`GPL-3.0-only`** 扩展；`launcher/logs/{LogParser,AnonymizeLog}.*`、`launcher/net/PasteUpload.*`、`launcher/minecraft/ShortcutUtils.*` 为 **`GPL-3.0-only`**。
   * MorphCraft 全程基于 Rust (`edition = "2024"`) + `tokio` + `quick-xml` + `regex` + Tauri v2 插件体系进行**跨语言原生重构实现**（不复制任何 C++/Qt 代码），保持主仓库 `GPL-3.0-or-later` 授权兼容性，并在 `THIRD_PARTY_NOTICES.md` 中完整鸣谢 Prism Launcher Contributors、MultiMC Contributors 及 Digia Plc (`QtSingleApplication/LocalPeer`) 的架构设计参考。

---

## 第 3 站（Prism Launcher）总收获小结

至此，MorphCraft Pre-Phase **第 3 站（Prism Launcher — Stages 3-A / 3-B / 3-C）** 全部核心模块已逐行解剖落盘完毕。纵观整座代码库，Prism 为 MorphCraft 贡献了三大支柱级工程范式，同时我们也在逐行审计中排除了十余处深水区隐患：

1. **声明式组件栈架构（Stage 3-A）——彻底告别版本兼容 `if-else` 泥潭**：
   * 吸纳 `VersionFile` + `PackProfile` 有序组件栈折叠模型：将原版 LWJGL 剥离为独立一级组件、严格按**目标 JVM 真实二进制架构（`RuntimeContext` + `isLegacyArch` 门禁）**筛选 Natives（完美解决 Apple Silicon / Windows ARM64 原生与转译 Java 混装冲突）、用 `(groupId, artifactId, classifier)` 槽位高版本原地替换消除 `-cp` 双版本 `LinkageError`、用 `+tweakers` 去重后置移位与 `minecraft.jar` 强制殿后支撑复合加载器共存，并将全部敏感游戏参数改由 `stdin` 内存管道下发。
   * **本土化超越**：针对 `meta.prismlauncher.org` 海外单点依赖痛点，MorphCraft 升级为 **“BMCLAPI/官方双活实时合成 + 编译期内置静态防崩补丁表（ARM64 LWJGL / Log4j2 安全免疫 / `fmlLibsMapping`）+ 极客 `custom_patch_json` 强制升降级覆盖”** 三层零单点架构，并绕开了上游 `LaunchProfile::applyMods` 提前 `return` 与 `versionFileToJson` 写错字段的两处 C++ 笔误。

2. **整合包三向无损原地升级与受限资源捕获（Stage 3-B）——玩家存档与魔改配置零误伤**：
   * 吸纳 `FlameModpackManifest` / Modrinth Override 基线快照比对思想，在 MorphCraft SQLite 中落地 `instance_override_baselines` 表实现**三向内容哈希比对（未改随包升、魔改跳过并生成 `.update_new` 供对比、自加 100% 保留、升级前联动 Phase 3 时间机器秒级打快照）**，修复了上游 CurseForge 原地升级未删废弃 Override 与用户改名禁用 `.jar.disabled` 升级后复活双份冲突的两大缺陷。
   * 吸纳 CurseForge `downloadUrl == null` 时的跨平台 SHA-1 静默借种机制，升级为 **“本地 CAS 池命中 -> MCIM + Modrinth 双通道借种 -> 辅助跳页 + `FileStabilityProbe`（按字节大小预筛 + 指数退避重试防 Windows 杀软抢锁）”** 四级引擎，彻底根治了 Prism 因死板比对文件名导致浏览器重命名 `OptiFine (1).jar` 漏抓失明的顽疾，并以 `cas_blobs.mod_id` + MCIM 映射实现了跨平台四维防重装依赖求解。

3. **极客级 Hooks 安全执行链、无窗口 CLI 守护与零漏网日志脱敏（Stage 3-C）——硬核控制与隐私安全兼得**：
   * 吸纳 `CleanEnviroment()` 净室环境隔离与 **“先引号感知拆词（引号外不转义 `\` 保全 Windows 路径）、后单 Token 内展开变量、免 Shell 直调进程”** 的防命令注入设计；补齐上游崩溃/强杀漏跑 `Post-exit` 及丢失 `$INST_EXIT_CODE` 的历史 `FIXME`。
   * 吸纳 `ClaimAccount` (`UseLock`) **运行期禁刷活跃账号防踢线护盾**、数据目录级单实例抢锁 IPC 转发、双计数器（`open_windows + running_instances`）零窗口 CLI 静默守护，以及三平台快捷方式生成与删实例联动回收闭环（剔除上游单实例锁混入版本号的隐患）。
   * 吸纳双通道 Log4j2 XML + 多行缩进异常接力染红模型与 `mclo.gs` `25,000` 行保头保尾截断策略；**重点修复了上游 `LogParser::parseLog4J()` 吞掉 `<log4j:Throwable>` 异常堆栈、`LogModel::previousLevel()` 回绕算错下标、`LoggedProcess` 共享残行串流、`LogView` 不删旧行内存泄漏以及 `AnonymizeLog` 漏非 C 盘/`8.3` 短路径/`--accessToken`/单行超长触发 HTTP `413` 等一系列隐藏暗雷**。

至此第 3 站圆满收官，下一站可按路线图推进至 **第 4 站：HMCL (`HMCL-dev/HMCL`, GPL-3.0)**。
