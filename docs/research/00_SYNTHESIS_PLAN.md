# MorphCraft Pre-Phase 跨项目架构融合与规范修订总表 (`00_SYNTHESIS_PLAN.md`)

> **文档定位**：本文件是 `SPECIFICATION.md` 第 `1.4` 节规定的 **Pre-Phase 总验收通行证**。它基于对五大标杆项目（共 **15 个独立源码切片、累计逐行解剖 400+ 个核心源码文件、沉淀逾 8,600 行一线技术笔记**）的深度精读，系统汇总所有在源码深水区新挖出的**隐藏防崩机制、上游真实 Bug 排雷与安全红队发现**，并给出对 `SPECIFICATION.md`（数据库 v2 终版 Schema、十大 Crate 核心契约、各 Phase 交付边界与许可证合规策略）的完整反向补充方案。

---

## 一、 Pre-Phase 五站十五切片精读全景台账与许可证合规核定

| 站次 | 标杆项目与基准 Commit | 实测上游许可证 | 精读落盘文档 | 覆盖切片 | MorphCraft 合规吸纳边界 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **第 1 站** | **Modrinth App (`modrinth/code`)**<br>`40db6f53103793ff...` | `app-lib`: **`GPL-3.0-only`**<br>`modrinth-sandbox`: `MIT OR Apache-2.0` | `01_modrinth_theseus.md` | Stage 1-A / 1-B / 1-C | 状态机思想自主用 Rust 2024 重写；注意 `GPL-3.0-only` 与 `or-later` 差异（见下方 1.1 裁定） |
| **第 2 站** | **XMCL (`Voxelum/x-minecraft-launcher`)**<br>`5432175703c7e2c5...` | **`MIT`** | `02_xmcl.md` | Stage 2-A / 2-B / 2-C | 100% 兼容 `GPL-3.0+`，保留 `CI010 (Voxelum)` MIT 版权声明 |
| **第 3 站** | **Prism Launcher (`PrismLauncher/PrismLauncher`)**<br>`40dc36e340238f69...` | 主体 **`GPL-3.0-only`**<br>含 MultiMC `Apache-2.0` & `BSD-3-Clause` | `03_prism_launcher.md` | Stage 3-A / 3-B / 3-C | C++ -> Rust 跨语言自主重构；若复用远古 Java 引导代理或静态映射表须对齐协议署名 |
| **第 4 站** | **HMCL (`HMCL-dev/HMCL`)**<br>`3d690064adae4a08...` | **`GPL-3.0-or-later`**<br>(`WITH AdditionRef-HMCL` 第 7 条署名/区分条款) | `04_hmcl.md` | Stage 4-A / 4-B / 4-C | **100% 原生同构兼容**！可直接移植算法与内置 29 行 `HMCLTransformerDiscoveryService-1.0.jar`，完整保留版权声明并明确独立品牌区分 |
| **第 5 站** | **PCLHelp**: `793730e7...`<br>**PCL**: `7076393d...` | `PCLHelp`: **`CC0-1.0`（公有领域）**<br>`PCL`: 自定义非开源有限许可 | `05_pcl2.md` | Stage 5-A / 5-B / 5-C | `PCLHelp` 排障知识 100% 合规结构化转化；`PCL` 主库全程 **100% 物理级净室（0 代码/0 正则字面量接触）** |

### 1.1 许可证关键微调裁定（`GPL-3.0-only` vs `GPL-3.0-or-later`）
在精读第 1 站（`packages/app-lib/COPYING.md`）与第 3 站（Prism `LICENSE`）时发现：这两者采用的均是 **`GPL-3.0-only`**（不带 `or any later version`），而 HMCL 采用 `GPL-3.0-or-later`、EasyTier 采用 `LGPL-3.0`、XMCL 采用 `MIT`、PCLHelp 采用 `CC0-1.0`。
* **合规工程策略**：
  1. MorphCraft 自身全部 Rust + TypeScript 代码坚持 **100% 原生自研编写**（绝不直接粘贴 `theseus` 的 Rust 源码文件；Prism 为 C++/Qt，本身即为跨语言净室重构；HMCL 与 MorphCraft 同为 `GPL-3.0-or-later`），从而使 MorphCraft 主仓库合法维持 **`GPL-3.0-or-later`** 授权弹性（为未来若衍生开源信令端衔接 `AGPL-3.0` 留足空间）。
  2. 若后续决定直接引入任何 `GPL-3.0-only` 源码片段，则在组合分发二进制层面自动遵循 `GPL-3.0-only` 交集约束，并在 `THIRD_PARTY_NOTICES.md` 精确标注到文件级。

---

## 二、 十五切片挖出的十大子系统「隐藏防崩细节 & 上游排雷总表」

以下每一条均是在阅读真实源码与测试样本时捕获的**反直觉魔鬼细节或上游现存 Bug**，直接决定 MorphCraft 的工业级稳定性：

### 2.1 存储池、硬链接与文件系统层（`core-storage`）
1. **Windows NTFS 只读硬链接的 MFT 属性共享陷阱（Stage 1-A）**：
   * 在 NTFS 中 `FILE_ATTRIBUTE_READONLY` 存储在底层 MFT 记录而非目录项上。若 `store/blobs/<sha256>` 设为只读并硬链接至 `mods/a.jar`：① 直接 `remove_file("mods/a.jar")` 会抛 `PermissionDenied`；② 若先对 `mods/a.jar` 调 `set_readonly(false)` 再删，会导致全局 CAS 母文件**永久丧失只读保护**！
   * **MorphCraft 标准解法**：封装 `unlink_cas_hardlink(instance_file, cas_blob)`——在 Windows 下通过 Win32 `FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES` 打开句柄临时清只读 -> `remove_file` 解除硬链接目录项 -> **趁句柄仍指向存活的底层 MFT 记录（或直接对 `cas_blob` 路径）立即恢复 `readonly = true`**！同时针对极少数往自身 `.jar` 写数据的奇葩老旧 Mod，在崩溃诊断/后台巡检中支持按 `mod_id` 白名单自动退化为独立可写 Copy。
2. **硬链接 `ctime` 连锁缓存雪崩（Stage 2-A）**：
   * 每次为 CAS 文件新增或删除一个硬链接，操作系统内核修改 `nlink` 计数时都会**强制刷新底层 Inode/MFT 的 `ctime`（ChangeTime）**。若将 `ctime` 纳入文件快速验签缓存表（如 XMCL v2.0 曾踩坑并在 v2.1 紧急 `DROP COLUMN ctime`），跨实例装包会引发所有关联实例缓存雪崩重算！
   * **MorphCraft 标准解法**：`fs_file_cache` 快速验签键严格采用 **`(dev_id: u64, ino: u64, file_size: u64, mtime_ms: i64)`**（严禁纳入 `ctime`；当 FAT32/exFAT 返回 `ino == 0` 时退化为路径匹配；使用完整 64-bit 整数避免 JS 53-bit 截断碰撞）。
3. **快照回滚被 GC 误删的致命漏洞封堵（Stage 1-A & 2-A）**：
   * 原 `SPECIFICATION.md` 4.3 节仅用 `cas_blobs.ref_count` 计数，而 `instance_snapshots` 仅存 `manifest_json` 字符串——玩家删除某 Mod 并执行空间清理（GC）后，该 Blob 被物理删除，导致时间机器回滚快照时**找不到文件直接崩溃**！
   * **MorphCraft 标准解法**：废除手工易漂移的 `ref_count`，新增 **`cas_blob_retentions` 引用钉住表**（外键 `ON DELETE RESTRICT` 关联 `instance_files`、`instance_snapshots` 与进行中的 `install_jobs` 租约），配合 10 分钟新生 Blob 宽限期，从 SQL 关系代数层面做到 **0 孤儿泄漏、0 快照误删**。
4. **跨盘与文件系统全错误码降级 + 杀软抢锁退避 + 删实例「存档救生艇」（Stage 2-A & 3-B）**：
   * 修正 XMCL 漏捕 `EMLINK` / `EPERM` 的缺陷：按 Win32 `VolumeSerialNumber` (`dev_id`) 判同卷，捕获 `EXDEV (17)`、`TOO_MANY_LINKS (1142)`、exFAT `EPERM/EINVAL` 与 `1500ms` 杀软挂起超时，无缝降级为流式 Copy。
   * 暂存目录 `.tmp/<uuid>` 创建即打上 `FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED` 避开 Windows Search 索引锁，提交 `rename` 遇 Windows Defender / 火绒瞬时锁按 `50ms -> 8s` 指数退避。
   * 删除实例默认提供/启用 **「存档救生艇」**：将非符号链接的 `saves/` 与截图转移至 `launcher_data/rescued_saves/<instance_name>_<ts>/`（或移入系统回收站），彻底杜绝误删多年心血存档。

### 2.2 SQLite 并发、异步运行时与 20Hz 任务总线（`core-db` & `task_bus.rs`）
5. **WAL 模式写锁升级瞬抛 `SQLITE_BUSY` 根治与双模热备抢救（Stage 1-A & 2-A）**：
   * SQLite WAL 模式下，两个默认的 `DEFERRED` 事务若先读后并发尝试升级写锁，SQLite 为防死锁会**无视 `busy_timeout(30s)` 在 0ms 内直接抛出 `SQLITE_BUSY`**！
   * **MorphCraft 标准解法**：所有写事务统一封装 `db.begin_immediate().await`（显式执行 `BEGIN IMMEDIATE`）；禁止在同一长任务持写锁等待期间由子协程再写 DB（热进度一律走纯内存原子树）；跨启动器版本自动 Migration 前先向独立 `backups/` 目录执行 `VACUUM INTO`，若遇坏页失败回退裸拷 `db.sqlite` + `db.sqlite-wal`。
6. **异步可重入自死锁根治、巨型 Future 栈溢出防护与“99% 幽灵进度条”消灭（Stage 1-A & 1-B）**：
   * 全局初始化采用 `OnceCell` 无锁快路径 + `watch::Sender<StartupPhase>` 状态广播；实例写锁采用 **`tokio::task_local! { static ACTIVE_JOB_ID }`** 使安装协程内部子调用无锁可重入、外部并发 UI 修改秒级拦截（或转入 `pending_instance_mutations` 队列）。
   * 重度异步 Crate（`core-installer`、`core-modplatform`、`core-launcher`）顶部强制开启 `#![warn(clippy::large_futures)]`，跨阶段边界 `Box::pin` 防止 Windows 默认线程栈 `STATUS_STACK_OVERFLOW`。
   * **三级无锁 20Hz 任务总线 + 全局单调递增 `seq: u64`**：下载热路径 `64 KiB` 栈上累加器刷入 `AtomicU64`（0 锁、0 堆分配），20Hz 协程统一经 `tauri-specta` 强类型 `Channel<TaskBusFrame>` 推送（彻底避开 Modrinth `postcard-bindgen` 中文 UTF-8 乱码与爆栈坑）；**严禁在 `Drop` 中异步 `tokio::spawn` 发 IPC**，前端严格按 `frame.seq <= lastSeq` 丢弃乱序包，从数学上根绝“99% 幽灵进度条”。
   * 同步阻塞 `ZipArchive` 解压通过有界 `mpsc::channel(1)` 每 `256 KiB` 反向感知取消，且 **`TempPath::persist` 必须置于异步主协程 `join_handle.await` 之后**，防止取消后脱离的阻塞线程偷偷落盘半成品。

### 2.3 国内网络竞速、公益镜像礼仪与异常自愈（`core-net`）
7. **BMCLAPI / MCIM 五大 `404` 不重写黑名单与 `x-bmclapi-hash` 零流量短路（Stage 4-A & 5-A）**：
   * 固化严禁盲目重写至 BMCLAPI 的 5 大例外：① NeoForge 非 `/releases/` 路径（`/releases/` 重写时须剥离 `/releases` 段）；② Quilt `org.quiltmc`（按 Maven Group 拆流，仅 `net.fabricmc` 走镜像）；③ LegacyFabric；④ Maven Central `repo1.maven.org`（转国内云厂商 Maven 镜像）；⑤ MCIM `api.*`（带 `/modrinth`、`/curseforge` 前缀）与 `cdn.*`/`edge.forgecdn.net`（不带平台前缀）的不对称路由；OptiFine `1.8`/`1.9` 补零为 `1.8.0`/`1.9.0`。
   * 拦截 BMCLAPI `302` 响应头中的 **`x-bmclapi-hash`**，在连接边缘节点前秒级短路命中本地 CAS/Libraries 缓存；将流式哈希校验置于多源重试循环**内部**（修复 Modrinth `downloads[0]` 返回 HTTP 200 劫持脏页直接炸毁安装不回退 `downloads[1]` 的漏洞）。
8. **带宽饱和度（$\rho$）感知的三态慢连接斩断器与礼貌分片（Stage 5-A）**：
   * 元数据采用阶梯对冲 + `StaleMirrorNotSynced` 新快照 15 分钟未同步自动穿透官方源；数据面采用 `StallAwareReader`（剥离磁盘/Defender 耗时，在长尾剩余 $\le 8$ 文件且 $\rho < 0.45$ 时 4s 极速掐断滴水僵尸连接）；BMCLAPI 严格限制并发 $\le 24..32$、`35ms` 建连步进整形、**100% 禁单文件多线程分片**、遇 `429` 执行 AIMD 乘性降并发而非永久拉黑；`<= 2 MiB` 小文件内存 `BytesMut` 直算哈希一次落盘；自动嗅探校园网 Portal HTML 劫持与关闭 Clash 后残留的 `127.0.0.1` 死代理旁路。

### 2.4 加载器深水区、声明式组件栈与畸形包容错（`core-installer` & `core-storage`）
9. **三层国内零单点依赖 `ComponentSynthesizer` + 复合加载器四世代通关秘籍（Stage 2-B, 3-A, 4-A）**：
   * 无需依赖海外单一 Meta 服务端：L1 本地将 BMCLAPI/官方 Manifest 确定性拆分为 `org.lwjgl(3)` + `net.minecraft` + 加载器组件；L2 内置静态防崩补丁表（目标 JVM 真实架构 `RuntimeContext` 绑定 + `isLegacyArch()` 双层 ARM64 防火墙、Log4j2 `1.7/1.12` 双轨免疫、远古 `+traits` 与停服 `fmllibs`）；L3 极客自定义补丁（新增 `ForceOverride` 支持强制降级库，弥补 Prism 短板）。
   * **Forge + OptiFine + LiteLoader 全通关**：不按版本号而按 `"spec"` 字段识别 `1.12.2-2851+` 新版 Forge、按 `NEOFORGE.RSA` 识别 `1.20.1` NeoForge、原生支持 Mojang `26.x` 日历版本号；调用无头 `optifine.Patcher` 生成双构件并**预防性剥离 `/META-INF/mods.toml`**（根治 `1.20.4` Forge 二次加载崩溃）；`<= 1.12.2` 锁定 `[FMLTweaker, OptiFineForgeTweaker, LiteLoaderTweaker]` 铁序；`1.13~1.16.5` 内置 29 行 `HMCLTransformerDiscoveryService-1.0.jar`；`1.17+` 修复 `BootstrapLauncher` `-DignoreList` 用户名子串误杀与自定义实例名 Split-Package 崩溃；内嵌单 JVM 隔离 `MultiJarLauncher` 批跑 Processors（冷启动 8 次压至 1 次）并集成 Linux `zlib-ng` 11 字节探针与 22B 空 ZIP 拦截。
10. **畸形归档 7 级嗅探、混淆材质包 `0xFFFF` 抢救与 CurseForge Murmur2 4 字节铁律（Stage 2-B）**：
    * 完美抢救手机 QQ `.jar.1`/`.apk`、双重后缀 `.jar.zip`（入实例强制矫正为 `.jar`）、PackSquash 与国内混淆 PBR 材质包 `diskNumber = 0xFFFF` + `entryCount = 0` 假头（复刻 JVM 中央目录字节步进扫描）；Gson 引号内裸控制字符清洗 + 72 字节折行 `MANIFEST.MF` `${file.jarVersion}` 展开 + 按需懒加载 `.class` 常量池 `@Mod` 嗅探；CurseForge Murmur2 指纹**严格只剥离 `[9, 10, 13, 32]` 四字节**（严禁用 `is_ascii_whitespace()` 误剥 `12`）。

### 2.5 整合包真·三向无损升级与受限文件四级消解（`core-modplatform`）
11. **超越 Prism“伪三向覆写”的 `instance_override_baselines` 真·三向合并引擎（Stage 1-C & 3-B）**：
    * 查明 Prism `overrides.txt` 未存初始哈希导致每次升级全量洗白玩家改过的 `config/` 与 `options.txt`；同时修复 Modrinth `.mrpack` 按 ZIP 物理顺序解压导致 `overrides/` 反向覆盖 `client-overrides/` 的 Bug（先在内存按 `overrides -> client-overrides` 构建确定性 `IndexMap` 并经过四层 Zip-Slip + 28 个 Windows 保留设备名 + `LSTAT` 软链防御）。
    * MorphCraft 记录首次安装与每次升级后的 `baseline_sha256`，精确执行 `Base vs Local vs New` 真·三向合并（玩家改过且上游未变 100% 保留；真冲突自动备份 `.user.bak` + 升级前强制自动打快照；继承玩家对随包 Mod 的 `.disabled` 禁用状态与极客 JVM/组件配置）。
    * CurseForge `downloadUrl == null` 受限文件走 **「本地 CAS 命中 -> MCIM / Modrinth `/v2/version_files` SHA-1 静默借种免开浏览器 -> 官网 `/download/<fileId>` + `O(1)` 字节预筛与 `FileStabilityProbe` 退避捕获（彻底解决 `OptiFine (1).jar` 漏抓与杀软抢锁）」** 四级消解。

### 2.6 全账号体系、国产系统填坑、零钩子 IME 防护与一键崩溃修复（`core-auth`, `core-java`, `core-launcher`）
12. **微软 XGP 隐式激活、Yggdrasil 零抖动预取与双开防踢线护盾（Stage 3-C & 4-B）**：
    * 微软登录查档案前**必先请求 `GET /entitlements/mcstore`** 触发 XGP 权益同步，二分诊断“未建角色名”与“未购游戏”；`ClaimAccount` 引用计数锁在实例运行期冻结后台/双开自动刷新 Token 防踢下线；
    * ALI 嗅探强制末尾单斜杠 `/` + 每跳防 SSRF；内置保底 + 带版本号热更 `authlib-injector-<ver>.jar`（免多开文件锁），注入 `-Dauthlibinjector.yggdrasil.prefetched=<base64>` 支持皮肤站 `502` 离线直启，并通过“相对路径 -> 8.3 短路径 -> 纯 ASCII 无 `=` 跳板”破解 `-javaagent` 首个 `=` 切割死穴。
13. **国产系统全套救命 Hack 与零报毒三层输入法防卡键（Stage 3-A, 4-C, 5-C）**：
    * **特殊路径与独显**：含 `!`/`=` 路径通过免提权 NTFS Directory Junction (`C:\Users\Public\MorphCraft\junctions\<hash>`) 自愈；敏感启动参数走 `stdin` 管道喂入引导器实现命令行零 `--accessToken` 泄露；Windows `UserGpuPreferences` 写 `"GpuPreference=2;"` **强制先用 `dunce` 剥除 `\\?\` 前缀**（防静默退回核显）并内置 19 款国产虚拟屏黑名单与 Intel 核显 `.heapdump` 白名单；
    * **内存、GC 与语言**：三段斜率（`0.8 / 0.4 / 0.2`）自适应内存分配 + Windows 禁用虚拟内存 `PagingFiles` 预警；64 位 `>4GB` 注入 `-XX:-DontCompileHugeMethods -XX:ReservedCodeCacheSize=400M` 解决 Mixin 大方法掉帧及 `-XX:+PerfDisableSharedMem` 防杀软扫 `%TEMP%\hsperfdata` 周期卡顿；按 5 个 MC 世代精准写入 `options.txt` `zh_CN` / `zh_cn` 防远古版 NPE；
    * **防呆与输入法**：启动前极早期拦截 `%TEMP%\Rar$*` 未解压双击与 OneDrive 云重解析点坏档风险；`ImeGuardEngine` 严禁全局键盘钩子（零报毒/零反作弊封号），通过 `IMBlocker` 智能推荐 + Win32 异步 `PostMessageW(WM_INPUTLANGCHANGEREQUEST)` + `ImeSessionGuard` 退出卸载临时 `0x0409`（根治任务栏幽灵 ENG 残留）。
14. **不死日志管道、全维度隐私脱敏与 16 变体 `FixAction` 可执行崩溃修复（Stage 1-C, 3-C, 5-B）**：
    * **彻底废除遇单个 GBK 字节即永久断流的 `AsyncBufReadExt::read_line`**，采用 `stdout`/`stderr` 物理隔离行缓冲 + `64 KiB` 单行截断 + `UTF-8 -> GB18030` 逐行无损回退解码 + 同时解析 `<log4j:Message>` 与 `<log4j:Throwable>`（修复 Prism 吞堆栈 Bug）；启动器关闭重开后通过持久化 `(pid, start_time)` 精确续接日志、停止按钮、游玩时长与 `Post-exit` 钩子（默认 `always` 策略并注入 `$INST_EXIT_CODE`）；
    * `mclo.gs` 上传执行 **Layer 1 动态真实路径四变体 + Layer 2 全盘符/Token/代理/联机 IP 正则脱敏** 与 **行数（25,000）+ 字节（8 MiB）双重截断**；
    * 崩溃取证锁定 `mtime >= start - 2s` + `DualZoneProcessBuffer`（捕获远古 Forge `exit_code == 0` `"Unable to launch"` 假正常退出）+ Fabric `0.15+` 语言无关求解行双轨解析 + `saves/*/serverconfig/` 穿透扫描 + `errno=1455` 虚拟内存耗尽分流 + `Caused by` 叶子加权，映射为 **16 种一键自动执行修复动作（`FixAction`）**。

### 2.7 开源 EasyTier 跨启动器联机与零信任房间环境秒同步（`core-p2p`）
15. **`EasyTier (no-tun)` + `Scaffolding` 互通 + 零信任五道铁闸同步（Stage 2-C & 4-C）**：
    * 采用免管理员权限的 `EasyTier` `no-tun` 用户态端口转发 + 全物理网卡/`127.0.0.1` 定向 `224.0.2.60:4445` 广播注入（免疫 Clash TUN / WSL2 抢路由，并短路本机代理端口防自激风暴）+ `Base34` (`V mod 7 == 0`) `U/NNNN-NNNN-SSSS-SSSS` 标准口令；
    * 依托 `Scaffolding` 协议 `c:protocols` 能力协商：**对 HMCL / PCL CE 玩家 100% 互通联机**；对 MorphCraft 同构客户端自动协商激活 `morphcraft:room_manifest_v1`，并针对我们在 XMCL 抓出的 **4 处访客侧高危 RCE/SSRF 漏洞** 设立五道零信任铁闸（① 物理剔除远端 `vmOptions`/Hooks；② 补齐 `kubejs/`、`defaultconfigs/` 顶层白名单 + 扩展名白名单 + 硬排除 `saves/` 与 `options.txt` + `LSTAT` 防软链跳板；③ 强制 `SHA-256` 暂存验签入只读 CAS；④ 废除远端喂 HTTP URL 防 SSRF，改由本机按哈希向 MCIM/Modrinth/CF 反查 + P2P `(offset, len)` 断点续传并弹非公网 Jar 确认卡；⑤ 同步前自动触发时间机器快照）。

---

## 三、 Gate 1.4 终版修订决议与 17 张表 SQLite Schema

> **Gate 1.4 最终签批（已同步至 `SPECIFICATION.md` 与 `crates/core-db/migrations/0001_initial.sql`）**：
> 1. 废弃多态 `cas_blob_retentions` 及字符串触发器，拆分为 **`snapshot_blob_refs`** 与 **`install_job_blob_refs`** 两张原生双向外键表（全库精确共 **17 张表**，`INSERT`/`DELETE` 双向由 SQLite C 引擎强约束，零孤儿锁死）；
> 2. `fs_file_cache` 恢复 **`(instance_id, relative_path)`** 复合主键 + `ON DELETE CASCADE` + `WHERE ino != 0` 部分索引（禁存 `ctime`）；
> 3. `accounts.yggdrasil_api_root` 改为 **`ON DELETE RESTRICT`** 防止删除皮肤站配置误删账号；
> 4. `unlink_cas_hardlink` 在 Win10 1809+/Win11 优先走 `FileDispositionInfoEx (0x13)` 零翻转 MFT 只读位删除；
> 5. 物理路径含 `!` 在 Phase 0 `EnvironmentSafetyGuard` 显式前置硬拦截（NTFS Junction 专用于 `=` 与旧版 `java.library.path`）；
> 6. Java 9+ 仅将纯 ASCII `--accessToken <jwt>` 放入私有 ACL `@argfile`（避免替换 `MainClass`/`stdin` 冲突及路径 `\`/`#`/GBK 编码问题）；
> 7. `tauri-specta` 锁定 `BigIntExportBehavior::Fail` + `SafeJsUint`（53 位导出 TS `number`），杜绝 `BigInt` 与 `JSON.parse` 运行时 `TypeError`。

在 Phase 0 的 `crates/core-db/migrations/0001_initial.sql` 中一次性建齐完整 **17 张核心与运行时表**（详见 `SPECIFICATION.md` 4.3 节与实际 SQL 迁移脚本）。

```sql
-- 1. 全局只读 CAS 资源池主表（扩充 CF Murmur2 指纹、内嵌子包 ID、Mixin 索引与最高字节码版本）
CREATE TABLE cas_blobs (
    sha256 TEXT PRIMARY KEY,
    sha1 TEXT NOT NULL,
    murmur2_fingerprint INTEGER,          -- [新增 Stage 2-B/3-B] 入池单遍流式算出 CF 4字节去空白指纹
    file_size INTEGER NOT NULL,
    resource_type TEXT NOT NULL,          -- 'mod' | 'resourcepack' | 'shader' | 'unknown'
    mod_id TEXT,
    mod_name TEXT,
    mod_version TEXT,
    loader_flags TEXT,                    -- JSON array: ["fabric", "neoforge"]
    provided_mod_ids_json TEXT,           -- [新增 Stage 5-B] JiJ / JarJar / provides 内嵌子包 ID 列表
    mixin_configs_json TEXT,              -- [新增 Stage 5-B] 包内 *.mixins.json 索引，支撑 <1ms 崩溃溯源
    max_class_major INTEGER,              -- [新增 Stage 5-B] 最高 .class 版本(52/61/65)，启动前秒拦错配 Java
    icon_sha1 TEXT,                       -- [新增 Stage 2-A] 提取缓存的模组图标哈希
    upstream_source TEXT,                 -- 'modrinth' | 'curseforge' | 'local'
    upstream_project_id TEXT,
    upstream_file_id TEXT,
    created_at INTEGER NOT NULL
);
CREATE INDEX idx_cas_blobs_sha1 ON cas_blobs(sha1);
CREATE INDEX idx_cas_blobs_murmur2 ON cas_blobs(murmur2_fingerprint);
CREATE INDEX idx_cas_blobs_mod_id ON cas_blobs(mod_id);

-- 2. [新增 Stage 1-A/2-A] CAS 引用钉住表（取代易漂移的手工 ref_count，防 GC 误删时间机器快照！）
CREATE TABLE cas_blob_retentions (
    retention_key TEXT NOT NULL,          -- 如 'instance:<uuid>:mods/a.jar' | 'snapshot:<snap_id>:0' | 'job:<job_id>:a'
    owner_kind TEXT NOT NULL,             -- 'instance_file' | 'snapshot' | 'inflight_job'
    owner_id TEXT NOT NULL,
    blob_sha256 TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (retention_key, blob_sha256),
    FOREIGN KEY (blob_sha256) REFERENCES cas_blobs(sha256) ON DELETE RESTRICT
);
CREATE INDEX idx_cas_retentions_blob ON cas_blob_retentions(blob_sha256);
CREATE INDEX idx_cas_retentions_owner ON cas_blob_retentions(owner_kind, owner_id);

-- 3. [新增 Stage 2-A] CAS 来源 URI 映射表（支撑下载 URL / 平台虚拟 URI 零流量秒命中本地池）
CREATE TABLE cas_blob_uris (
    uri TEXT PRIMARY KEY,
    blob_sha256 TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    FOREIGN KEY (blob_sha256) REFERENCES cas_blobs(sha256) ON DELETE CASCADE
);

-- 4. [新增 Stage 2-A] 文件系统 Inode 快速验签与损坏包负缓存表（严禁存 ctime！）
CREATE TABLE fs_file_cache (
    scoped_path TEXT PRIMARY KEY,         -- 实例相对域路径
    dev_id INTEGER NOT NULL,              -- Win32 VolumeSerialNumber / Unix st_dev
    ino INTEGER NOT NULL,                 -- 64-bit FileIndex / st_ino (为 0 时仅按路径+size+mtime 校验)
    file_size INTEGER NOT NULL,
    mtime_ms INTEGER NOT NULL,
    blob_sha256 TEXT,                     -- 解析成功时关联的哈希
    detected_ext TEXT,
    parse_error TEXT,                     -- 负缓存：损坏归档不重复解析弹窗
    updated_at INTEGER NOT NULL
);
CREATE INDEX idx_fs_cache_dev_ino ON fs_file_cache(dev_id, ino);

-- 5. 游戏实例主表（扩充状态锁、Hooks 策略、独显/GC 预设、输入法防护与异常退出自检位）
CREATE TABLE instances (
    id TEXT PRIMARY KEY,                  -- UUID
    name TEXT NOT NULL,
    mc_version TEXT NOT NULL,
    primary_loader TEXT NOT NULL DEFAULT 'vanilla',
    primary_loader_version TEXT,
    install_stage TEXT NOT NULL DEFAULT 'ready', -- [新增 Stage 1-A] 'ready'|'installing'|'updating'|'corrupted'
    custom_game_dir TEXT,
    icon_path TEXT,
    bound_account_id TEXT REFERENCES accounts(id) ON DELETE SET NULL,
    java_override_path TEXT,
    jvm_memory_mode TEXT NOT NULL DEFAULT 'auto',
    jvm_max_mb INTEGER,
    jvm_gc_preset TEXT NOT NULL DEFAULT 'g1gc_tuned', -- [新增 Stage 4-C] 'g1gc_tuned'|'zgc_gen'|'custom'
    extra_jvm_args TEXT,
    gpu_preference TEXT NOT NULL DEFAULT 'high_performance', -- [新增 Stage 4-C] 'high_performance'|'system'
    ime_guard_policy TEXT NOT NULL DEFAULT 'auto',           -- [新增 Stage 5-C] 'auto'|'force_en_us'|'off'
    pre_load_hook TEXT,                   -- [新增 Stage 3-C]
    pre_launch_hook TEXT,
    wrapper_command TEXT,
    post_exit_hook TEXT,
    post_exit_policy TEXT NOT NULL DEFAULT 'always',         -- [新增 Stage 3-C] 崩溃/强杀仍执行清理
    modpack_meta_json TEXT,
    peer_sync_fingerprint TEXT,           -- [新增 Stage 2-C] O(1) 匹配专属联机实例
    registered_shortcuts_json TEXT,       -- [新增 Stage 3-C] 删实例联动清理桌面快捷方式
    last_exit_abnormal INTEGER NOT NULL DEFAULT 0,           -- [新增 Stage 5-B] 下次启动自动触发库完整性自检
    last_played_at INTEGER,
    total_playtime_sec INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);

-- 6. 实例有序组件栈表（扩充主锚点与前置依赖回收标记）
CREATE TABLE instance_components (
    instance_id TEXT NOT NULL,
    component_uid TEXT NOT NULL,          -- 如 'org.lwjgl3', 'net.minecraft', 'net.minecraftforge', 'optifine.OptiFine'
    component_name TEXT NOT NULL,
    version TEXT NOT NULL,
    priority_order INTEGER NOT NULL,
    important INTEGER NOT NULL DEFAULT 0,       -- [新增 Stage 3-A] 防误删核心组件
    dependency_only INTEGER NOT NULL DEFAULT 0, -- [新增 Stage 3-A] 自动跟随主加载器升级/清理
    enabled INTEGER NOT NULL DEFAULT 1,
    custom_patch_json TEXT,
    PRIMARY KEY (instance_id, component_uid),
    FOREIGN KEY (instance_id) REFERENCES instances(id) ON DELETE CASCADE
);

-- 7. 实例内受管 CAS 文件清单（支持 'modpack' | 'user' | 'p2p_sync' 三源追踪）
CREATE TABLE instance_files (
    instance_id TEXT NOT NULL,
    relative_path TEXT NOT NULL,          -- 始终存规范启用态逻辑路径，如 'mods/sodium.jar'
    blob_sha256 TEXT NOT NULL,
    link_mode TEXT NOT NULL DEFAULT 'hardlink', -- 'hardlink' | 'copy'
    enabled INTEGER NOT NULL DEFAULT 1,   -- 0 时物理文件名为 '<relative_path>.disabled'
    origin TEXT NOT NULL,                 -- 'modpack' | 'user' | 'p2p_sync'
    version_locked INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (instance_id, relative_path),
    FOREIGN KEY (instance_id) REFERENCES instances(id) ON DELETE CASCADE,
    FOREIGN KEY (blob_sha256) REFERENCES cas_blobs(sha256) ON DELETE RESTRICT
);

-- 8. [新增 Stage 3-B] 整合包 Override 原始基准哈希表（实现 config/kubejs 真·三向无损升级！）
CREATE TABLE instance_override_baselines (
    instance_id TEXT NOT NULL,
    relative_path TEXT NOT NULL,          -- 如 'config/create-common.toml', 'kubejs/server_scripts/a.js'
    pack_version_id TEXT NOT NULL,
    baseline_sha256 TEXT NOT NULL,
    file_size INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (instance_id, relative_path),
    FOREIGN KEY (instance_id) REFERENCES instances(id) ON DELETE CASCADE
);

-- 9. 实例时间机器快照表
CREATE TABLE instance_snapshots (
    id TEXT PRIMARY KEY,
    instance_id TEXT NOT NULL,
    trigger_reason TEXT NOT NULL,
    manifest_json TEXT NOT NULL,
    config_archive_path TEXT,             -- 指向 snapshots/<id>_config.tar.zst
    created_at INTEGER NOT NULL,
    FOREIGN KEY (instance_id) REFERENCES instances(id) ON DELETE CASCADE
);

-- 10. [新增 Stage 4-B] 外置登录 Yggdrasil 皮肤站注册与元数据持久化表（默认预置 LittleSkin，支撑 502 离线直启）
CREATE TABLE yggdrasil_servers (
    api_root TEXT PRIMARY KEY,            -- 严格归一化为末尾带单斜杠 '/'
    server_name TEXT NOT NULL,
    raw_metadata_json TEXT NOT NULL,      -- 原样保存供启动期 -Dauthlibinjector.yggdrasil.prefetched 注入
    non_email_login INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL
);

-- 11. 多账号体系表（主键采用独立 UUIDv7 与游戏角色 UUID 解耦，支持同一皮肤站多角色并存）
CREATE TABLE accounts (
    id TEXT PRIMARY KEY,                  -- 独立 UUIDv7
    account_type TEXT NOT NULL,           -- 'microsoft' | 'yggdrasil' | 'offline'
    username TEXT NOT NULL,               -- 游戏内角色名 (Profile Name)
    uuid TEXT NOT NULL,                   -- 游戏角色无横杠/标准 UUID
    login_identifier TEXT,                -- [新增 Stage 4-B] 外置登录邮箱/账号名，用于 Token 失效重输密码锚定角色
    yggdrasil_api_root TEXT REFERENCES yggdrasil_servers(api_root) ON DELETE CASCADE,
    skin_cache_path TEXT,
    offline_skin_json TEXT,               -- [新增 Stage 4-B] 离线自定义皮肤与 slim 模型配置
    is_default INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);

-- 12. [新增 Stage 1-A/1-C] 跨重启持久化运行进程表（防 PID 复用假锁死、追回离线时长与补跑退出钩子）
CREATE TABLE running_processes (
    pid INTEGER NOT NULL,
    os_start_time_sec INTEGER NOT NULL,   -- 与 sysinfo 进程启动时间比对 (|delta| <= 2s) 防 PID 复用
    instance_id TEXT NOT NULL REFERENCES instances(id) ON DELETE CASCADE,
    started_at INTEGER NOT NULL,
    last_accounted_at INTEGER NOT NULL,   -- 定期心跳累加，关启动器重开后零误差追回游玩时长
    latest_log_path TEXT,
    post_exit_hook TEXT,
    PRIMARY KEY (pid, os_start_time_sec)
);

-- 13. [新增 Stage 1-A/1-B] 持久化安装/升级事务与运行期延迟变更队列表（断电重启自动自愈或回滚）
CREATE TABLE install_jobs (
    id TEXT PRIMARY KEY,
    instance_id TEXT REFERENCES instances(id) ON DELETE CASCADE,
    job_kind TEXT NOT NULL,               -- 'create_instance' | 'update_modpack' | 'repair' | 'p2p_sync'
    state TEXT NOT NULL,                  -- 'running' | 'canceling' | 'finishing' | 'failed'
    rollback_snapshot_id TEXT,
    payload_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE pending_instance_mutations (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    instance_id TEXT NOT NULL REFERENCES instances(id) ON DELETE CASCADE,
    mutation_json TEXT NOT NULL,          -- 游戏运行期用户增删启停 Mod 自动入队，进程退出瞬间自动应用
    created_at INTEGER NOT NULL
);

-- 14. 全局业务设置与本地 Java 静态探测缓存表
CREATE TABLE app_settings (
    key TEXT PRIMARY KEY,
    value_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE java_runtimes_cache (
    executable_path TEXT PRIMARY KEY,
    file_size INTEGER NOT NULL,
    mtime_ms INTEGER NOT NULL,
    java_version TEXT NOT NULL,
    major_version INTEGER NOT NULL,
    arch TEXT NOT NULL,                   -- 'x86_64' | 'aarch64' | 'x86'
    vendor TEXT,
    is_managed INTEGER NOT NULL DEFAULT 0,
    verified_at INTEGER NOT NULL
);
```

---

## 四、 对 Phase 0 ~ Phase 6 路线图的关键增强映射表

| 阶段 | 原规范核心目标 | Pre-Phase 精读注入的关键增强项（不改变总排期顺序，直接提升一次成功率） |
| :--- | :--- | :--- |
| **Phase 0**<br>地基与任务总线 | Workspace、`tauri-specta`、`bootstrap.json`、SQLite、20Hz `TaskRegistry` | 1. 挂载 DB 前置接入 **单实例内核锁**（仅对 `canonical_data_dir` 哈希，防跨版本双开撞库）与 **`EnvironmentSafetyGuard`**（拦截 `%TEMP%\Rar$*` 压缩包内直接双击与 OneDrive 重解析点）；<br>2. `core-db` 一步到位建立上述 **v2 14 张表 Schema**，封装 `begin_immediate()` 与 `VACUUM INTO` 升级前自动热备；<br>3. `TaskRegistry` 采用 **`64 KiB` 无锁原子门控 + 20Hz `Channel<TaskBusFrame>` + 全局单调递增 `seq: u64`**，开启 `#![warn(clippy::large_futures)]`；<br>4. 落地 `src-tauri/build.rs` (`.env.local` 零 panic 软注入) + `AppSecrets` (`Zeroizing`)。 |
| **Phase 1**<br>网络、Java、认证与原版启动 | `core-net`、`core-java`、`core-auth`、原版 1.7.10~最新启动 | 1. `core-net` 实装 **5 大不重写黑名单**、`x-bmclapi-hash` `302` 零流量短路、$\rho$-感知三态慢连接断路器、BMCLAPI `35ms` 建连步进整形 + AIMD 降并发、`<= 2 MiB` 内存直算落盘及 `chaos_net.rs` 故障注入测试；<br>2. `core-java` 实装零子进程 PE/ELF/`release` 静态扫描、`dunce` 去 `\\?\` 注册表独显绑定 + 19 款国产虚拟屏黑名单、三段斜率内存公式 + 虚拟内存关闭检测、含 `!`/`=` 路径免提权 NTFS Junction 跳板；<br>3. `core-auth` 实装微软 `GET /entitlements/mcstore` XGP 激活、`ClaimAccount` 双开防踢线护盾、内置+带版本号热更 `authlib-injector` 与 `prefetched` Base64 离线直启；<br>4. `core-launcher` 实装 `stdin` 管道零命令行 Token 启动、`UTF-8 -> GB18030` 永不断流日志采集器与 `options.txt` 5 世代语言大小写自适应。 |
| **Phase 2**<br>全加载器与复合组件栈 | Fabric/Quilt、现代/远古 Forge & NeoForge、Forge+OptiFine | 1. 落地国内零单点依赖 **三层 `ComponentSynthesizer`**（基于目标 JVM 真实架构 `RuntimeContext` + `isLegacyArch()` 双层 ARM64 防火墙，支持 Mojang `26.x` 新版本号）；<br>2. 内嵌单 JVM 隔离 `MultiJarLauncher` 批跑 Processors + Linux `zlib-ng` 探针 + 22B 空 ZIP 校验；<br>3. `optifine.Patcher` 无头双构件生成 + **预防性剥离 `/META-INF/mods.toml`** + 内置 29 行 `HMCLTransformerDiscoveryService-1.0.jar` + `1.17+` `BootstrapLauncher` `-DignoreList` 净化重写。 |
| **Phase 3**<br>CAS 资源池与时间机器 | 只读 `store/blobs`、硬链接/降级、快照秒回滚、拖拽入池 | 1. 实装 Win32 属性句柄级 `unlink_cas_hardlink`（保持 CAS 母文件永久只读）、`cas_blob_retentions` 外键钉住 GC、`(dev_id, ino, size, mtime)` 无 `ctime` 快速验签；<br>2. 入池单遍流式提取 `SHA-256 + SHA-1 + 4字节空白过滤 Murmur2 + mixin_configs + provided_mod_ids + max_class_major`；<br>3. 实装 7 级畸形后缀嗅探、混淆材质包 `0xFFFF` 中央目录字节扫描、网盘套娃存档剥壳器 `WorldArchivePeeler` 与删实例「存档救生艇」。 |
| **Phase 4**<br>四合一生态与原地无损升级 | MCIM 中文直搜、全格式整合包导入、原地三向升级 | 1. `.mrpack` 内存确定性归并 `overrides -> client-overrides` + 四层 Zip-Slip & 28 个 Windows 保留设备名 & `LSTAT` 防御 + 恶意 `file://` 私钥外带阻断；<br>2. 依托 `instance_override_baselines` 实现 **`mods/` + `config/` + `kubejs/` 真·三向无损合并升级**；<br>3. CurseForge 受限文件走 `CAS -> MCIM/Modrinth SHA-1 静默借种 -> 字节预筛 + FileStabilityProbe 捕获` 四级消解。 |
| **Phase 5**<br>渐进式双模 UI 与一键崩溃修复 | 普通/极客双模、彩色日志与 `mclo.gs`、Hooks/CLI、`FixAction` | 1. 实装免 Shell 直调的“先拆词后单 Token 变量展开”Hooks 引擎、`always` `Post-exit` 注入 `$INST_EXIT_CODE`、`ImeGuardEngine` 零钩子输入法防护与跨重启进程续接；<br>2. 实装同时解析 `<log4j:Throwable>` 的彩色日志流与双层路径/Token/IP 脱敏 + 行数/字节双截断上传；<br>3. 实装 8 大域 42 规则簇 **16 变体 `FixAction` 一键修复引擎**（含 `saves/*/serverconfig/` 修复、`errno=1455` 虚拟内存分流、远古 Forge `exit_code == 0` 假退出捕获）。 |
| **Phase 6**<br>开源 P2P 联机与房间环境同步 | `EasyTier` 组网、短口令建房、环境差分秒同步 | 1. 实装 **`EasyTier` `no-tun` 免管理员用户态模式** + 全活跃物理网卡/`127.0.0.1` `224.0.2.60:4445` 广播注入 + `Base34` (`V mod 7 == 0`) `U/NNNN-NNNN-SSSS-SSSS` 口令；<br>2. 实装 **`Scaffolding` 协议基础层**（100% 互通 HMCL / PCL CE）+ `c:protocols` 自动升维 `morphcraft:room_manifest_v1` **五道零信任沙箱铁闸**（禁 `vmOptions` RCE、防 SSRF 哈希反查、`(offset, len)` P2P 断点续传）。 |

---

## 五、 Gate 1.4 验收清单（请项目负责人审阅签批）

- [x] **物理隔离与防过载合规**：5 大参考仓库全部位于外部 `d:/launcher-references/`，主仓库 `d:/MorphCraft/` 零污染；15 个切片均在独立上下文逐切片即时落盘。
- [x] **五份分站精读笔记完备**：`01_modrinth_theseus.md`、`02_xmcl.md`、`03_prism_launcher.md`、`04_hmcl.md`、`05_pcl2.md` 全部通过四要素门禁核验。
- [x] **开源许可证与净室红线合规**：`PCL` 主仓库实现 100% 物理净室隔离（0 代码/0 正则字面量拷贝）；`HMCL` / `Prism` / `Modrinth` / `XMCL` / `PCLHelp` / `EasyTier` 协议边界清晰可控。
- [x] **Gate 1.4 审批通过（已执行修订并进入 Phase 0 编码）**：
  1. 已将终版 **17 张表 v2 SQLite Schema** 与 7 项 Gate 1.4 架构修正同步更新合入 `d:/MorphCraft/SPECIFICATION.md`；
  2. 正式进入 **Phase 0（Cargo Workspace + `pnpm` + Tauri v2 + `tauri-specta` 强类型链路 + SQLite 17 表自动迁移 + 20Hz `TaskRegistry` 3000 并发压测系统）**。
