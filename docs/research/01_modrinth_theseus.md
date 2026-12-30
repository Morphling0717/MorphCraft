# 第 1 站：Modrinth App (`theseus`) 底层源码深度精读笔记

* **上游仓库**：`https://github.com/modrinth/code`（本地隔离路径：`d:\launcher-references\modrinth-code`）
* **精读基准 Commit Hash**：`40db6f53103793ff08b8b725e09094a7091bba91`
* **核心 Crate**：`packages/app-lib`（包名 `theseus`，Rust `edition = "2024"`）与 `apps/app`（Tauri 壳层）
* **上游开源协议与版权归属**：
  * 依据 `packages/app-lib/COPYING.md:L1-L9` 声明，Modrinth App 后端源码采用 **`GNU General Public License, Version 3 only` (`GPL-3.0-only`)**，版权归属 `© 2020-2025 Rinth, Inc.`（注：Modrinth 商标与迷宫扳手 Logo 保有专有权利，严禁使用）。
  * **许可证兼容性警示（需在 `00_SYNTHESIS_PLAN.md` 决策）**：MorphCraft `SPECIFICATION.md` 第 0 节当前声明为 `GPL-3.0-or-later`，而 `theseus` 为 `GPL-3.0-only`（无 "or later" 条款）。根据 GPLv3 第 7 条与 FSF 兼容矩阵，若直接移植 `theseus` 代码片段，组合分发产物受 `GPL-3.0-only` 约束；若 MorphCraft 希望维持纯粹的 `GPL-3.0-or-later` 演进弹性，则对本笔记拆解的状态机与防崩机制应采用**架构级重写（Rust 自研实现）**，并在 `THIRD_PARTY_NOTICES.md` 中完整登记架构借鉴与上游版权声明。

---

## Stage 1-A：状态引擎、SQLite 连接池与实例并发互斥锁

### 0. `packages/app-lib/src/` 与 `state/` 核心模块拓扑全景

在 `40db6f53` 版本中，`theseus` 已完成从早期 JSON 配置（`profile.json` / `settings.json`）向全量 SQLite + 共享内容存储池（`content_store`）+ 持久化安装任务机（`install_jobs`）的现代化架构演进：

```text
packages/app-lib/
├── migrations/                       # 57 个增量 SQLite 迁移脚本（含 JSONB 缓存、实例内容集、install_jobs、shared_content_store）
└── src/
    ├── lib.rs                        # 导出入口、rustls ring Provider 初始化、合规 User-Agent 构造
    ├── error.rs                      # ErrorKind 枚举与面向前端 UI 恢复分支的 error_code() 分类器
    ├── api/                          # 对外业务门面（instance/{run,lifecycle,projects,files,content}、settings、pack 等）
    ├── event/                        # AppEvent / LoadingBar 事件总线
    ├── install/                      # 持久化安装任务引擎（runner.rs、control.rs [task_local!]、recovery.rs、store.rs）
    ├── launcher/                     # 游戏启动参数拼装、运行时自愈校验、双检锁进程拉起（mod.rs、hooks.rs、sandbox.rs）
    ├── util/                         # 底层跨平台 I/O（io.rs open_no_follow / 原子写 / 同盘检测、content_hash.rs、fetch.rs）
    └── state/                        # 【本切片核心】全局状态与并发控制中枢
        ├── mod.rs                    # State 全局单例、三原语异步防死锁初始化、崩溃恢复屏障与后台维护协程
        ├── db.rs                     # SQLite (WAL) 连接池参数、BEGIN IMMEDIATE 孤儿清洗与自动迁移执行器
        ├── db_backup.rs              # 迁移前独立只读预检、VACUUM INTO 在线快照与损坏库 .db + -wal 裸拷贝兜底
        ├── dirs.rs                   # DirectoryInfo 两阶段目录模型（固定 settings_dir vs 可迁移 config_dir）
        ├── dirs/move_app_directory.rs# 重启期 7 步幂等崩溃安全数据目录迁移状态机与 JSON AST 路径重写器
        ├── instance_locks.rs         # 基于 DashMap + OwnedMutexGuard 的实例级四域正交异步互斥锁
        ├── installs.rs               # 安装任务全局准入锁 (admission)、任务并发信号量 (3) 与 DB 写限流信号量 (1)
        ├── process.rs                # ProcessManager + SQLite processes 持久化表 + 防 PID 复用存活校验器
        ├── settings.rs               # 全局设置 SQLite 映射与应用层版本化配置迁移（shlex 参数规范化）
        ├── cache.rs                  # 基于 SQLite JSONB 的多级元数据/文件哈希缓存与 Stale-While-Revalidate 引擎
        ├── runtime_cache.rs          # meta/ 目录（Libraries/Assets/JRE）引用树扫描与防 Processor 误删分析器
        ├── synced_options.rs         # 跨实例游戏设置/资源包同步全局协调锁
        ├── legacy_converter.rs       # 旧版 JSON 启动器数据向 SQLite 一次性迁移器
        ├── content_store/            # 共享内容存储池（store.lock 跨进程排他锁、store_operations 变更日志、Win32 只读硬链接处理）
        └── instances/                # 实例领域层（watcher.rs 防风暴文件监听器、commands/{content_mutation,sync_content_files,remove_instance}）
```

---

### 1. 全局 `State` 单例生命周期、异步防重入死锁与重启期 7 步目录迁移

#### 1.1 全局 `State` 三原语分离初始化（彻底消灭 `OnceCell` 异步可重入死锁）

* **上游源码定位**：
  * `packages/app-lib/src/state/mod.rs:L85-L138` -> `enum StartupPhase`, `static LAUNCHER_STATE: OnceCell<Arc<State>>`, `static STATE_STARTUP: LazyLock<Sender<StartupPhase>>`, `static STATE_STARTUP_LOCK: Mutex<()>`, `pub struct State`
  * `packages/app-lib/src/state/mod.rs:L140-L299` -> `pub async fn State::init(app_identifier: String) -> crate::Result<()>`, `pub async fn State::get() -> crate::Result<Arc<Self>>`
  * `packages/app-lib/src/state/mod.rs:L309-L391` -> `async fn State::initialize_state(app_identifier: String) -> crate::Result<Arc<Self>>`
  * `apps/app/src/main.rs:L27-L60` -> `async fn initialize_state(...)`

* **核心机制拆解**：
  早期 Rust + Tauri 应用常把 `OnceCell::get_or_try_init` 直接写在 `State::get()` 内部实现惰性初始化。一旦初始化链路中的某个子模块（或初始化期间 `tokio::spawn` 的后台协程，如 `FileWatcher`）反向调用了 `State::get().await`，就会触发经典的**异步可重入自死锁（Async Re-entrancy Deadlock）**。`theseus` 采用**“初始化执行者（`init`）与状态订阅者（`get`）三原语解耦 + 两阶段恢复屏障”**彻底根治该隐患：
  1. **三原语职责正交**：
     * `STATE_STARTUP_LOCK: tokio::sync::Mutex<()>`：**仅由 `State::init()` 获取**，用于串行化多次初始化尝试（如首次启动目录迁移失败后，用户在前端点击“重试”再次触发 `State::init()`）。
     * `LAUNCHER_STATE: tokio::sync::OnceCell<Arc<State>>`：仅保存构建完成的 `Arc<State>`。若 `initialize_state` 中途报错（`Err`），`get_or_try_init` 不会填充 `OnceCell`，允许后续重试。
     * `STATE_STARTUP: LazyLock<tokio::sync::watch::Sender<StartupPhase>>`：无锁状态广播通道（`Pending` / `Ready` / `Failed(String)`）。
  2. **`State::get()` 纯被动无锁订阅**：
     * **快路径**：`if let Some(state) = LAUNCHER_STATE.get() { return Ok(Arc::clone(state)); }`，初始化完成后每次调用仅需一次原子读 + `Arc::clone`，零锁竞争。
     * **慢路径（启动期并发 IPC 请求或 `init_watcher` 后台协程）**：绝不触碰 `STATE_STARTUP_LOCK` 或 `get_or_try_init`，而是调用 `STATE_STARTUP.subscribe().wait_for(|phase| !matches!(phase, StartupPhase::Pending)).await`。若初始化成功则安全取出 `LAUNCHER_STATE`；**若初始化失败（如目标盘空间不足），广播 `StartupPhase::Failed(msg)` 会立即唤醒所有挂起的 `State::get()` 调用并返回错误**，杜绝前端 IPC 永久挂起白屏。
  3. **显式依赖注入与两阶段 `startup_complete` 恢复屏障**：
     * **阶段一（构造期 `initialize_state`）**：内部严禁同步调用任何依赖 `State::get()` 的函数，一律显式传参：`ContentStore::lock_process(&settings_dir)` -> `db::connect` -> `legacy_converter::migrate_legacy_data(&pool)` -> `Settings::get(&pool)` -> 创建三个隔离信号量（`fetch_semaphore`、`io_semaphore`、以及**专供 UI 元数据请求免受重度下载饥饿影响的独立 `api_semaphore`**） -> `DirectoryInfo::move_launcher_directory` -> `DirectoryInfo::init` -> `ContentStore::new` -> `instances::watcher::init_watcher` -> `ProcessManager::new` -> `SandboxEnv::new`。
     * **阶段二（崩溃恢复与守护协程派发，`mod.rs:L149-L268`）**：`OnceCell` 就绪且广播 `Ready` 后，仍在 `_startup` 锁保护下通过 `state.startup_complete` (`AtomicBool` `Acquire`/`Release`) 确保仅执行一次启动恢复：`state.content_store.recover(None)`（回滚未完成文件事务） -> `recover_interrupted_jobs(state)`（回滚断电中断的安装任务并修复孤儿 `install_stage`） -> `content_store::migrate(state)`。**唯有恢复全部落定后**，才 `tokio::spawn` 启动 `watch_instances_init`、`monitor_persisted_processes`、10s 周期的 `migrate_instance_copies` 与 600s 周期（`MissedTickBehavior::Skip`）的缓存/存储池清理协程。

* **魔鬼细节 / 隐藏防崩点**：
  * **严禁将 `app_identifier` 耦合进可能构建失败的 `State` 结构体**（`mod.rs:L122-L127` 源码注释专门警示）：因为当 `State::init` 因数据库损坏或目录迁移空间不足报错时，`State::get()` 不可用，前端错误恢复命令（如 `cancel_directory_change`）必须直接从 `tauri::AppHandle.config().identifier` 推导 `settings_dir` 并独立直连数据库自救。
  * **`init_watcher()` 内部的巧妙避锁**（`instances/watcher.rs:L166-L180`）：`init_watcher()` 在阶段一被同步 `.await` 调用，它只同步创建 `notify` Debouncer 与 `mpsc::channel(1)` 即立刻返回 `Ok(FileWatcher)`；真正调用 `State::get().await` 消费文件变更事件的循环被包裹在独立的 `tokio::task::spawn` 中，自动挂起在 `STATE_STARTUP` 通道上等待阶段一完成，完美破除循环依赖。

* **MorphCraft 吸纳落位方案**：
  * **落位模块**：`src-tauri/src/main.rs` + 新增 `crates/core-types/src/runtime.rs`（或 `src-tauri/src/app_state.rs`，配合 Tauri v2 `app.manage(...)` + `StartupWatch` 机制）。
  * **架构设计**：自研实现 `AppRuntime` 启动协调器，完整复刻 **`StartupPhase` (`watch` 广播) + 三信号量隔离（`download_sem` / `disk_io_sem` / `ui_api_sem`，防止后台 32 并发下整合包时把玩家前台搜 MCIM / 刷皮肤列表的请求彻底饿死！）+ 两阶段崩溃恢复屏障**（先做 CAS/快照未完成事务恢复，再启动 `FileWatcher` 与任务调度器）。

---

#### 1.2 数据目录变更与重启期 7 步幂等崩溃安全迁移状态机

* **上游源码定位**：
  * `packages/app-lib/src/state/dirs.rs:L19-L65, L253-L326` -> `struct DirectoryInfo`, `DirectoryInfo::move_launcher_directory`, `DirectoryInfo::try_move_launcher_directory`
  * `packages/app-lib/src/state/dirs/move_app_directory.rs:L1-L840` -> `struct MovePlan`, `move_app_directory`, `copy_planned`, `copy_file`, `flush_path`, `strip_directory_prefix`, `rewrite_database_paths`, `finish_app_directory_move`, `resume_completed_move`, `cancel_move`, `remove_migrated_tree`
  * `packages/app-lib/src/state/dirs/move_app_directory/managed_content.rs:L1-L150` -> `prepare`, `checkpoint`, `commit`, `clear_checkpoint`
  * `packages/app-lib/src/api/settings.rs:L56-L131` -> `settings::set`, `settings::cancel_directory_change`
  * `packages/app-lib/src/error.rs:L371-L398` -> `pub fn error_code(error: &Error) -> &'static str`

* **核心机制拆解**：
  早期 `theseus` 在 `settings.json` 中维护 `(config_dir, loaded_config_dir)`（见 `legacy_converter.rs:L77-L87`），现已演进为 SQLite `settings` 表中的 **`(custom_dir, prev_custom_dir)` + `app_metadata` 多检查点状态机**。
  * **为什么拒绝运行期热重载（Hot-Reload）而采用重启期预挂载迁移？**
    运行期 `FileWatcher` 持有底层 OS 目录监听句柄、`ContentStore` 缓存了 `canonicalize` 后的根路径并持有 `store.lock` 文件句柄、沙箱与运行中游戏进程也绑定了物理路径。因此在设置页更改目录时，`settings::set` **仅将新路径写入 `settings.custom_dir`，绝不改动当前内存中的 `state.directories`**；待下次重启进入 `State::initialize_state`、尚未初始化 `FileWatcher` 与 `ContentStore` 时，由 `DirectoryInfo::move_launcher_directory` 对比 `canonicalize(prev_custom_dir)` 与 `canonicalize(custom_dir)` 触发 **7 步幂等迁移**：
    1. **前置门禁与多根排他锁**：检查不可互为父子目录（`from.starts_with(&to) || to.starts_with(&from)`），查询 `processes` 表校验无任何存活 Minecraft 进程；对 `settings_dir`、`prev_custom_dir`、`destination` 及上次中断遗留 `store_directory_move` 检查点中的所有根目录去重加 `store.lock` 跨进程文件锁。
    2. **目录树扫描与 `protected` 原有文件保护集建档**：仅迁移 `["store", "profiles", "meta", "caches", "icons", "synced-options"]` 六大子目录（自动跳过 `caches/` 下除 `icons` 和 `game-locales` 以外的可重建缓存）；将首次运行前目标路径上**本来就存在的同名文件**持久化记录到 `store_directory_move_protected` 检查点中，承诺绝不覆盖损坏用户原有异构数据；同时通过 `fs4::available_space` 校验目标盘剩余空间 `>= plan.required + 64 MiB`。
    3. **8 并发流式临时文件拷贝与 `mtime` 保留**：`PARALLEL_FILES = 8`，写入同目录 `.modrinth-move-{uuid}.tmp` 边拷边算 SHA512，刷盘后将临时文件 `mtime` 与权限设为与源文件一致，二次核验源文件在拷贝期间大小与 `mtime` 未发生变动后原子 `rename` 到目标位。中断重跑时，非 `protected` 且 `mtime` 一致的已拷文件直接跳过。
    4. **全量回读校验与最多 3 次自愈重拷**：对所有目标文件重新流式计算 SHA512 与源文件比对；不匹配项自动重拷，最多重试 `COPY_ATTEMPTS = 3` 次，仍失败则中止迁移（此时旧目录毫发无损！）。
    5. **跨平台批量持久化刷盘（`flush_path`）**：统一将所有新文件与目录刷入物理介质。
    6. **原子提交点（`rewrite_database_paths`）**：开启 `BEGIN IMMEDIATE` 事务，通过 JSON AST 递归遍历重写 `java_versions`、`instances`、`instance_launch_overrides`、`install_jobs` 中所有落入旧目录前缀的绝对路径（配合 `dunce::simplified` 剥离 Windows `\\?\` 前缀），在同一事务内写入 `store_directory_move_copied = checkpoint`，随后更新 `settings.prev_custom_dir = custom_dir`。**此步之前旧目录是唯一真相源（可随时无损取消）；此步提交后新目录成为唯一真相源。**
    7. **旧目录延迟清理与断点续删**：调用 `finish_app_directory_move` 提交受管内容存储方式并物理删除旧目录的六大子目录，清空所有检查点。若在步骤 7 断电，下次启动 `!moving` 分支调用 `resume_completed_move` 自动续删干净。

* **魔鬼细节 / 隐藏防崩点**：
  1. **Windows 盘符与 UNC 路径前缀的 `\\?\` 混用陷阱**（`move_app_directory.rs:L464-L505 -> strip_directory_prefix`）：`std::fs::canonicalize` 在 Windows 下会返回 `\\?\C:\...`（`Prefix::VerbatimDisk`），而数据库记录常为普通 `C:\...`（`Prefix::Disk`）且盘符大小写可能不一致（`c:` vs `C:`）。标准库 `Path::strip_prefix` 会直接匹配失败导致数据库路径漏改！源码专门针对 `#[cfg(windows)]` 手写 `Component::Prefix` 匹配，将 `Disk(a) | VerbatimDisk(a)` 与 `UNC | VerbatimUNC` 统一按 `eq_ignore_ascii_case` 等价比较，并用 `dunce::simplified` 写回普通路径（防止旧版 JVM 不识别 `\\?\` 路径崩溃）。
  2. **三平台差异化 `fsync` 性能与权限填坑**（`move_app_directory.rs:L246-L263, L331-L364 -> flush_path`）：
     * **Windows**：不能对目录句柄调 `FlushFileBuffers`（直接跳过 `is_dir()`）；且对只读文件调 `OpenOptions::new().write(true).open(path)` 会报 `PermissionDenied`（而无写权限又无法调 `FlushFileBuffers`），因此必须先临时 `set_readonly(false)` -> 以写模式打开并 `sync_all()` -> 再恢复 `readonly(true)`！
     * **macOS**：标准库 `File::sync_all()` 在 macOS 上会触发极其缓慢的 `fcntl(F_FULLFSYNC)` 强制刷空硬盘控制器缓存，数千个 Mod/Assets 逐个调会卡死数分钟。源码在 `#[cfg(unix)]` 下逐文件仅调 `rustix::fs::fsync(&file)`，待全部文件 `fsync` 完毕后，仅在 `#[cfg(target_os = "macos")]` 下对目标根目录执行**唯一一次** `sync_all()`（`F_FULLFSYNC`）！
  3. **Windows 删除含只读 CAS 文件的旧目录树必崩问题**（`move_app_directory.rs:L810-L840 -> remove_migrated_tree`）：Windows 下 `tokio::fs::remove_dir_all` 遇到只读文件会直接失败中断，源码在 `#[cfg(windows)]` 下先显式非递归栈遍历整棵目录树（跳过符号链接防越界），剥离所有普通文件的 `readonly` 属性后再调 `remove_dir_all`。
  4. **软链接重映射与 Windows 无特权自动降级**（`move_app_directory.rs:L138-L170, L391-L433 -> create_link`）：目录内若含符号链接，自动重算相对目标路径；Windows 下 `fs::symlink_file` 若无管理员/开发者模式权限返回 `ERROR_PRIVILEGE_NOT_HELD (1314)` / `PermissionDenied`（`link_unavailable`），无缝降级为 `writable_copy` + `sync_all` + SHA512 二次核验。
  5. **前端可交互自救闭环**：`error.rs:L371-L398` 将迁移失败细分为 `"directory_move_no_space"`、`"directory_move_permission_denied"`、`"directory_move_failed"` 三种错误码；前端据此弹出空间清理重试或一键取消按钮（调用直连 DB 的 `cancel_directory_change`）。

* **MorphCraft 吸纳落位方案**：
  * **落位模块**：`crates/core-storage/src/dir_migrator.rs` + `crates/core-types/src/bootstrap.rs`（Phase 0 基础引导 + Phase 3 完整目录迁移）。
  * **工程演进**：在 `bootstrap.json` 中增加 `pending_dir_move: Option<DirMoveCheckpoint>` 字段，吸纳 Modrinth 的 **“重启期预挂载 7 步幂等迁移 + `dunce` Windows 前缀清洗 + 64 MiB 空间安全垫 + Windows/macOS 差异化 `fsync` + 只读清理”** 机制。

---

### 2. SQLite (`sqlx`) 连接池、WAL 锁冲突规避与双模灾备迁移机制

* **上游源码定位**：
  * `packages/app-lib/src/state/db.rs:L10-L140` -> `connect`, `connect_app_db`, `open_migrated_app_db`, `open_app_db_pool`, `record_current_app_version`, `stale_data_cleanup`
  * `packages/app-lib/src/state/db_backup.rs:L9-L304` -> `maybe_backup_existing_app_db`, `open_read_only_db`, `create_sqlite_snapshot`, `copy_db_files`, `wal_path`, `app_db_backup_dir`
  * `packages/app-lib/src/state/content_store/store.rs:L32-L52` -> `ContentStore::lock_process`

* **核心机制拆解**：
  1. **连接池与 `SqliteConnectOptions` 精确配置**（`db.rs:L58-L72`）：
     * `busy_timeout(Duration::from_secs(30))`：底层 C 级锁等待超时长达 30 秒，容忍极端磁盘抖动。
     * `journal_mode(SqliteJournalMode::Wal)`：开启 WAL 模式实现多读一写并发。
     * `optimize_on_close(true, None)`：连接归还关闭时自动触发 SQLite `PRAGMA optimize`，无需手动维护查询计划统计信息。
     * `create_if_missing(true)`（读写主池）与 `sqlx` 默认开启的 `foreign_keys(true)`。
     * 连接池规模：`max_connections(10)`、`min_connections(1)`、`idle_timeout(Duration::from_secs(120))`。
  2. **四重 `SQLITE_BUSY` 防死锁体系**：
     * **第一重（跨进程物理文件锁）**：在调用 `db::connect` 打开 SQLite **之前**，`State::initialize_state` 先调用 `ContentStore::lock_process(&settings_dir)`（基于 `fs4::tokio::AsyncFileExt::try_lock()` 锁定 `store.lock`，若返回 `TryLockError::WouldBlock` 立即报错拦截多开进程），并将打开的 `File` 句柄托管在 `State.content_store._process_lock` 中贯穿整个进程生命周期（进程崩溃时由 OS 内核自动释放锁，绝无死锁残留文件！）。当 `settings_dir != config_dir` 时，对两个根目录分别加 `store.lock`。
     * **第二重（写事务强制 `BEGIN IMMEDIATE`）**：在 SQLite WAL 模式下，默认的 `DEFERRED` 事务若先执行 `SELECT` 再执行 `INSERT/UPDATE`，当两个连接并发尝试从读快照升级为写锁时，SQLite 为防止快照写偏斜会**跳过 `busy_timeout` 立即抛出 `SQLITE_BUSY`**！`theseus` 在所有多步写事务（如 `db.rs:L119`、`file_changes.rs:L231`、`sync_content_files.rs:L341`、`migration.rs:L333`）中统一使用 **`pool.begin_with("BEGIN IMMEDIATE").await?`**，在开启事务瞬间直接排队拿写锁，令 30 秒 `busy_timeout` 真正生效。
     * **第三重（重度安装任务 DB 信号量削峰）**：`Installs.db_semaphore: Semaphore::new(1)`（`installs.rs:L11, L19`）将后台多实例并发安装任务的数据库密集状态写入串行化，保证前台 UI 查询连接池随时有空闲连接。
  3. **迁移前独立只读快照与损坏库裸文件兜底（`db_backup.rs`）**：
     * 在执行 `sqlx::migrate!().run(&pool)` 前，先用独立单连接 `SqliteConnectOptions::new().read_only(true).create_if_missing(false).busy_timeout(30s)` 打开已有 `app.db`。
     * 若库内含业务表且 `app_metadata` 表中的 `app_version` 与当前 `env!("CARGO_PKG_VERSION")` 不同，则在**独立于数据目录之外**的系统本地目录（`%LOCALAPPDATA%/Modrinth/Backups/app-db/`，支持环境变量 `THESEUS_DB_BACKUP_DIR` 覆盖）创建 `app-db-before-{current}-from-{stored}.db`（重名自动递增 `-2`, `-3` 后缀）。
     * **优先在线热快照**：执行 `VACUUM INTO ?` 生成无碎片、已合并 WAL 的一致性单文件备份。
     * **迁移前后双次孤儿数据清洗**：`open_migrated_app_db` 在 `sqlx::migrate!()` **前后各调一次** `stale_data_cleanup`（先查 `sqlite_master` 确认表存在再清理悬空引用），防止旧版脏数据卡死新版外键迁移脚本。

* **魔鬼细节 / 隐藏防崩点**：
  * **`VACUUM INTO` 失败时的腐损库原始现场抢救**（`db_backup.rs:L101-L159`）：如源码注释所写，当数据库存在页损坏时 `VACUUM INTO` 会失败报错；此时代码自动清理残缺备份文件并关闭只读连接，回退至 `copy_db_files` **按字节原样复制 `app.db` 以及 `app.db-wal`**！注意其 `wal_path` 构造方式：`let mut path = db_path.as_os_str().to_owned(); path.push("-wal");`（直接追加 `OsStr`，避免 `Path::with_extension` 把 `app.db` 错误截断成 `app-wal` 的低级 Bug！）。
  * **版本号文件名净化防路径注入**：`sanitize_version_for_filename` 将旧库 `app_version` 字符串中除 `[A-Za-z0-9._-]` 以外的一切怪异字符折叠为 `-`，防止篡改或损坏的 `app_version` 拼出非法备份文件名。

* **MorphCraft 吸纳落位方案**：
  * **落位模块**：`crates/core-db/src/pool.rs` & `crates/core-db/src/backup.rs`（Phase 0 落地）。
  * **核心规范补充**：
    1. 在 `core-db` 中封装 `begin_write_tx(&pool)` 辅助函数，底层强制调用 `pool.begin_with("BEGIN IMMEDIATE").await`，并在 Clippy / 代码审查规范中**禁止在写事务中使用默认 `pool.begin()`**。
    2. 连接池参数直接对标采用：`Wal` + `foreign_keys(true)` + `busy_timeout(30s)` + `synchronous(Normal)` + `optimize_on_close(true, None)` + `max_connections(10)`。
    3. 引入 `fs4` 对数据目录加 `morphcraft.lock` 非阻塞进程排他锁，并在 `sqlx::migrate!()` 前加入版本比对 `VACUUM INTO` + `.sqlite-wal` 降级双模自动备份（存放在 `launcher_data/backups/db/`）。

---

### 3. 实例级五层并发互斥、文件系统监听防风暴与 Windows 占用锁纵深防护

#### 3.1 实例级五层互斥体系 + `tokio::task_local!` 协程身份豁免（防“安装中点启动”与锁重入死锁）

* **上游源码定位**：
  * `packages/app-lib/src/state/instance_locks.rs:L6-L64` -> `pub(crate) struct InstanceLocks` (`content`, `screenshots`, `shared`, `relink`)
  * `packages/app-lib/src/state/installs.rs:L3-L22` -> `pub(crate) struct Installs` (`admission`, `job_semaphore`, `db_semaphore`)
  * `packages/app-lib/src/install/runner.rs:L53-L84, L489-L630, L2338-L2372` -> `INSTALL_TARGETS`, `reserve_target`, `cancel_jobs_for_instance_deletion`, `lock_instance`
  * `packages/app-lib/src/install/control.rs:L9-L103` -> `tokio::task_local! { pub(crate) static CURRENT_INSTALL: Arc<InstallControl>; }`, `enum Mode`
  * `packages/app-lib/src/api/instance/projects.rs:L493-L518` -> `ensure_installation_content_unlocked`
  * `packages/app-lib/src/launcher/mod.rs:L1003-L1034, L1146-L1152, L1282-L1320` -> `pub async fn launch_minecraft(...)`
  * `packages/app-lib/src/state/content_store/commands/file_changes.rs:L20-L381` -> `struct PendingFileChange`, `ContentStore::prepare_file_change`

* **核心机制拆解**：
  `theseus` 并非用一把粗暴的全局大锁锁死实例，而是设计了**五层职责分明且严格有序的并发原语**：

  ```mermaid
  flowchart TD
      UI_Install["发起整合包安装/更新 (install::runner::start)"] --> L1["第 1 层: Installs.admission 全局准入锁 + INSTALL_TARGETS Weak Mutex try_lock_owned 非阻塞预约"]
      L1 --> L2["第 2 层: lock_instance 获取 InstanceLocks.content + 校验无运行进程 -> DB 置为 MinecraftInstalling / PackInstalling"]
      L2 --> Worker["CURRENT_INSTALL.scope(control, worker) 异步执行下载与落盘"]

      UI_Launch["用户点击启动游戏 (launcher::launch_minecraft)"] --> PreCheck["入口快检: install_stage == Installed 且无运行进程"]
      PreCheck --> Sync["准备参数 & sync_content_files"]
      Sync --> FinalLock["临门双检: 锁 InstanceLocks.content -> 复核 install_stage & ensure_no_pending_recovery -> 锁 ContentStore.files_lock & lease -> recover(instance_id) -> 复核无运行进程 -> spawn 子进程"]

      UI_Mutate["用户在 UI 增删/启停 Mod (api::instance::projects)"] --> Gate{"ensure_installation_content_unlocked:\ninstall_stage 为 Installing 且\n不在 CURRENT_INSTALL task_local 内?"}
      Gate -- "是 (外部并发干扰)" --> Reject["立即报错拒绝: content cannot be changed while installing"]
      Gate -- "否 (空闲 或 安装协程自身调用)" --> MutLock["第 3/4/5 层: 锁 InstanceLocks.content -> ContentStore.files_lock -> FileChangeJournal 持久化变更日志 -> 原子替换文件 -> 提交 DB"]
  ```

  1. **弱引用非阻塞安装目标预约锁（`INSTALL_TARGETS`）**：`HashMap<String, Weak<tokio::sync::Mutex<()>>>` 按 `instance_id` 存放弱引用锁。新安装任务通过 `try_lock_owned()` 非阻塞试探——若该实例已有安装/更新任务在跑，立即返回 `"this instance already has an active install job"`；拿到的 `OwnedMutexGuard<()>` 一路移交给后台异步 Worker 直至安装成功或失败回滚清理彻底结束才 Drop，Drop 后 `Weak` 在下次访问时通过 `retain(|_, l| l.strong_count() > 0)` 自动清理，零内存泄漏。
  2. **`tokio::task_local!` 破除安装任务内部调用的锁重入死锁**：安装任务期间 DB `install_stage` 处于 `MinecraftInstalling | PackInstalling`。外部 UI 若调接口改 Mod 或改实例设置，`ensure_installation_content_unlocked` 检查 `CURRENT_INSTALL.try_with(|_| ()).is_err()` 为真，直接拦截；而安装 Worker 协程自身运行在 `CURRENT_INSTALL` `task_local!` 作用域中，内部复用内容安装函数时自动识别为“自己人”无锁放行！
  3. **`InstallControl` 不可取消提交态（`Mode::Finishing`）**（`install/control.rs:L77-L90`）：任务进入最终 DB 与文件提交阶段前，通过 `send_if_modified` 原子跃迁至 `Mode::Finishing`；此后若用户恰好点击取消或删实例，`control.cancel()` 会拒绝切换并返回 `Err`，确保提交临界区绝不会被半途腰斩留下脏状态；删实例操作 `cancel_jobs_for_instance_deletion` 则在发出取消信号后 `.lock_owned().await` 等待 `target_lock` 彻底释放，并把 `(admission_guard, target_guard)` 一并返回给调用方持有到实例彻底删除为止，封死“刚取消完、删目录前又挤进一个新安装任务”的竞态窗口！
  4. **分域 `InstanceLocks` 与全局严格锁序**：
     * `InstanceLocks` 拆分为 `content`、`screenshots`、`shared`、`relink` 四张 `DashMap<String, Arc<Mutex<()>>>`。获取锁时：**先 `.entry(...).or_insert_with(...).clone()` 拿到 `Arc<Mutex<()>>` 并立即释放 `DashMap` 同步分片锁，再执行 `.lock_owned().await`**（若持着 `DashMap` Ref 跨 `.await` 会直接冻死 Tokio 工作线程！）。
     * 全局任何需要拿多把锁的路径（如 `launch_minecraft`、`remove_instance`、`InstanceContent::lock`、`prepare_instance_update_backup`）100% 遵守固定拓扑锁序：**`synced_options.lock` -> `instance_locks.lock_content(id)` -> `content_store.files_lock` -> `content_store.lease()` (`cleanup_lock.read_owned`)**，从根本上杜绝死锁。
  5. **WAL 式文件变更事务日志（`FileChangeJournal` / `store_operations`）**：单次增删/启停 Mod 时，先在 `BEGIN IMMEDIATE` 事务中将变更前后的 `(relative_path, sha512, present, storage_kind)` 写入 `store_operations` 表，并在 `store_retained_refs` 表以 `owner_kind = 'operation'` 锁定新旧 Blob（`ON DELETE RESTRICT` 外键阻止后台 GC 清理）；物理文件移动/拷贝成功后再在同一 DB 事务中更新 `instance_files` 并删除 `store_operations` 记录。若中途断电或 I/O 报错，`content_store.recover(Some(instance_id))` 在下次操作或启动前精确按 SHA512 校验回滚物理文件。

---

#### 3.2 `FileWatcher` 防自激死循环、批量装包防风暴抑制与句柄释放

* **上游源码定位**：
  * `packages/app-lib/src/state/instances/watcher.rs:L29-L205, L320-L558` -> `struct FileWatcher`, `struct WriteOnlyWatcher`, `is_read_only_access`, `CONTENT_SYNCS`, `queue_content_sync`, `init_watcher`, `watch_instance_folder`, `unwatch_instance_folder`
  * `packages/app-lib/src/state/instances/commands/sync_content_files.rs:L32-L165` -> `sync_instance_content_files`
  * `packages/app-lib/src/state/instances/commands/remove_instance.rs:L7-L53` -> `remove_instance`
  * `packages/app-lib/src/state/content_store/adapters/verified_files.rs:L23-L148` -> `struct VerifiedFiles`, `struct FileStamp`

* **核心机制拆解与魔鬼防崩细节**：
  1. **`WriteOnlyWatcher` 拦截 Linux `inotify` 只读事件死循环**（`watcher.rs:L34-L85`）：Linux `inotify` 默认会对文件打开读取上报 `IN_OPEN` 与 `IN_CLOSE_NOWRITE` 事件。若不加过滤，监听器触发启动器去读 `options.txt` 或扫描 `mods/*.jar` 算哈希，读取动作本身又会触发新的 `notify` 事件，形成永不停歇的 100% CPU 自激死循环！`WriteOnlyWatcher` 包装 `RecommendedWatcher`，在进入 Debouncer 前直接丢弃所有 `EventKind::Access` 中不等于 `AccessKind::Close(AccessMode::Write)` 的只读事件。
  2. **四级防风暴削峰漏斗（应对后台并发解压安装数百个 Mod）**：
     * **第一级（精确子目录注册）**：绝不递归监听整个 `profiles/` 或整个实例根目录（否则游戏运行期高频追加写入 `logs/latest.log` 会打爆事件队列）！`watch_instance_folder` 仅对 `mods`、`resourcepacks`、`shaderpacks`、`datapacks`、`crash-reports`、`saves`、`screenshots`、`config` 注册 `RecursiveMode::Recursive`，对实例根目录仅注册 `NonRecursive`（仅捕获根级 `options.txt`、`servers.dat`、`hotbar.nbt`）。
     * **第二级（1.0 秒 Debouncer + `channel(1)` 背压 + 批次实例去重）**：`notify_debouncer_full` 聚合 1.0 秒内的连续写入，回调内用 `visited_instances` 确保单批次内同一实例最多触发一次 `queue_content_sync`。
     * **第三级（`CONTENT_SYNCS: DashMap<String, bool>` 脏位合并单飞队列）**：每个 `instance_id` 最多只会有一个后台对账协程在跑；执行期间若又有新文件事件涌入，仅将 Map 中的 `bool` 脏标记置为 `true` 并立即返回，当前轮跑完后见脏标记为真再补跑一轮，彻底杜绝并发重扫。
     * **第四级（`install_stage` 安装期静默退避）**：`queue_content_sync` 与 `sync_instance_content_files` 均检查 `instance.install_stage`——只要处于 `MinecraftInstalling | PackInstalling`（整合包正在批量写入数百个文件），对账协程**不执行任何磁盘扫描，直接每 1 秒 `sleep` 轮询等待**，直到整包安装全部完成切换回 `Installed` 后，才执行唯一一次全量同步！
  3. **两阶段锁外哈希预热 + Win32 `FILE_BASIC_INFO.ChangeTime` 防伪造缓存（`sync_content_files.rs` & `verified_files.rs`）**：
     * `sync_instance_content_files` 先短暂加锁拍下目录文件列表快照即**立刻放锁**，在锁外完成新文件的 SHA1 计算与缓存查询，随后二次加锁校验快照签名未变后再入库，防止大文件算哈希阻塞 UI。
     * 针对已受管文件的快速完整性校验，`VerifiedFiles`（4096 容量 LRU）在 Windows 下专门调用 Win32 API `GetFileInformationByHandle`（提取卷序列号 + 64 位 FileIndex）与 `GetFileInformationByHandleEx(..., FileBasicInfo, ...)` 提取 **NTFS 内核级 `ChangeTime`**（并在 FAT32/exFAT 返回 `ChangeTime == 0` 时安全回退不缓存）！即便外部解压工具修改文件内容后恶意调用 `set_modified` 恢复了原有的 `LastWriteTime` 和文件大小，NTFS `ChangeTime` 的变动也能 100% 识破篡改并强制重算 SHA512！
  4. **Windows 删除实例目录前的句柄死锁规避**（`remove_instance.rs:L27-L40`）：在 Windows 上，`ReadDirectoryChangesW` 会持有被监听目录的打开句柄。若直接 `remove_dir_all` 会报目录占用或留下无法访问的僵尸目录（`STATUS_DELETE_PENDING`）。`remove_instance` 严格按 **“先删 DB 行并清理 `InstanceLocks` -> 调用 `unwatch_instance_folder` 卸载所有监听路径释放句柄 -> 最后执行 `io::remove_dir_all`”** 的顺序执行。

---

#### 3.3 Windows 游戏运行期文件占用锁（OS Error 32 `ERROR_SHARING_VIOLATION`）与只读硬链接底层避坑

* **上游源码定位**：
  * `packages/app-lib/src/state/process.rs:L113-L192` -> `running_process_start_times`, `instance_has_running_process`
  * `packages/app-lib/src/state/content_store/adapters/filesystem.rs:L94-L129` -> `pub(crate) async fn remove_instance_file(path: &Path)`
  * `packages/app-lib/src/state/content_store/commands/migration.rs:L125-L373` -> `migrate_instance_copies`, `migrate_file_copy`, `replace_file_copy`
  * `packages/app-lib/src/state/instances/commands/content_mutation.rs:L192-L208` -> 大小写不敏感重名冲突拦截

* **核心机制拆解与超级魔鬼细节**：
  1. **跨启动器重启、防 OS PID 复用的精准存活检测（`instance_has_running_process`）**：
     * 玩家可能启动 Minecraft 后关闭启动器，再重新打开启动器尝试更新/删 Mod（此时内存 `ProcessManager` 为空，但 Windows JVM 进程仍在后台锁死所有 `mods/*.jar`！）。
     * `theseus` 在拉起子进程瞬间将 `(pid, start_time, instance_id)` 写入 SQLite `processes` 表（若写库失败立即 `child.kill()` 保一致性）。检测实例是否运行时，若内存 `ProcessManager` 未命中，则查 `processes` 表并在 `spawn_blocking` 中调用 `sysinfo::System::refresh_processes_specifics(ProcessesToUpdate::Some(&pids), false, ProcessRefreshKind::nothing())`（**定向仅查目标 PID 且不刷 CPU/内存详情，避免全系统进程枚举卡顿调用方互斥锁**），再校验 `started_at.abs_diff(process.start_time) <= 2`（容忍秒级取整误差，同时精准识破电脑重启后其他进程复用了同一 PID 的假阳性并自动清理过期记录）。
  2. **运行期分级拦截与 10 秒延迟队列策略**：
     * **硬拦截类**：启动同一实例第 2 个进程（`launch_minecraft`）、整合包安装/原地更新（`lock_instance`）、更新前备份（`prepare_instance_update_backup`）、删除实例（`remove_instance`）、迁移总数据目录（`move_app_directory`）、修复损坏的全局共享 Blob（`import_file`），检测到运行进程直接报错提示玩家先关闭游戏。
     * **自动延迟退避类（Deferred Operations）**：
       * `sync_content_files` 在 `running == true` 时自动抑制 `reconcile_instance_renames` 与缺失禁用文件的磁盘自愈写操作；
       * `State::init` 派生的 10 秒后台轮询 `migrate_instance_copies` 在锁外拷贝前与加锁替换前**双检 `instance_has_running_process`**，遇到游戏运行（此时替换 `.jar` 必触发 Windows OS Error 32 `ERROR_SHARING_VIOLATION`）立即无损跳过记为 `deferred`，待游戏退出后的下一个 10 秒周期自动无缝完成替换；
       * 600 秒定时 GC `content_store.cleanup` 遇到任意实例运行时，自动跳过 `meta/` 下共享 Libraries / Natives / JRE 的清理。
  3. **【重磅魔鬼细节】Windows NTFS 只读属性（`READONLY`）与 CAS 硬链接的冲突及句柄恢复神技**：
     * **底层陷阱**：在 Windows NTFS 上，`FILE_ATTRIBUTE_READONLY` 存储在底层 **MFT 文件记录（类似 Unix inode）** 上，由所有硬链接共享！当把 `store/blobs/<hash>` 设为 `readonly = true` 并硬链接到 `instances/A/mods/foo.jar` 时：
       ① 在 Windows 上直接调用 `std::fs::remove_file("instances/A/mods/foo.jar")` 删除或覆盖该硬链接，**会直接报错 `PermissionDenied` (OS Error 5)**！
       ② 如果天真地先对 `foo.jar` 执行 `set_readonly(false)` 再 `remove_file("foo.jar")`，那么底层 MFT 记录的只读保护就被永久解除了——**全局 CAS 池中的源文件以及其他所有硬链接实例瞬间全部沦为可写裸奔状态**！
     * **Modrinth 的 Win32 底层解法**（`content_store/adapters/filesystem.rs:L100-L120`）：
       ```rust
       // 仅请求读写属性权限 (不请求 GENERIC_READ/WRITE 数据权限，避开其他只读句柄的共享锁冲突！)
       let file = std::fs::OpenOptions::new()
           .access_mode(FILE_READ_ATTRIBUTES.0 | FILE_WRITE_ATTRIBUTES.0)
           .open(&path)?;
       let original = file.metadata()?.permissions();
       let mut writable = original.clone();
       writable.set_readonly(false);
       file.set_permissions(writable)?;          // 1. 临时解除 MFT 只读以允许 unlink 目录项
       let removed = std::fs::remove_file(path); // 2. 删除实例目录中的硬链接项
       file.set_permissions(original)?;          // 3. 趁 file 句柄仍指向底层 MFT 记录，将存活的 CAS Blob 重新锁回 readonly!
       ```
     * **更深层的架构警示（Modrinth 后期从实例硬链接退回 `Copy` 的教训）**：在 `40db6f53` 中，尽管 `store_instance_files` 表支持 `'reflink' | 'hardlink' | 'copy'`，但 `theseus` 已将 `create_instance_file` 改为默认向实例写入可写 `Copy`，并通过 `migrate_instance_copies` 在后台把旧版硬链接迁回独立 `Copy`（仅将 `store/content/` 作为只读去重缓存/回滚恢复池）。原因在于少量不规范的老旧 Mod 会在运行期尝试往自身 `.jar` 或同路径写数据，遇到只读硬链接会报 `AccessDeniedException` 崩溃。
  4. **大小写不敏感文件系统重名防呆**（`content_mutation.rs:L192-L208`）：安装 Mod 前遍历实例已注册文件，若发现 `registered != relative_path && registered.eq_ignore_ascii_case(relative_path)`（如 `Sodium.jar` vs `sodium.jar`），在 Windows/macOS 上直接覆盖会导致 DB 出现幽灵双记录，源码直接前置拦截报错。

* **MorphCraft 吸纳落位方案**：
  * **落位模块**：
    * `crates/core-launcher/src/instance_mutex.rs` & `process_tracker.rs`（Phase 0 / Phase 1）：实现分域 `InstanceLocks`、弱引用安装预约锁、`tokio::task_local! { static CURRENT_TASK_SCOPE }` 锁豁免机制，以及 SQLite `running_processes (pid, start_time, instance_id)` 防 PID 复用存活追踪器。
    * `crates/core-storage/src/cas.rs` & `watcher.rs`（Phase 3）：
      1. **针对 Windows NTFS 只读硬链接陷阱的强化落地**：MorphCraft 主打同盘硬链接秒建实例（核心壁垒 1），因此**必须移植并封装上述 Win32 `FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES` 句柄级“解只读 -> Unlink -> 恢复底层 CAS Blob 只读”原语**作为 `core-storage::unlink_cas_entry(path)` 的唯一标准删除接口！同时在实例设置（极客模式）提供单实例/单文件 `link_mode = 'copy'` 兼容开关，若崩溃诊断引擎（Phase 5）捕获到奇葩 Mod 因 `mods/*.jar` 只读抛 `AccessDeniedException`，可提供 `[一键将该 Mod 转为独立可写副本并重启]` 的 `FixAction`！
      2. **运行期 Mod 变更策略**：在 `core-storage` 中前置调用 `instance_has_running_process`——若玩家在游戏运行期于启动器内点击“添加/禁用/删除/更新 Mod”，不要直接硬闯触发 Windows OS Error 32 报错，而是**支持写入 SQLite `pending_instance_mutations` 延迟变更队列并在 UI 温和提示“游戏运行中，变更已加入队列，将在游戏退出后自动应用”**（由进程退出回调 `sequential_process_manager` 立即消费执行）！
      3. **`FileWatcher` 全套防风暴机制**：完整采纳 `WriteOnlyWatcher` + `1.0s` 防抖 + `DashMap<InstanceId, bool>` 脏位合并单飞队列 + 安装/快照回滚期静默抑制 + 删实例前必先 `unwatch`。

---

### 4. 两阶段目录模型、SQLite `JSONB` 缓存与引用树 GC（对比 MorphCraft `bootstrap.json`）

* **上游源码定位**：
  * `packages/app-lib/src/state/dirs.rs:L10-L250` -> `struct DirectoryInfo`
  * `packages/app-lib/src/state/cache.rs:L23-L485, L930-L1335, L2250-L2345` -> `enum CacheValueType`, `enum CacheValue`, `struct CachedEntry`, `file_modified_at_ns`, `file_hash_cache_key`, `purge_long_expired`
  * `packages/app-lib/src/state/runtime_cache.rs:L16-L300` -> `struct RuntimeStorage`, `struct References`
  * `packages/app-lib/migrations/20260910120000_shared-content-store.sql:L1-L37` -> `store_blobs`, `store_instance_files`, `store_retained_refs`, `store_operations`

* **核心机制拆解与架构对比**：
  1. **`DirectoryInfo` 两阶段目录模型 vs MorphCraft `bootstrap.json` 方案深度对比**：

     | 维度 | Modrinth App (`DirectoryInfo`) | MorphCraft (`SPECIFICATION.md` 4.1 `bootstrap.json`) | 对比结论与融合策略 |
     | :--- | :--- | :--- | :--- |
     | **第一阶段引导定位** | `THESEUS_CONFIG_DIR` 环境变量 -> 系统固定 `%APPDATA%/ModrinthApp` (`settings_dir`) | 检查 `.exe` 同级 `portable.flag` / `./launcher_data/`（非 `Program Files` 默认便携优先） -> 回退 `%APPDATA%/MorphCraft` | **MorphCraft 更契合国内生态**（原生免配置单目录绿色便携）。 |
     | **核心数据库 (`db.sqlite`) 存放位置** | **永远固定在 `settings_dir` (C 盘)**，仅把 `store/`、`profiles/`、`meta/` 迁往 `config_dir` | 引导目录仅留极简 `bootstrap.json`，`db.sqlite` 随 `custom_data_dir` 一起存放在大容量数据盘 | **各有优劣，需互补融合**：Modrinth 在目标移动硬盘拔出时仍能连上 C 盘 DB；但重装系统格 C 盘会导致 D 盘实例全部丢失 DB 元数据！MorphCraft 让 `db.sqlite` 随数据目录走可实现**整盘拷走/重装系统 100% 零丢数据**，只需在 `bootstrap.json` 层做好“目标盘不可达时退回引导弹窗提示挂载或切回默认目录”即可兼得两者之长。 |
     | **窗口创建前早期配置** | 放入 SQLite `settings` 表（读配置前需异步拉起连接池与迁移） | `bootstrap.json` 直接提供早期代理、禁用 WebView GPU 加速开关 | **MorphCraft 更优**（解决低配核显/老驱动机器 WebView2 首屏硬件加速黑屏崩溃，必须在建窗口前同步读取）。 |

  2. **SQLite `JSONB` 强类型多级缓存与离线韧性（`cache.rs`）**：
     * **反 `#[serde(untagged)]` 污染设计**（`cache.rs:L222-L259`）：`cache` 表用 SQLite 原生二进制 `JSONB` 列存储序列化数据，通过显式 `data_type` 列路由反序列化目标结构体，严禁使用 `#[serde(untagged)]` 防止结构相近的枚举变体串型误解析。
     * **`StaleWhileRevalidate` + 7 天过期保留离线兜底**：缓存逻辑过期（搜索 10min、项目 30min、文件哈希 30d、整合包清单 100y）后**不立即删除**，先秒回旧数据并在后台通过 `api_semaphore` 按 `MAX_REQUEST_SIZE = 800` 分批静默刷新；定时清理 `purge_long_expired` 仅清除过期超 **7 天（`EXPIRED_CACHE_RETENTION_SECS`）** 的非单例条目，永久保留 `MinecraftManifest` / `Loaders` / `GameVersions` 等单例缓存供断网离线启动！
     * **`.disabled` 别名零开销命中与 1970 年前负时间戳安全编码**（`cache.rs:L448-L473, L843-L868`）：`FileHash` 缓存键为 `v2-{size}-{modified_at_ns}-{canonical_path}`，同时注册 `alias = "{key}.disabled"`，玩家启停 Mod 无需重算哈希；`file_modified_at_ns` 将早于 `1970-01-01` 的奇葩 Jar 修改时间转为负 `i64` 后按位重解释为 `u64`，杜绝截断归零引发的哈希缓存碰撞。
  3. **关系型外键引用钉住（`store_retained_refs`）与 Forge `processors` 运行时目录树保护**：
     * **无 `ref_count` 漂移的 CAS 引用模型**（`20260910120000_shared-content-store.sql`）：不维护极易因并发异常失步的整数 `ref_count` 列，而是通过 `store_instance_files (blob_sha512 REFERENCES store_blobs ON DELETE RESTRICT)` + **`store_retained_refs (owner_kind, owner_id, blob_sha512 REFERENCES store_blobs ON DELETE RESTRICT)`** 双表外键约束！无论是正在执行的文件事务（`owner_kind = 'operation'`）还是回滚快照（`owner_kind = 'rollback'`），都在数据库引擎层通过 `ON DELETE RESTRICT` 死死钉住 Blob，GC 绝不可能误删快照依赖的历史 Mod 文件！
     * **Forge/NeoForge `processors` 派生库防误删**（`runtime_cache.rs:L256-L263`）：扫描 `meta/libraries/` 清理未引用库时，只要检测到某实例版本包含非空 `processors`（安装期字节码修补会生成未在 `version.json` 声明的修补 Jar），立即将整棵 `libraries/` 目录树标记为受保护，彻底杜绝空间清理把 Forge/NeoForge 实例洗坏！

---

### 5. Stage 1-A 对 MorphCraft 架构规范（`SPECIFICATION.md`）的反向补充建议汇总

> 以下发现将在 Pre-Phase 结束时统一汇入 `docs/research/00_SYNTHESIS_PLAN.md` 并修订 `SPECIFICATION.md`：

1. **【核心数据库 Schema 重大加固（修订 `SPECIFICATION.md` 4.3 节）】**：
   * **废弃易失步的手工 `cas_blobs.ref_count` 整数列，新增 `cas_blob_retentions` 引用钉住表 + `ON DELETE RESTRICT` 外键**：
     * 当前 `SPECIFICATION.md` 4.3 节中，`instance_snapshots` 仅把历史文件清单序列化在 `manifest_json TEXT` 中，与 `cas_blobs` 无外键关联——一旦玩家在当前实例删掉某 Mod 并执行空间清理（GC），该 Blob 会因 `ref_count == 0` 被物理删除，直接导致“时间机器快照回滚”找不到历史 Blob 而崩溃！
     * **修订方案**：
       ① `instance_files.blob_sha256` 增加 `FOREIGN KEY (blob_sha256) REFERENCES cas_blobs(sha256) ON DELETE RESTRICT`；
       ② 新增 **`cas_blob_retentions (owner_kind TEXT NOT NULL, owner_id TEXT NOT NULL, blob_sha256 TEXT NOT NULL REFERENCES cas_blobs(sha256) ON DELETE RESTRICT, PRIMARY KEY (owner_kind, owner_id, blob_sha256))`**——打快照（`owner_kind = 'snapshot'`）或执行未提交文件事务（`owner_kind = 'tx_journal'`）时自动插入钉住记录，删除过期快照或事务结束时级联释放；GC 仅清理既不在 `instance_files` 也不在 `cas_blob_retentions` 且入库满 60 秒的孤立 Blob！
   * **新增 `running_processes` 跨重启进程追踪表**：`CREATE TABLE running_processes (pid INTEGER PRIMARY KEY, start_time INTEGER NOT NULL, instance_id TEXT NOT NULL REFERENCES instances(id) ON DELETE CASCADE)`，配合 `sysinfo` 定向 PID 刷新与 `|actual_start - recorded_start| <= 2s` 防 PID 复用校验。
   * **新增 `fs_operation_journals` 崩溃安全文件变更日志表**与 **`pending_instance_mutations` 游戏运行期延迟变更队列表**。
   * **新增 `http_metadata_cache` (`JSONB` + `expires_at` + `retained_until`) 表**：支撑 MCIM / Modrinth / BMCLAPI 元数据 `StaleWhileRevalidate` 与 7 天断网离线启动兜底。

2. **【Crate 接口与并发规范增补】**：
   * `crates/core-db`：强制写事务走 `begin_immediate()`；集成迁移前版本感知 `VACUUM INTO` + `.sqlite-wal` 裸拷双模自动备份；启动前通过 `fs4` 锁定 `morphcraft.lock` 阻断同数据目录多开写坏数据库。
   * `crates/core-storage`：在 Windows 下封装基于 `FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES` 句柄的 `unlink_readonly_hardlink()`，解决删除单个实例硬链接时 `PermissionDenied` 或意外剥离全局 CAS Blob 只读属性的致命隐患；实现 `RuntimeStorage` GC 时对含 `processors` 的 Forge/NeoForge 实例保护派生库产物。
   * `crates/core-launcher` & `src-tauri`：落地三信号量物理隔离（`download_sem` / `disk_io_sem` / `ui_api_sem`）、分域 `InstanceLocks` + 全局固定锁序规范、以及 `tokio::task_local!` 安装协程锁豁免机制。

3. **【许可证合规与 `THIRD_PARTY_NOTICES.md` 预登记清单】**：
   * 若在 `GPL-3.0` 兼容框架下参考或改写上述机制，须在 `THIRD_PARTY_NOTICES.md` 登记：
     * 上游项目：`Modrinth App (theseus)` — `https://github.com/modrinth/code` (Commit `40db6f53103793ff08b8b725e09094a7091bba91`)
     * 版权声明：`Copyright (c) 2020-2025 Rinth, Inc.`
     * 协议类型：`GPL-3.0-only`（须在 `00_SYNTHESIS_PLAN.md` 中确认是将 MorphCraft 协议对齐为兼容声明，还是采用纯自研代码实现上述状态机架构）。


---

## Stage 1-B：异步任务树、IPC 节流通信与中途取消回滚机制

### 0. 本切片核心模块拓扑与双轨任务演进全景

在 `40db6f53` 版本中，`theseus` 内部实际上并存着**新旧两代异步进度与任务通信架构**——早期的轻量级内存瞬态进度条（`EventState` / `LoadingBar`）已退居启动器自更新、数据目录迁移等全局单步工具场景；而所有涉及实例创建、整合包安装/导入/原地更新、加载器安装的复杂流程，已全面升级为 **SQLite 持久化多阶段状态机（`InstallJob`）+ Tauri v2 `Channel<InvokeResponseBody>` + `Postcard` 二进制裸流推送**：

```text
packages/app-lib/
├── Cargo.toml                        # 三正交 Feature 解耦: tauri (postcard+tauri) | cli (indicatif) | export-ts (ts-rs+postcard-bindgen)
└── src/
    ├── bin/export_app_events.rs      # 构建期导出 AppEvent TypeScript 类型与 Postcard JS 二进制解码器
    ├── event/
    │   ├── mod.rs                    # EventState 单例 (RwLock<Channel> + DashMap<Uuid, LoadingBar>)、LoadingBarId Drop、Postcard UTF-8 补丁
    │   └── emit.rs                   # emit_loading (>0.5% 位移阈值节流)、loading_join! 宏、loading_try_for_each_concurrent 并发取消流
    ├── util/
    │   ├── fetch.rs                  # read_file_response / read_memory_response Chunk 流进度回调、DownloadedFile (Arc<TempPath>)、FetchFence 熔断器与 120RPM 限流器
    │   └── content_hash.rs           # temporary_file、256KiB 缓冲 InspectReader 边拷边算 SHA-512
    └── install/
        ├── mod.rs                    # #![deny(clippy::large_futures)] 栈溢出红线声明
        ├── model.rs                  # 13 阶段 InstallPhaseId、主副双计数器 InstallProgress、InstallCleanup 清理策略
        ├── events.rs                 # InstallProgressReporter (750ms 时间窗 + 25 文件步长复合节流)
        ├── control.rs                # InstallControl 四态机 (Running/Paused/Canceling/Finishing) + download_step 有偏抢占中断器
        ├── store.rs                  # SQLite install_jobs / install_job_requests 分表存储 + LIVE_JOBS 内存热进度分离
        ├── runner.rs                 # 任务调度器、update_live_content_progress 防 DB 自死锁、失败终态化与回滚编排
        ├── recovery.rs               # 断电重启恢复、scoped_paths 按需范围备份 (跳过健康 CAS 文件与 saves/)、孤儿 install_stage 自愈
        └── diagnostics.rs            # #[inline(never)] Box::pin 状态机帧隔离器与一键脱敏诊断报告生成

apps/
├── app/src/                          # 【Tauri v2 壳层】
│   ├── main.rs                       # initialize_state 命令绑定全局二进制 Channel、窗口初始化
│   ├── updater_impl.rs               # 自更新流式 Chunk -> LoadingBar 桥接
│   └── api/{install,utils,files}.rs  # 任务控制命令暴露、单命令级 Channel + CancellationToken (监听 WindowEvent::Destroyed 自动取消)
└── app-frontend/src/                 # 【Vue 3 前端消费层】
    ├── providers/setup/
    │   ├── app-events.ts             # Channel<ArrayBuffer> 监听器与异步事件派发总线
    │   └── app-event-codec.ts        # Postcard 二进制解码与 TS 结构归一化胶水层
    ├── app/shell/title-bar/action-bar.vue # 旧版 LoadingBar 消费端 (暴露 Pull-on-Notify 无序号回拉导致的 99% 幽灵进度条竞态隐患!)
    └── components/ui/download-manager/
        ├── use-download-manager.ts   # 新版任务中心 (revision 版本号 + refreshRequest 代数锁 + dismissedJobs 墓碑集防乱序)
        ├── install-job-progress.ts   # 13 阶段权重映射表与 Math.max 单调不回退总进度钳制器
        └── download-transfer.ts      # EMA 指数平滑网速/ETA 计算器 (自动识别 total 动态扩容重置基线)
```

---

### 1. 异步任务进度模型、动态扩容与 HTTP Chunk 多级节流机制

#### 1.1 双轨进度数据结构、并发锁粒度与动态扩容（`LoadingBar` vs `InstallJob`）

* **上游源码定位**：
  * `packages/app-lib/src/event/mod.rs:L20-L92, L196-L318` -> `static EVENT_STATE`, `pub struct EventState`, `pub struct LoadingBar`, `pub struct LoadingBarId`, `pub enum LoadingBarType`
  * `packages/app-lib/src/event/emit.rs:L50-L157, L287-L406` -> `init_loading`, `emit_loading`, `macro_rules! loading_join`, `loading_try_for_each_concurrent`
  * `packages/app-lib/src/install/model.rs:L24-L108, L527-L619, L801-L826` -> `pub struct InstallJobState`, `pub enum InstallPhaseId`, `pub struct InstallProgress`, `pub struct InstallProgressSecondary`, `pub struct InstallJobSnapshot`
  * `packages/app-lib/src/install/store.rs:L109-L173` -> `static LIVE_JOBS: LazyLock<Mutex<HashMap<Uuid, LiveJob>>>`, `update_live_progress`
  * `packages/app-lib/src/launcher/download.rs:L44-L130, L478-L535` -> `pub struct MinecraftDownloadProgress`, `MinecraftDownloadProgress::add_total`
  * `packages/app-lib/src/api/pack/install_mrpack.rs:L61-L130, L740-L895` -> `struct ModpackContentInstallContext`

* **核心机制拆解**：
  1. **第一轨：扁平分片式 `LoadingBar` 与 `DashMap` + `parking_lot::RwLock` 锁设计**：
     * `EventState` 全局单例使用 `DashMap<Uuid, LoadingBar>` 存储活跃进度条，不同任务更新各自 `Uuid` 时仅锁定对应 `DashMap` 分片（Shard），无全局互斥锁争用；而底层的 `event_channel` 则包裹在 **`parking_lot::RwLock<Channel<InvokeResponseBody>>`** 中——正常高频调用 `send()` 仅拿共享读锁（`.read()`），仅当开发期前端页面热重载（`F5`）重新调用 `initialize_state` 传入新 `Channel` 时，才短暂获取写锁（`*state.event_channel.write() = event_channel`，见 `event/mod.rs:L46`）无缝热替换通道！
     * **无树指针的编译期权重切分**：`LoadingBar` 本身是扁平结构体（`total: f64`, `current: f64`, `last_sent: f64`），没有 `parent_id` 树状嵌套指针。遇到复合流程时，调用方手工分配 `total = 100.0`，通过 `loading_join!` 宏或 `loading_try_for_each_concurrent` 将子阶段额度（如 `download_minecraft_inner` 中 `assets_index = 5.0`、`client = 9.0`、`assets = 40.0`、`libraries = 40.0`，若含 Forge `processors` 则将后两者降为 `25.0`）按 `sub_total / num_futs as f64` 均摊累加进同一个 `LoadingBarId`。
  2. **第二轨：13 阶段主副双计数器 `InstallJob` + `LIVE_JOBS` 冷热分离架构**：
     * 扁平 `f64` 进度条在复杂整合包安装中暴露出三大痛点：手工魔法浮点数极易漏算导致总和不为 `100.0`、文件个数与字节流量无法同时展示、高频进度写库会锁死 SQLite。新版 `InstallJob` 将任务拆解为三层结构：
       * **阶段层（`InstallPhaseId`）**：显式定义 `PreparingInstance`、`DownloadingPackFile`、`DownloadingContent`、`ExtractingOverrides`、`PreparingJava`、`DownloadingMinecraft`、`RunningLoaderProcessors`、`Finalizing`、`RollingBack` 等 13 个强类型阶段。
       * **主副双计数器层（`InstallProgress`）**：在并发下载整合包数百个 Mod 时（`install_mrpack.rs:L75-L129, L863-L888`），主计数器 `current / total` 记录**已完成文件数**（由无锁 `content_progress: AtomicU64` 驱动），副计数器 `secondary` 记录**实时总字节进度** = `已完成文件落盘字节 (content_bytes_progress: AtomicU64)` + `正在并发下载中的活跃分片已收字节之和 (active_download_bytes: Mutex<HashMap<String, u64>>)`。
       * **冷热存储分离（`LIVE_JOBS`）**：`install_jobs` 表与可能高达数 MB 的 `install_job_requests` 请求参数物理分表（任务成功或取消后立即 `DELETE FROM install_job_requests` 回收空间，`store.rs:L266-L286`）。运行期高频字节跳动绝不写 SQLite，而是更新进程内存 `LIVE_JOBS` 哈希表中的缓存快照（`store::update_live_progress`）直接推送 IPC；仅在**阶段切换（`phase_started`）或产生关键审计事件**时才执行 `UPDATE install_jobs` 落盘。
  3. **未知总量动态扩容（`add_total`）与前端单调钳制配合**：
     * 下载原版 Minecraft 时，在拉取并解析 `assets/indexes/<id>.json` 之前，根本无法预知数千个散碎音频/语言 Asset 文件的总字节数。`MinecraftDownloadProgress`（`launcher/download.rs:L53-L83, L482-L518`）先以已知的 `Client Jar + Libraries + AssetIndex` 缺失字节初始化 `total: AtomicU64`；待 `download_assets_index` 完成后，调用 **`progress.add_total(missing_asset_bytes(...))`** 原子扩容 `total` 并强制立即发射一次事件。
     * 动态扩容会导致单阶段内的 `current / total` 百分比瞬间大幅回退（例如从 `95%` 跌回 `3%`）。为防止 UI 总进度条出现诡异的“倒退闪烁”以及网速计算出负数：
       * 前端 `createInstallJobProgressTracker`（`install-job-progress.ts:L16-L88`）按任务类型维护阶段权重表（如整合包 `downloading_content` 占 `60%`、`extracting_overrides` 占 `7%`、`downloading_minecraft` 占 `14%`），并用 **`progress = Math.max(progress, Math.min(0.99, (completedWeight + weight * fraction) / 100))`** 强制保证总进度条严格单调不回退且未彻底成功前最高停在 `99%`；
       * 前端测速器 `createDownloadTransferTracker`（`download-transfer.ts:L35-L45`）专门判断 **`previous.total !== progress.total || progress.current < previous.current`**，一旦检测到 `add_total` 动态扩容或失败重试引起的字节回退，立即丢弃旧采样基线（重置 `rate: null`），待满 `250ms` 后重新采用 `0.6 * old_rate + 0.4 * instant_rate`（5 秒无数据归零）平滑计算网速与 ETA。

* **魔鬼细节 / 隐藏防崩点**：
  * **【致命死锁规避】并发子任务 `Paused` 撞上 SQLite `BEGIN IMMEDIATE` 的同任务自死锁**（`install/runner.rs:L2430-L2465 -> update_live_content_progress` 源码注释深度揭秘）：当同一异步任务内通过 `FuturesUnordered` 并发安装多个内容文件时，子协程 A 可能刚开启 `BEGIN IMMEDIATE` 拿到 SQLite 唯一写锁就被暂停或挂起；此时若子协程 B 的进度回调尝试调用 `store::update_state` 写数据库，就会在同一 Tokio 任务内死等子协程 A 释放写锁，而子协程 A 因同一任务未推进永远无法 `COMMIT`，最终必卡满 30 秒 `busy_timeout` 报错 `"database is locked"` 炸毁整场安装！因此并发内容下载期间的进度上报必须走纯内存 `update_live_content_progress`，严禁触碰 SQLite 与控制检查点！

---

#### 1.2 HTTP Chunk 流字节增量上报与多级节流公式剖析（位移阈值 vs 时间窗口）

* **上游源码定位**：
  * `packages/app-lib/src/util/fetch.rs:L572-L606, L632-L674` -> `read_file_response`, `read_memory_response`
  * `packages/app-lib/src/event/emit.rs:L105-L157` -> `emit_loading`
  * `packages/app-lib/src/install/events.rs:L12-L13, L125-L198` -> `PROGRESS_EMIT_INTERVAL`, `CONTENT_PROGRESS_EMIT_STEPS`, `InstallProgressReporter::update_with_events`, `InstallProgressReporterState::should_emit`
  * `packages/app-lib/src/launcher/download.rs:L42, L95-L115, L159-L214` -> `MINECRAFT_DOWNLOAD_PROGRESS_MIN_BYTES`, `MinecraftDownloadProgress::emit_if_needed`, `fetch_minecraft_file`
  * `packages/app-lib/src/api/pack/install_mrpack.rs:L443-L458, L838-L893, L1116-L1146` -> 整合包下载与解压字节门控闭包

* **核心机制拆解**：
  在底层 `fetch.rs` 的 `read_file_response` 中，`reqwest::Response::bytes_stream()` 每吐出一个 TCP/TLS 数据块（通常 `4 KiB ~ 16 KiB`），都会落盘、喂给 `ContentHasher`（SHA-512）并调用一次 `progress(size, total)`。为防止每秒数万个 Chunk 塞爆异步锁与 WebView IPC，`theseus` 演进出了两代截然不同的节流公式：

  1. **旧版 `LoadingBar`：纯比例位移阈值节流（Delta Threshold Throttling）**
     * **精确公式**（`event/emit.rs:L117-L119`）：
       $$\text{display\_frac} = \frac{\text{current}}{\text{total}}, \quad |\text{display\_frac} - \text{last\_sent}| > 0.005$$
       其中 `last_sent` 初始化为 `-1.0`（确保 `init_loading` 时的 `0.0` 首帧必发），此后总进度每变化 **`0.5%`** 发射一次 IPC 事件（单进度条生命周期上限约 200 次；当 `display_frac >= 1.0` 时约定发送 `fraction: None` 代表完成）。
     * **致命缺陷**：
       * **慢网假死感**：下载 2 GB 整合包或大文件时，`0.5%` 等于 **10 MB**。若国内玩家直连海外源网速仅 `200 KB/s`，进度条会**整整 50 秒纹丝不动**，玩家极易误判启动器死机而强杀进程！
       * **快网瞬时风暴**：千兆带宽下 0.5 秒下完小文件，或 10 个独立 `LoadingBar` 并发工作时，会在极短时间内瞬时倾泻上千个 IPC 包，缺乏全局频率上限。

  2. **新版 `InstallJob`：“单流字节门控 + 任务级时间窗/步长”双级复合节流（Hybrid Delta + Time-Window Throttling）**
     * **第 1 级（Chunk 闭包字节位移门控，消除高频堆分配与锁竞争）**：
       在 `install_mrpack.rs:L839`、`launcher/download.rs:L103`、`api/jre.rs:L503` 及 Zip 流式解压（`256 KiB` 读缓冲）中，全部前置统一门控公式：
       $$\text{min\_delta} = \max\left(\left\lfloor\frac{\text{file\_or\_phase\_total}}{200}\right\rfloor,\ 256\ \text{KiB}\right)$$
       当 `downloaded < total && downloaded - last_reported < min_delta` 时，直接返回空栈常量 `Box::pin(async { Ok(()) })`（不克隆 `Arc`/`String`，不去抢 `active_download_bytes` 或 `InstallProgressReporter` 的 `tokio::sync::Mutex`！）。这意味着海量 `< 256 KiB` 的 MC 散碎 Assets 和小配置文件在 Chunk 循环中途 **0 次** 触发状态同步，仅在文件收尾时汇总上报 1 次！
     * **第 2 级（任务级 `InstallProgressReporterState::should_emit` 复合门控，`install/events.rs:L12-L13, L165-L188`）**：
       即便通过了第 1 级门控进入 Reporter，仍须满足以下条件之一才真正执行 `Postcard` 序列化并推送 Tauri `Channel`：
       * 阶段发生切换（`phase_started`）、处于不定长等待态（`progress.is_none()`）或进度已满（`current >= total`）；
       * 处于 `DownloadingContent` 阶段且**已完成文件数较上次推送新增 `>= 25` 个**（`CONTENT_PROGRESS_EMIT_STEPS = 25`）；
       * **距离上次推送已满 `750ms`**（`PROGRESS_EMIT_INTERVAL = Duration::from_millis(750)`，约 `1.33 Hz`）。
     * *注：独立工具流采用更短的纯时间窗节流——如 `debug_info.rs:L595` 诊断包压缩为 `200ms`（5Hz），`apps/app/src/api/files.rs:L186` 本地文件直传为 `100ms`（10Hz）。*

* **魔鬼细节 / 隐藏防崩点**：
  * **HTTP `Content-Length` 与清单声明体积不一致的补偿防呆**（`launcher/download.rs:L207-L212` & `acquire_content.rs:L54-L62`）：CDN 开启动态压缩或元数据存在偏差时，流式读取结束后的累计 `downloaded` 可能小于预估 `expected_size`，导致总进度永远差一点到不了 `100%`（或反之超出 `total`）。`fetch_minecraft_file` 在下载校验成功后显式补齐差额 `progress.add_bytes(expected_size.saturating_sub(downloaded))`，并在发射端统一用 `current.min(total)` 封顶防溢出；`ContentStore` 则在 SHA-512 校验严格一致的前提下容忍 `expected_size != download.size`，打 `warn!` 日志并修正采用真实落盘大小。
  * **防假冒域名窃取鉴权 Token + 双层 API 熔断限流器**（`util/fetch.rs:L59-L335, L918-L926`）：
    * `is_modrinth_cdn_url` 严格用 `url::Url::parse` 校验 `scheme == "https" && domain == Some("cdn.modrinth.com")`，源码注释专门指出这是为了防止恶意整合包构造 `https://cdn.modrinth.com.example.com/...` 钓鱼直链骗走用户的 `Authorization` 凭据！
    * 内置 `governor` 令牌桶限流（`120 RPM + 50 Burst`）并附带 **10 秒迟滞恢复垫（`API_RATE_LIMIT_RECOVERY_SIZE = 20` units hysteresis）** 防止额度耗尽边缘高频抖动；外加按 API 路由隔离的 `FetchFence` 断路器（3 分钟窗口内连续 4 次 `5xx` 即触发 `2~5min -> 4~10min -> 6~15min` 带随机抖动的阶梯熔断），在安装协程 `CURRENT_INSTALL` 内遇到本地限流且剩余等待 `<= 30s` 时自动**先 `drop(permit)` 释放并发连接信号量再 `sleep(retry_after)`**（`fetch.rs:L980-L999`），绝不占着茅坑等限流！

---

### 2. Tauri 桥接层解耦、`Postcard` 二进制通道与“乱序幽灵进度条”深度核查

#### 2.1 三 Feature 纯净解耦与 `Channel<InvokeResponseBody>` 二进制直推架构

* **上游源码定位**：
  * `packages/app-lib/Cargo.toml:L146-L149` -> `[features] cli / export-ts / tauri`
  * `packages/app-lib/src/event/mod.rs:L74-L82, L111-L194` -> `EventState::send`, `pub enum AppEvent`, `export_app_event_bindings`, `fix_postcard_javascript_utf8`
  * `apps/app/src/main.rs:L27-L58` -> `#[tauri::command] async fn initialize_state(app: AppHandle, events: Channel<InvokeResponseBody>)`
  * `apps/app-frontend/src/providers/setup/app-events.ts:L14-L64` -> `setupAppEventsProvider`
  * `apps/app-frontend/src/providers/setup/app-event-codec.ts:L194-L236` -> `decodeAppEvent(payload: ArrayBuffer)`

* **核心机制拆解**：
  1. **`app-lib` 零 Tauri 强耦合设计**：`theseus` 核心库将 `tauri` 与 `postcard` 设为可选依赖（`#[cfg(feature = "tauri")]`）。关闭该 Feature 并开启 `cli` Feature 时，`init_loading` / `emit_loading` / `LoadingBarId::drop` 自动编译对接终端 `indicatif::ProgressBar`（`CLI_PROGRESS_BAR_TOTAL = 1000`），使整套下载、安装、启动核心引擎可在无 GUI 服务器或集成测试中直接运行。
  2. **彻底弃用 `AppHandle::emit` JSON 全局广播，改用单条 `Channel` 推 `InvokeResponseBody::Raw` 二进制帧**：
     * 传统 Tauri `app.emit("event", payload)` 会将 Rust 结构体序列化为 JSON 字符串，再拼装成 JS 代码通过 WebView `eval` 广播给所有窗口，高频事件下 JSON 序列化 + UTF-16 转码 + 主线程 `JSON.parse` 开销巨大。
     * Modrinth 在前端根组件 `App.vue:L857` 挂载时实例化一个全局 `new Channel<ArrayBuffer>(...)`，通过 `invoke('initialize_state', { events })` 注入 Rust `EventState`。后端所有 12 类事件统一收敛为单一枚举 `AppEvent`，调用 `postcard::to_allocvec(&event)` 编码为极紧凑的变长二进制字节流，装入 **`InvokeResponseBody::Raw(payload)`** 直达前端 `ArrayBuffer`（Tauri v2 对 `Raw` 走原生二进制 IPC 通道，零 JSON 开销）。

* **魔鬼细节 / 隐藏防崩点**：
  * **【惊天大坑预警】`postcard-bindgen` 非 ASCII 中文乱码与参数栈溢出猴子补丁**（`packages/app-lib/src/event/mod.rs:L180-L194 -> fix_postcard_javascript_utf8`）：
    `postcard-bindgen` 自动生成的 JS 字符串解码函数竟然是 `String.fromCharCode(...str)`！这存在**双重致命 Bug**：
    1. 它把 UTF-8 多字节序列逐字节当作 Latin-1 / UTF-16 码点，只要实例名、整合包名或游戏日志里出现**任何一个中文字符或 Emoji**，前端收到的全都是乱码；
    2. 当单条崩溃堆栈字符串超过 ~65,536 字节时，JS `...str` 展开调用栈直接炸出 `RangeError: Maximum call stack size exceeded`！
    Modrinth 被迫在代码生成脚本末尾硬写了一段源码文本替换（Monkey-Patch），将其替换为 `new TextDecoder().decode(new Uint8Array(...))`，并且还在前端额外维护了 236 行手工归一化胶水代码 `app-event-codec.ts`（处理 `bigint -> number`、`undefined -> null` 与枚举 Tag 结构差异）。

---

#### 2.2 【重点核查】前端高频事件消费与“乱序 IPC 幽灵进度条”真凭实据解剖

* **上游源码定位**：
  * **旧版幽灵进度条案发现场**：
    * `packages/app-lib/src/event/mod.rs:L213-L250` -> `impl Drop for LoadingBarId`（同步 `Drop` 内 `tokio::spawn` 异步移除与完成通知）
    * `packages/app-lib/src/event/emit.rs:L105-L157` -> `pub fn emit_loading`（当前线程同步直接 `event_state.send`）
    * `apps/app-frontend/src/providers/setup/app-events.ts:L42-L53` -> `void Promise.resolve().then(() => handler(event.payload))`
    * `apps/app-frontend/src/app/shell/title-bar/action-bar.vue:L439-L498` -> `async function refreshLoadingBars()` & `useAppEvent('loading', ...)`
  * **新版 `InstallJob` 防乱序体系与日志批处理**：
    * `apps/app-frontend/src/components/ui/download-manager/use-download-manager.ts:L127-L137, L399-L483` -> `applyJobUpdate`, `refresh`, `runJobAction`, `dismiss`
    * `apps/app-frontend/src/helpers/install.ts:L379-L417` -> `wait_for_install_job`（对称后端 `install/runner.rs:L217-L239 -> wait_for_job`）
    * `apps/app-frontend/src/composables/use-instance-metadata-refresh.ts:L21-L57` -> `queueRefresh` 单飞合并队列
    * `packages/app-lib/src/state/process.rs:L892-L934` & `packages/ui/src/composables/server-console.ts:L53-L329` -> `ColumnarRingBuffer(500_000)` + `300ms` 批量日志刷新

* **核心机制与乱序幽灵进度条真相拆解**：
  逐行比对后端事件发射与前端两套消费代码后，我们在源码中**完整抓获了旧版 `LoadingBar` 产生“永久 99% 幽灵进度条”的精确竞态链路**，以及新版 `useDownloadManager` 为消灭该问题专门构建的三重防线：

  ```mermaid
  sequenceDiagram
      participant Worker as Rust 业务线程
      participant Spawn as Drop tokio::spawn 协程
      participant Bus as 前端 app-events.ts
      participant Vue as action-bar.vue (无请求序号锁!)
      participant Backend as Rust IPC Commands

      Worker->>Bus: 1. 同步 emit_loading 发送 99% 事件
      Worker->>Spawn: 2. 函数结束 Drop LoadingBarId -> tokio::spawn
      Bus->>Vue: 触发 refreshLoadingBars() [请求 A] (void 并发不等待!)
      Vue->>Backend: 请求 A: await progress_bars_list() -> 返回 [bar: 99%]
      Spawn->>Backend: 3. 异步协程终于被调度: loading_bars.remove()
      Spawn->>Bus: 4. 发送 Completed (fraction: None) 事件
      Vue->>Backend: 请求 A: await getInstances([id]) (耗时 DB/反序列化挂起中...)
      Bus->>Vue: 触发 refreshLoadingBars() [请求 B] (与请求 A 并发重入!)
      Vue->>Backend: 请求 B: await progress_bars_list() -> 返回 {} (空!)
      Note over Vue: 请求 B 因列表为空跳过 getInstances() 率先跑完!<br/>置 currentLoadingBars = [] 并关闭进度通知弹窗
      Backend-->>Vue: 5. 慢速的 [请求 A] getInstances() 终于返回!
      Note over Vue: 请求 A 无版本号校验，直接执行:<br/>currentLoadingBars.value = [99% bar]<br/>重新打开弹窗! 此后永远不再有新事件 -> 99% 幽灵进度条永久卡死!
  ```

  1. **旧版 `LoadingBar` 的双重乱序缺陷（反面教材）**：
     * **后端同步发送 vs 异步 `Drop` 竞态**：`emit_loading` 在业务线程**同步**调用 `event_state.send(99%)`；而 `LoadingBarId::drop` 因无法 `.await`，调用了 **`tokio::spawn(async move { loading_bars.remove(...); event_state.send(Completed); })`**。高负载下 Tokio 调度延迟会导致业务命令早已 `Ok` 返回甚至触发了后续事件，而 `DashMap` 里的进度条还没被删掉；甚至在多线程并发 `emit_loading` 与 `Drop` 时，两个线程脱离锁保护后调用 `event_channel.read().send(...)` 的先后顺序完全不受保障！
     * **前端无代数锁的并发重入覆盖（`action-bar.vue:L439-L498`）**：`app-events.ts:L48` 以 `void Promise.resolve().then(...)` 并发触发异步监听器，而 `action-bar.vue` 收到 `'loading'` 后不读 payload，而是反向回拉 `await progress_bars_list()` + `await getInstances(...)`。因为完全没加请求序号校验，空列表快请求（Req B）比带实例查询的非空慢请求（Req A）先结束，随后 Req A 返回将 `currentLoadingBars.value` 覆盖回 `99%`，制造出永不消失的幽灵进度条！

  2. **新版 `useDownloadManager` 的三重防乱序护栏（及一处秒级时间戳隐患）**：
     Modrinth 在重写 `use-download-manager.ts` 时针对性地引入了三项并发控制：
     * **护栏一：本地单调 `revision` + `runJobAction` 事件优先裁决（`L476-L483`）**：点击暂停/取消发起异步 `invoke` 前记录 `const before = revision`；当 `invoke` 返回旧快照时，若等待期间 `Channel` 已收到该任务的新推送使 `(revisions.get(id) ?? 0) > before`，**直接丢弃命令返回值**，防止慢速 RPC 响应把已变成 `Canceled` 的状态回退成 `Canceling`！
     * **护栏二：`refreshRequest` 请求代数锁 + `startedAtRevision` 水位线合并（`L409-L445`）**：全量拉取 `install_job_list` 时递增 `const request = ++refreshRequest`，过期响应直接丢弃；合并列表时若某任务在拉取期间通过 `Channel` 收到了新事件（`revisions.get(id) > startedAtRevision`），保留内存新快照拒绝被旧列表覆盖。
     * **护栏三：`dismissedJobs` 墓碑集合（`L127, L400, L528`）**：用户点关闭移除任务时写入 `dismissedJobs: Set<string>`，此后任何在途晚到的 `install_job` IPC 事件在入口第一行即被墓碑集拦截，彻底杜绝已关闭卡片“诈尸”。
     * **【仍存的细微漏洞】整秒级 `modified` 时间戳精度不足**：`applyJobUpdate` (`L401`) 试图用 `if (previous && previous.modified > job.modified) return` 过滤乱序推送；但后端 `install/store.rs:L202, L439` 存储的 `modified` 是**整秒级 Unix 时间戳**（`Utc::now().timestamp()`），且内存热更新 `store::update_live_progress` (`store.rs:L159-L173`) **根本未刷新 `snapshot.modified`**！因此在同一秒内高频发出的进度包与终态包具有完全相同的 `modified` 字符串，仅靠时间戳无法拦截同秒乱序，**必须在后端引入全局严格递增的 `seq: u64` 序号才能实现数学级严密防乱序**！

  3. **`Subscribe-then-Recheck` 双检等待原语与高频日志/列表批处理**：
     * **零丢包终态等待**：前端 `wait_for_install_job`（`helpers/install.ts:L379-L417`）在首次 `install_job_get` 未完成时，**先注册 `events.on('install_job', resolveJob)`，紧接着立刻再发一次 `install_job_get(jobId).then(resolveJob)`**（后端 `runner.rs:L217-L239` 同样使用 `tokio::sync::Notify` 的 `notified.as_mut().enable()` 先登记唤醒位再查 SQLite），彻底封死“查库与订阅之间任务恰好结束”的永久死等窗口。
     * **高频事件前端节流**：对 `instance` 变更事件，`useInstanceMetadataRefresh` 用布尔脏位单飞队列合并连续刷新；对游戏实时 `log` 事件，虽然**后端 `process.rs:L903, L920` 存在每行日志裸发一次 IPC 的性能隐患**，但前端 `server-console.ts` 使用 **`ColumnarRingBuffer(500_000)`**（将文本数组与 `Uint8Array` 日志级别分列存储，50 万行省下 ~20MB 对象头开销）+ **`300ms` `setTimeout` 批量刷入 Vue `shallowRef` 并手动 `triggerRef`** + `groupContinuations` 跨线程异常堆栈自动归组，保住了渲染帧率。

---

### 3. 任务中途取消（Cancellation）、半成品原子清理与崩溃恢复（Rollback & Recovery）

#### 3.1 `InstallControl` 四态协作取消机、流式 `download_step` 断流与阻塞解压反向熔断

* **上游源码定位**：
  * `packages/app-lib/src/install/control.rs:L9-L188` -> `CURRENT_INSTALL`, `enum Mode`, `struct InstallControl`, `download_step`
  * `packages/app-lib/src/util/fetch.rs:L580-L595, L975-L1005, L1035-L1048` -> HTTP 信号量、限流睡眠、请求握手与 `bytes_stream().next()` 全链路接入 `download_step`
  * `packages/app-lib/src/event/emit.rs:L349-L392` -> `loading_try_for_each_concurrent` 有偏 `select!` 停派机制
  * `packages/app-lib/src/api/pack/install_mrpack.rs:L201-L265, L468-L508` -> `MrpackZipReader::extract_entry` (`mpsc::channel(1)` 阻塞解压线程反向断流)
  * `packages/app-lib/src/install/mod.rs:L1-L4` & `diagnostics.rs:L19-L44` -> `#![deny(clippy::large_futures)]`, `#[inline(never)] fn install_step`
  * `apps/app/src/api/utils.rs:L20-L43, L207-L261` & `apps/app/src/api/files.rs:L19-L48` -> `WindowEvent::Destroyed` 自动触发 `CancellationToken::cancel()`

* **核心机制拆解**：
  1. **四态控制机（`Running <-> Paused -> Canceling | Finishing`）**：
     * `InstallControl` 基于单个轻量级 `tokio::sync::watch::Sender<Mode>` 构建，通过 `tokio::task_local! { static CURRENT_INSTALL }` 隐式贯穿整个异步调用栈，无需给上百个底层下载/IO 工具函数逐一手工添加 `cancel_token` 参数！
     * **零 CPU 消耗原生暂停（`Mode::Paused`）**：任何调用 `control.checkpoint().await?` 的协程遇到 `Paused` 时直接挂起在 `mode.changed().await` 上，不轮询、不耗 CPU，恢复时瞬间唤醒。
     * **有偏抢占式 HTTP 流秒断（`download_step`）**：
       `fetch.rs` 将等待网络并发信号量、429 退避 `sleep`、HTTP 连接建立以及 **`response.bytes_stream()` 的每一次 `stream.next()`** 全部包入 `download_step(future)`。内部通过 `tokio::select! { biased; () = control.canceled() => Err(canceled()), output = future => ... }` 监听——用户点击取消瞬间，`control.canceled()` 以最高优先级立即胜出，直接 **Drop 正在读取的 `reqwest::Response` 流**（底层立即关闭 HTTP 流停止接收后续网络包），同时 `loading_try_for_each_concurrent` 捕获错误后立即停止向 `FuturesUnordered` 派发剩余待下载文件！
     * **同步阻塞 Zip 解压流的 `mpsc::channel(1)` 背压断流巧思**（`install_mrpack.rs:L232-L264`）：
       `zip::ZipArchive` 是同步阻塞库，必须在 `tokio::task::spawn_blocking` 线程池中运行，而 `tokio::select!` 无法直接强杀正在跑的 OS 阻塞线程。Modrinth 用容量为 `1` 的有界通道连接阻塞解压循环与异步主任务：阻塞线程每解压写出 `256 KiB` 缓冲块就调用 `sender.blocking_send(bytes)`；异步侧 `receiver.recv().await` 收到后触发进度上报并执行 `control::checkpoint(job_id)`。一旦用户点取消，异步侧立即返回 `Err` 并 **Drop `receiver`**，阻塞线程在下一个 `256 KiB` 块调用 `blocking_send` 时立即拿到 `Err` 并中止解压退出线程！
     * **不可取消的最终提交屏障（`Mode::Finishing`）**：当所有文件就绪、准备写库将实例标为 `Installed` 前，`run_job_inner` 调用 `control.finish_work().await?` 原子切换至 `Mode::Finishing`（前端取消按钮同步置灰 `can_cancel = false`），杜绝提交事务执行一半被腰斩导致 DB 与磁盘状态分裂。
  2. **多窗口销毁联动取消**：对于不入 SQLite 的轻量导出/上传任务（`DebugInfoExports`、`LocalUploads`、`ExternalSaveSessions`），Tauri 壳层在插件 `on_event` 钩子中监听 `tauri::WindowEvent::Destroyed`，按 `window_label` 自动触发对应 `tokio_util::sync::CancellationToken::cancel()`，防止关窗后后台幽灵线程继续狂写磁盘。

* **魔鬼细节 / 隐藏防崩点**：
  * **【防异步被取消后阻塞线程“幽灵落盘”】**（`install_mrpack.rs:L258-L263`）：注意 `MrpackZipReader::extract_entry` 中，`extract_zip_entry` 在 `spawn_blocking` 内只负责把数据写进 `NamedTempFile` 并返回 `(TempPath, size, hash)`，而**真正的原子重命名 `temporary.persist(&destination)` 被严格留在异步主协程中 `task.await??` 之后执行**！源码注释一针见血：`// Keep publication in this task so cancellation cannot detach a pending rename`——若把 `persist` 写在 `spawn_blocking` 里，当异步主任务刚被取消脱离时，尚未收到断流信号的阻塞线程可能会把最后一个文件偷偷 `rename` 写进正在回滚清理的实例目录！
  * **【Windows 线程栈溢出防崩红线】`#![deny(clippy::large_futures)]`**（`install/mod.rs:L4`, `control.rs:L168`, `diagnostics.rs:L19`）：复杂的整合包安装状态机嵌套十余层 `async fn`，若直接内联组合再加上 `download_step` 的 `tokio::select!` 包装，单个顶层 `Future` 体积可膨胀至数十上百 KB，在 Windows 默认栈空间下极易触发无任何 Panic 日志的 **`STATUS_STACK_OVERFLOW` 进程闪退**！Modrinth 全局强制开启 `#![deny(clippy::large_futures)]`，在每个大阶段入口使用 `#[inline(never)]` + `Box::pin` 隔离栈帧，并在 `download_step` 入口先 `let future = Box::pin(future);` 再进 `select!`。

---

#### 3.2 半成品临时文件零残留（RAII `TempPath`）与实例级崩溃恢复（Rollback & Recovery）

* **上游源码定位**：
  * `packages/app-lib/src/util/fetch.rs:L389-L485, L572-L606` -> `pub struct DownloadedFile`, `enum DownloadedFilePath`, `read_file_response`
  * `packages/app-lib/src/state/content_store/commands/acquire_content.rs:L17-L148` -> `ContentStore::get_or_download_file`, `save_staged_file`
  * `packages/app-lib/src/state/content_store/adapters/filesystem.rs:L170-L279` -> `stage_file`, `create_instance_file`, `remove_abandoned_staging`
  * `packages/app-lib/src/install/runner.rs:L1097-L1170, L2150-L2318` -> `terminalize_failed_job_inner`, `prepare_existing_rollback`, `prepare_update_backup`, `update_backup_scope`
  * `packages/app-lib/src/install/recovery.rs:L47-L380, L636-L890` -> `prepare_instance_update_backup`, `recover_unrecorded_instance_update_backup`, `restore_instance_update`, `recover_interrupted_jobs`, `recover_orphaned_install_stages`, `apply_cleanup`

* **核心机制拆解**：
  1. **微观文件级零残留：`Staging + RAII TempPath + Sync + Atomic Persist`**：
     * 所有网络下载分片（`store/staging/.tmpXXXXXX`）、Zip 条目解压（目标同目录 `.tmpXXXXXX`）与实例文件拷贝（`.modrinth-{uuid}.tmp`），**100% 先写入临时文件，绝不直接原地打开目标路径覆盖写入**（`install_mrpack.rs:L1626-L1680` 专门通过单元测试验证损坏压缩包或进度中途取消时原目标文件完好无损）。
     * 下载对象由 `DownloadedFilePath::Temporary(Arc<tempfile::TempPath>)` 托管：一旦中途点击取消或网络断开，栈展开触发 `TempPath::drop`，**由 Rust RAII 自动调用操作系统 `unlink` 瞬间删除未下完的分片**；唯有流读取完毕、SHA-512 / SHA-1 校验匹配且 `file.sync_all()` 落盘后，才调用 `into_staged()` -> `temporary.persist(&destination)` 原子转正入库。
     * 若遭遇断电或任务管理器强杀（`TerminateProcess` / `SIGKILL` 跳过 `Drop`），下次启动及定时 GC 时 `remove_abandoned_staging(&self.staging)`（`filesystem.rs:L266-L279`）会自动扫除 `staging/` 目录下所有遗留的 `.tmp*` 半成品文件。
  2. **宏观实例级原子回滚与跨重启 `Recovery` 状态机**：
     无论是在运行期点击取消/报错（触发 `terminalize_failed_job`），还是在安装途中直接强杀窗口重启（触发 `State::init` 阶段二在 `FileWatcher` 启动前同步执行的 `recover_interrupted_jobs`，扫描所有 `status IN ('queued', 'running')` 的未决任务），均统一执行 `recovery::apply_cleanup`：
     * **策略 A — 新建实例 / 新导入整合包（`InstallCleanup::DeleteNewInstance`）**：
       建库拿到 `instance_id` 后即刻持久化进 `install_jobs`。一旦中途取消或强杀中断，`apply_cleanup` 调用 `remove_instance(instance_id, state)` 级联删除 SQLite 实例记录、卸载目录监听句柄并递归抹除整个半成品实例目录，向前端广播 `InstancePayloadType::Removed`。若系用户主动取消则置为 `Canceled` 并清理请求参数；**若系强杀关闭（`Interrupted { reason: AppClosed }`），在干净删掉半成品残骸的同时保留 `install_job_requests`，让玩家重启后在下载中心看到“因应用关闭中断”并可一键点击 `Retry` 从头干净重装**！
     * **策略 B — 已有实例原地更新整合包 / 批量更新 Mod（`InstallCleanup::RestoreExistingInstance`）**：
       * **极速零冗余的范围备份（`update_backup_scope` + CAS 外键钉住）**：更新开始前，先静态解析新旧整合包清单提取本次唯一可能变动的 `scoped_paths`（`outermost_paths` 合并顶层相对路径，**天然彻底排除数 GB 的 `saves/` 玩家存档与截图目录**！）；接着扫描范围内的受管文件——只要该文件完好且存在于全局 `ContentStore` 中，就**跳过不复制一字节物理文件**，仅调用 `content_store.retain("rollback", &job_id, &retained_sha512s)` 在 `store_retained_refs` 表用外键锁死旧版 Blob 防 GC 回收，物理上仅将 `config/`、`options.txt` 等非 CAS 文件备份至 `caches/install-backups/<job_id>/instance/` 并落盘 `rollback.json`。
       * **精确还原与“回滚失败隔离锁（`needs_recovery`）”**：取消或中断重启时，`restore_instance_update` 按 `scoped_paths` 清理升级写了一半的脏目录、拷回 `config/`、从 `ContentStore` 恢复旧版 Mod 清单并在单个 `BEGIN IMMEDIATE` 事务中还原全部实例元数据与原 `install_stage`。万一回滚自身因文件被外部锁死而报错，记录 `rollback_error` 令 `job.needs_recovery() == true`——此时 `ensure_no_pending_recovery` 会严密拦截对该实例的一切启动、改 Mod 与关闭报错卡片操作，直至玩家关闭占用程序点击 `Retry` 先行跑通 `apply_cleanup` 修复一致为止，绝不允许带着半新半旧撕裂状态的实例启动毁档！

* **魔鬼细节 / 隐藏防崩点**：
  * **备份写完但未记入 DB 瞬间断电的“孤儿备份缝合”**（`recovery.rs:L211-L250 -> recover_unrecorded_instance_update_backup`）：若 `prepare_instance_update_backup` 刚写完磁盘备份与 `retain` 引用，还没来得及执行 `store::update_state` 把 `staging_dir` 写进 `install_jobs` 就断电，重启后 `recover_unrecorded_instance_update_backup` 会按确定性路径 `install_backups_dir/<job_id>/rollback.json` 主动嗅探：若 JSON 反序列化完整有效则自动认领回滚；若 JSON 写了一半损坏则物理删掉残缺目录并 `release("rollback", job_id)` 释放 CAS 钉住锁，封死最后一处断电泄漏死角！
  * **孤儿 `install_stage` 全局兜底自愈**（`recovery.rs:L656-L699 -> recover_orphaned_install_stages`）：在所有中断任务回滚完毕后，额外全表巡检一次 `instances`——凡是仍处于 `MinecraftInstalling | PackInstalling` 但既无活跃 `install_job` 又无存活游戏进程的孤儿实例，自动重置回 `NotInstalled`，永不出现“实例永久卡在安装中无法点击”的死锁假死。

---

### 4. MorphCraft 吸纳落位方案：上游节流 vs 20Hz 定时快照 + 单调递增 `seq` 最优融合架构

#### 4.1 架构横向深度对比（为什么不能照搬上游，而要取长补短？）

对照 `SPECIFICATION.md` 第 2.1 节（`tauri-specta`）、第 4.4 节（`task_bus.rs` 20Hz 异步任务总线）及 **Phase 0 DoD（并发 3000 个虚假文件下载子任务平滑渲染总进度、速率与一键取消，UI 零卡顿）**：

| 核心维度 | Modrinth 旧版 `LoadingBar` | Modrinth 新版 `InstallJob` (`40db6f53`) | MorphCraft 融合设计 (`core-types` + `task_bus.rs`) |
| :--- | :--- | :--- | :--- |
| **任务层级模型** | 扁平单层 `f64`，靠手工硬编码 `25.0 / 40.0` 切分额度 | 固定两层：`13 阶段枚举` + `主(文件数)/副(字节)` 双计数器 | **真正支持树状父子聚合（`RootTask -> Phase/Group -> LeafSubTask`）+ 阶段权重单调钳制 + `add_total` 动态扩容** |
| **Chunk 热路径同步开销** | 每次 `>0.5%` 抢 `DashMap` 分片写锁并同步推 IPC | 每次 `max(total/200, 256KiB)` `Box::pin` 抢 `tokio::sync::Mutex` | **纯栈累加（`64 KiB` 门控）-> 无锁 `AtomicU64::fetch_add(Relaxed)` 向上冒泡 + `dirty_gen.fetch_add(1, Release)`，下载工作线程 0 锁、0 堆分配、0 IPC！** |
| **IPC 节流发射机制** | 业务线程被动按 `0.5%` 位移发射（慢网 50 秒不动，快网瞬发） | 业务协程内被动 `750ms (1.33Hz)` 或 `25 文件` 发射（动画顿挫感明显） | **独立后台协程固定 `50ms (20Hz)` `MissedTickBehavior::Skip` 主动采样脏节点，单帧批量合并推送（Batch Snapshot），兼顾电竞级丝滑动画与恒定极低 IPC 频率！** |
| **序列化与强类型契约** | `Postcard` 二进制 + 手写 236 行 JS 解码胶水 + UTF-8 猴子补丁 | 同左 | **`tauri-specta` 自动生成强类型 `bindings.ts` + `tauri::ipc::Channel<TaskBusEvent>`**（因 20Hz 批量推送每秒最多 20 帧，JSON 体积仅数 KB，零胶水代码且 100% 杜绝中文 UTF-8 乱码与栈溢出！） |
| **防乱序与防幽灵进度条** | **严重缺陷**：`Drop` 内 `tokio::spawn` + 前端无序号回拉导致 **99% 幽灵进度条永久卡死** | 前端加了 `revision` + `refreshRequest` + `dismissedJobs`，但后端仅整秒级 `modified` 时间戳 | **后端全局原子 `seq: u64` 严格单调递增水位线**（同时注入 `Channel` 推送帧与 `list_tasks` 查询响应）+ **严禁在 `Drop` 中异步发 IPC** + **前端 `seq <= lastSeq` 铁律拦截 & 墓碑集** |
| **实时网速 / ETA 计算** | 无 | 前端按 `750ms+` 稀疏采样做 EMA | **Rust `task_bus` 20Hz 精确时间窗环形采样计算 EMA 速率与 ETA**（遇 `add_total` 扩容自动重置基线），直接随快照下发前端零计算渲染 |
| **实时游戏日志通道** | 后端每行裸发 1 次 `AppEvent::Log`（刷屏易塞爆 IPC），靠前端 300ms 缓冲 | 同左 | **Rust `core-launcher` 侧前置 `33ms (30Hz) / 256 行` 环形缓冲成批推送 `Channel<LogBatchFrame>`** + 前端列式环形缓冲与 `@tanstack/react-virtual` |

---

#### 4.2 具体代码落位与核心 Rust 类型签名设计（Phase 0 直接可落地蓝图）

1. **`crates/core-types/src/task.rs`（100% 纯 Rust 无 Tauri 依赖，供所有 `core-*` 业务 Crate 与 CLI 使用）**：
   * 吸纳 Modrinth 的 **`TaskControl` 四态机（`Running / Paused / Canceling / Finishing`）**、**`tokio::task_local!` 隐式上下文传播**、**`download_step` 有偏 `select!` 流中断器** 以及 **无锁原子进度树**：
   ```rust
   // crates/core-types/src/task.rs
   use std::sync::{Arc, atomic::{AtomicU64, AtomicU8, Ordering}};
   use tokio::sync::watch;
   use tokio_util::sync::CancellationToken;
   use uuid::Uuid;

   #[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, specta::Type)]
   #[serde(rename_all = "snake_case")]
   pub enum TaskStatus {
       Queued,
       Running,
       Paused,
       Canceling,
       Finishing,   // 吸纳 Modrinth 临界区保护态：进入最终 DB/原子提交后拒绝一切 Cancel 请求
       Succeeded,
       Failed,
       Canceled,
       Interrupted, // 上次启动器强杀/断电中断，已完成半成品回滚，支持一键 Retry
   }

   /// 下载/解压热路径无锁计数器（支撑 3000+ 并发子任务零锁争用更新）
   pub struct TaskCounters {
       pub completed_items: AtomicU64,
       pub total_items: AtomicU64,
       pub transferred_bytes: AtomicU64,
       pub total_bytes: AtomicU64,     // 支持 fetch_add 动态扩容 (如解析完 assets_index 后追加字节)
       pub baseline_epoch: AtomicU64,  // 动态扩容或重试回退时 +1，通知 20Hz 采样器重置网速基线
       pub dirty_gen: AtomicU64,       // 任何状态或计数器变动时 fetch_add(1, Release)
   }

   /// 单流栈上 64KiB 累加门控器（吸纳 Modrinth min_delta 思想，但零 Mutex、零 Box::pin 堆分配）
   pub struct StreamByteAccumulator<'a> {
       node: &'a TaskNode,
       unflushed: u64,
   }
   impl<'a> StreamByteAccumulator<'a> {
       const FLUSH_THRESHOLD: u64 = 64 * 1024; // 64 KiB 刷一次原子变量
       #[inline]
       pub fn record_chunk(&mut self, len: u64) {
           self.unflushed += len;
           if self.unflushed >= Self::FLUSH_THRESHOLD {
               self.flush();
           }
       }
       #[inline]
       pub fn flush(&mut self) {
           if self.unflushed > 0 {
               self.node.add_bytes_propagate(std::mem::take(&mut self.unflushed));
           }
       }
   }
   impl Drop for StreamByteAccumulator<'_> {
       fn drop(&mut self) { self.flush(); }
   }

   /// 四态协作控制句柄：结合 CancellationToken 秒断底层流 + watch::Sender 原生零 CPU 暂停与 Finishing 保护
   pub struct TaskControl {
       mode: watch::Sender<TaskStatus>,
       cancel_token: CancellationToken, // 进入 Canceling 时同步触发 cancel_token.cancel()
   }
   ```
   * **严禁在 `Drop` 中 `tokio::spawn` 发事件**：定义 `TaskScopeGuard`，若业务协程未显式调用 `complete()` / `fail()` 而因 Panic 或提前 `?` 退出，`Drop` **仅同步执行原子状态标记**（将 `Running` CAS 置为 `Failed/Canceled` 并 `dirty_gen.fetch_add(1, Release)`），绝不自行移除节点或直接写 IPC——统一交由 20Hz 采样协程在下一帧有序观测终态、分配单调递增 `seq` 推送终态帧后再归档清理！

2. **`src-tauri/src/task_bus.rs`（Tauri v2 壳层 20Hz 聚合推送与 `seq` 严格保序总线）**：
   * 使用 `parking_lot::RwLock<Option<tauri::ipc::Channel<TaskBusFrame>>>` 保存前端通道（完美支持开发期或异常恢复时前端重连替换 `Channel`）。
   * 维护全局唯一原子序号 `static GLOBAL_BUS_SEQ: AtomicU64 = AtomicU64::new(1);`：
   ```rust
   // src-tauri/src/task_bus.rs
   #[derive(Clone, serde::Serialize, specta::Type)]
   #[serde(tag = "kind", rename_all = "snake_case")]
   pub enum TaskBusFrame {
       /// 前端握手注册 Channel 时立即推送一次全量快照
       FullSync {
           seq: u64,
           tasks: Vec<TaskSnapshotDto>,
       },
       /// 20Hz (每 50ms) 定时协程仅在存在 dirty_gen 变更节点时推送增量批次
       DeltaBatch {
           seq: u64,
           updated: Vec<TaskSnapshotDto>,
           dismissed_ids: Vec<String>,
       },
   }
   ```
   * **前后端闭环防幽灵进度条协议（`src/stores/taskStore.ts`）**：
     1. 前端启动调用 `subscribe_task_bus(channel)`，后端在写锁内绑定 `Channel` 并同步下发 `FullSync { seq, tasks }`，从根源消除“先查列表再订阅”的漏事件窗口。
     2. 任何用户操作命令（`pause_task`、`cancel_task`、`dismiss_task`）返回或 `list_tasks` 主动查询均携带同一个 `GLOBAL_BUS_SEQ` 生成的 `seq`；前端 Store 对每个 `task_id` 记录 `lastSeq`，**凡 `incoming.seq <= task.lastSeq` 一律无条件丢弃**，配合 `dismissedTombstones` 集合，从数学上 100% 根治乱序覆盖与 99% 幽灵进度条！
     3. 窗口级瞬态任务（如诊断包导出）在 `src-tauri` 层监听 `WindowEvent::Destroyed` 自动触发 `cancel_token.cancel()`。

3. **持久化安装任务与半成品回滚落位（`crates/core-db` + `crates/core-installer` + `crates/core-storage`）**：
   * **微观 I/O 铁律**：在 `core-net`（下载）与 `core-storage`（解压/拷贝）中统一封装 `StagingTempFile`（基于 `tempfile::NamedTempFile::new_in(staging_dir)`），强制校验 Hash + `sync_all()` 后**在异步主任务侧执行 `persist()`**（严禁在 `spawn_blocking` 内脱离异步取消控制执行 `rename`！）；启动期自动清扫 `store/caches/staging/` 下残留的 `.tmp*`。
   * **阻塞解压断流标准模式**：所有 `zip` / `tar.zst` 阻塞流式解压统一采用 `mpsc::channel(1)`（每 `256 KiB` 回传进度并检查 `CancellationToken`），取消瞬间 Drop `receiver` 令阻塞解压线程在 1 个 Chunk 内干净退出。
   * **宏观崩溃恢复与 Phase 3 CAS 快照联动**：
     * 在 `core-db` 新增 `install_jobs` 持久化表（分离大请求 JSON，热进度走内存 `TaskRegistry` 绝不在并发子任务持锁期写 DB）；
     * 新建实例类任务绑定 `CleanupPolicy::DeleteNewInstance`，中途取消或断电重启在 `State::init` 恢复屏障期彻底删除半成品实例（断电中断置为 `Interrupted` 支持一键重试）；
     * 已有实例升级类任务绑定 `CleanupPolicy::RestoreSnapshot { snapshot_id, scoped_paths }`——直接复用 MorphCraft Phase 3 的 **CAS 快照引擎（`cas_blob_retentions` 零拷贝外键钉住旧版 Mod + 仅对 `scoped_paths` 内的 `config/` 打轻量 `.tar.zst` 归档，严格排除 `saves/`）**，使升级取消回滚比 Modrinth 的目录树逐文件拷贝还要快一个数量级！
     * 全工程复杂安装器 Crate（`core-installer`、`core-modplatform`）顶部启用 `#![warn(clippy::large_futures)]`，在阶段入口用 `Box::pin` 阻断巨型状态机栈帧膨胀。

---

### 5. Stage 1-B 对 MorphCraft 架构规范（`SPECIFICATION.md`）的反向补充建议汇总

> 以下增补项将随 Stage 1-A 成果一并在 Pre-Phase 收官时汇入 `docs/research/00_SYNTHESIS_PLAN.md`：

1. **【数据库 Schema 补充（扩充 `SPECIFICATION.md` 4.3 节）】**：
   * **新增 `install_jobs` 与 `install_job_requests` 持久化长任务表**：记录跨阶段重度变更任务（新建实例、导入/升级整合包、安装复合加载器）的 `status` (`queued | running | succeeded | failed | canceled | interrupted`)、`phase`、`cleanup_policy_json`（关联 `DeleteNewInstance` 或 Phase 3 `instance_snapshots.id`）及 `rollback_error`；结合 `instances.install_stage` 列（`'installed' | 'installing' | 'needs_recovery'`），实现强杀/断电重启后的无残留自动回滚、孤儿 `installing` 状态自愈与失败隔离保护。

2. **【异步任务总线协议细化（升级 `SPECIFICATION.md` 4.4 节 `task_bus.rs`）】**：
   * 明确规定 **`64 KiB` 栈累加 -> `AtomicU64` 无锁冒泡 -> `50ms (20Hz)` 后台脏采样批量推送 `tauri::ipc::Channel<TaskBusFrame>`** 三级流水线；
   * 强制引入全局原子单调递增 **`seq: u64`** 水位线、**`Finishing` 不可取消提交临界态**、以及**禁止在 `Drop` 中异步发射 IPC 事件**三大铁律，彻底免疫前端乱序幽灵进度条；
   * 新增独立的实时游戏日志批处理通道规范（`core-launcher` Rust 侧 `33ms / 256 行` 成批推送 + 前端列式环形缓冲 + 跨线程堆栈续行归组），避免 Mod 报错刷屏打爆 IPC。

3. **【工程安全与编译红线补充（扩充 `SPECIFICATION.md` 第 6 节）】**：
   * 在 `core-installer` / `core-modplatform` / `core-launcher` 开启 `#![warn(clippy::large_futures)]`（阈值建议 `16384` bytes），大型阶段边界与 `tokio::select!` 取消包装器内部强制 `Box::pin`，防范 Windows 工作线程栈溢出闪退；
   * 规范 `spawn_blocking` 同步解压任务的取消协议（`mpsc::channel(1)` 背压断流 + 将 `TempPath::persist` 留在异步主协程侧执行）；
   * 在 `core-net` 中对携带用户凭据的请求严格校验 `Url::scheme() == "https"` 与精确 `Url::domain()`，杜绝恶意后缀子域名（如 `api.example.com.evil.tld`）骗取 Token。


---

## Stage 1-C：游戏拉起链路、进程守护与 `.mrpack` 整合包解析规范

### 0. 本切片核心模块与跨 Crate 调用拓扑全景

在 `40db6f53` 版本中，`theseus` 的游戏启动、进程监控与 `.mrpack` 导入横跨了主库 `packages/app-lib`、内嵌 Java 引导代理 `packages/app-lib/java`（编译为 `theseus.jar`）以及三个独立子 Crate（注意：**`packages/modrinth-sandbox` 采用更为宽松的 `MIT OR Apache-2.0` 双协议授权**，可直接兼容 `GPL-3.0-or-later`）：

```text
packages/
├── minecraft-meta-manifest/          # 原版 version.json 与 Modrinth 预烘焙加载器 ProfileMetadata 强类型模型
│   └── src/{minecraft.rs, profile.rs}
├── path-util/                        # 跨平台相对路径安全类型 SafeRelativeUtf8UnixPathBuf (防 Zip Slip 第 1 层)
│   └── src/lib.rs
├── modrinth-sandbox/                 # [MIT OR Apache-2.0] 跨平台进程生成器与沙箱隔离引擎
│   └── src/
│       ├── minecraft.rs              # MinecraftCommand -> SandboxCommand 组装、环境变量白名单、-XX:+PerfDisableSharedMem
│       └── backend/
│           ├── noop.rs               # 默认非沙箱进程生成器 (tokio::process::Command + std::io::pipe, 无 Job Object)
│           └── windows/
│               ├── mod.rs            # CreateProcessW 底层封装、join_windows_shell_arg 转义、KILL_ON_JOB_CLOSE JobObject
│               └── appcontainer.rs   # Windows AppContainer ACL 沙箱与目录联接点映射
└── app-lib/
    ├── build.rs                      # 编译期调用 Gradle 构建内嵌 theseus.jar (MinecraftLaunch + JavaInfo + TheseusAgent)
    ├── java/src/main/java/com/modrinth/theseus/
    │   ├── JavaInfo.java             # 极简 JVM 属性探针 (输出 os.arch 与 java.version)
    │   ├── MinecraftLaunch.java      # 游戏主类反射包装器 (兼容 Java 25+ JEP 512 MethodFinder 与本地 RPC 握手)
    │   └── rpc/TheseusRpc.java       # 回环 TCP JSON-RPC 守护线程客户端
    └── src/
        ├── launcher/
        │   ├── mod.rs                # parse_rules 规则引擎、install_minecraft (含 Forge Processors)、launch_minecraft 双检锁拉起
        │   ├── profile.rs            # ResolvedVersion 与 merge_partial_version 加载器元数据合并器
        │   ├── args.rs               # JVM/Game 参数模板替换、1.7~1.12 legacy 参数兼容、CVE-2026-114938 防护
        │   ├── library.rs            # Natives 分类器 (${arch}) 解析与 Maven URL 推导
        │   ├── download.rs           # 版本 JSON、Client Jar、Assets (含 legacy)、Libraries/Natives 并发下载与运行时自愈探针
        │   ├── hooks.rs              # HookEnvironment ($INST_* 变量注入与正则展开)
        │   ├── quick_play_version.rs # 三代 QuickPlay 直连服务器/单人存档协议分代匹配
        │   └── sandbox.rs            # 沙箱策略裁决与 MinecraftCommand 拼装
        ├── util/
        │   ├── platform.rs           # java_arch 驱动的 Os::native_arch 映射、22w16a ARM64 分水岭规则、Classpath 分隔符
        │   ├── jre.rs                # 三平台 Java 扫描器 (含 Win32 双视图注册表) 与 64 并发 JavaInfo 校验器
        │   ├── blocking_reader.rs    # Windows 同步 PipeReader -> Tokio AsyncRead 2MiB 缓冲桥接器
        │   ├── rpc.rs                # 启动握手期本地 TCP LinesCodec RPC 服务端
        │   └── redactions.rs         # 字节级日志隐私脱敏引擎 (Token / 系统用户名路径 / IPv4 & IPv6)
        ├── state/
        │   ├── process.rs            # ProcessManager、Log4j XML / 纯文本双模日志管道、50k 行环形缓冲、时长统计与 Post-exit 触发
        │   └── content_store/domain/paths.rs # validate_relative 实例沙箱路径校验 (防 Zip Slip 第 2/3 层)
        └── api/
            ├── jre.rs                # Azul Zulu 自动下载器、Windows ARM64 跨架构选包矩阵、.modrinth-incomplete 崩溃标记
            ├── logs.rs               # 历史/实时日志读取与连续 >=20 行重复刷屏折叠器 (Log Compaction)
            ├── instance/run.rs       # 启动入口编排、Pre-launch 同步阻塞钩子执行
            └── pack/
                ├── install_from.rs   # PackFormat / PackFile / PackDependency 模型与大体积本地整合包免全量读内存预检
                └── install_mrpack.rs # MrpackZipReader 流式解压、双哈希校验、env 过滤与 overrides 提取落盘
```

---

### 1. Minecraft 启动全链路组装（`VersionInfo` 合并、`Rules` 判定、`Natives`、Java 托管与 Hooks）

#### 1.1 `version.json` 与加载器 `ProfileMetadata` 合并、`Processors` 流水线及离线自愈

* **上游源码定位**：
  * `packages/app-lib/src/launcher/profile.rs:L11-L79` -> `pub struct ResolvedVersion`, `pub fn merge_partial_version(partial: ProfileMetadata, mut resolved: ResolvedVersion) -> ResolvedVersion`
  * `packages/minecraft-meta-manifest/src/profile.rs:L8-L60` -> `pub struct ProfileMetadata`, `pub struct Processor`, `DUMMY_REPLACE_STRING`
  * `packages/app-lib/src/launcher/download.rs:L229-L269, L561-L674` -> `missing_runtime_file`, `pub async fn download_version_info(...)`
  * `packages/app-lib/src/launcher/mod.rs:L186-L270, L640-L775, L965-L985, L1072-L1185` -> `get_loader_version_from_profile`, `installed_loader_version`, `install_minecraft_inner`, `repair_runtime_files`, `launch_minecraft`

* **核心机制拆解**：
  1. **云端预烘焙 `ProfileMetadata` 扁平合并架构**：
     与 HMCL / Prism 在客户端本地解析原始 Forge `install_profile.json` 不同，Modrinth 自建了 `launcher-meta` 云端服务（`fabric/v0/manifest.json`、`forge/v0/manifest.json`、`quilt/v1/manifest.json`、`neo/v0/manifest.json`），将四大加载器统一归一化为 `ProfileMetadata` 补丁结构，在 `download_version_info` 中与原版 `VersionManifest` 调用 `merge_partial_version` 合并后，原子落盘缓存为 `meta/versions/<mc>-<loader>/<mc>-<loader>.json`：
     * **Maven 同名库覆写去重**：遍历原版 `version.libraries`，若 `partial.libraries` 中存在 `include_in_classpath == true` 且 `groupId:artifactId` 相同的库（如加载器升级了 `org.ow2.asm:asm`），剔除原版旧库并追加加载器新库。
     * **跨版本模板展开**：将合并后所有 `library.name` 与 `version.id` 中的占位符 `${modrinth.gameVersion}`（`DUMMY_REPLACE_STRING`）替换为真实 MC 版本号（支撑 Fabric/Quilt 与游戏版本解耦的 `version_groups`）。
     * **参数、主类与修补器覆盖**：按 `ArgumentType` (`Jvm` / `Game`) 将 `partial.arguments` 追加在原版参数数组末尾；若 `partial.main_class.is_some()` 则覆盖原版 `mainClass`；挂载 Forge/NeoForge 专属的 `data` 字典与 `processors` 列表。
  2. **Forge / NeoForge `Processors` 客户端字节码修补流水线**（`launcher/mod.rs:L640-L756`）：
     * 向 `version_info.data` 注入 5 个客户端环境宏：`SIDE = "client"`、`MINECRAFT_JAR`、`MINECRAFT_VERSION`、`ROOT`（实例绝对路径）、`LIBRARY_DIR`。
     * 顺序遍历 `processors`：若 `processor.sides` 存在且不包含 `"client"`（如仅服务端修补步），直接跳过并推进进度。
     * 通过 `args::get_processor_main_class`（`args.rs:L433-L473`）在 `spawn_blocking` 中打开 `processor.jar` 的 `META-INF/MANIFEST.MF` 实时提取 `Main-Class:`；随后由 `args::get_processor_arguments`（`args.rs:L368-L431`）严格保证 **`1 输入参数 -> 1 输出参数`** 映射——将 `[group:artifact:version:classifier@ext]` 解析为本地库绝对路径，将 `{KEY}` 替换为 `data[KEY].client`（若该值仍被 `[]` 包裹则二次解析为库路径），逐个调用 `Command::new(&java_version.path)...output().await` 同步执行，任一步 `!child.status.success()` 立即携带 `from_utf8_lossy(&child.stderr)` 中断报错。
  3. **启动前运行时缺件自愈（`missing_runtime_file`）与下架加载器本地兜底**：
     * 共享 `meta/` 目录下的 Libraries 或 Client Jar 可能被外部误删或旧版 GC 清理。每次 `launch_minecraft`（`launcher/mod.rs:L1130-L1152`）在拉起进程前都会同步执行 `missing_runtime_file`（逐一 `try_exists()` 核验 Client Jar、所有通过 Rules 的非 Native Classpath 库与 `assets/indexes/<id>.json`，**包括之前 `processors` 修补生成的派生 Jar**！）。一旦发现任何文件缺失，立即临时释放 `runtime_cache_lock`，触发 `repair_runtime_files` 完整重跑一次安装与 `processors` 修补流水线后再无缝继续启动！
     * 当远端元数据下架了某个老旧加载器版本时，`installed_loader_version`（`launcher/mod.rs:L212-L243`）只要检测到本地 `meta/versions/<mc>-<loader>/<mc>-<loader>.json` 仍在，就构造 `url = "modrinth-local:installed"` 伪协议继续放行离线启动。

* **魔鬼细节 / 隐藏防崩点**：
  1. **【上游 Bug 警示 1】`rsplit_once(':')` 库去重对 4 段式 Classifier Maven 坐标的失灵与误杀**（`launcher/profile.rs:L47-L54`）：
     `library.name.rsplit_once(':').map(|item| item.0)` 假设所有 Maven 坐标都是 `group:artifact:version` 三段式。一旦遇到带 Classifier 的四段坐标（例如 `org.lwjgl:lwjgl:3.3.3:natives-windows` 或 Forge 的 `net.minecraftforge:forge:1.20.1-47.3.0:universal` vs `:client`）：
     * 对四段坐标 `rsplit_once(':')` 剥离的是 `:classifier`，留下的 `.0` 是 **`group:artifact:version`（带版本号！）**，导致不同版本的带 Classifier 库无法去重；
     * 反过来，若加载器声明了**同版本不同 Classifier** 的两个互补 Jar（如 `:universal` 与 `:client`），`rsplit_once(':')` 得到完全相同的 `group:artifact:version`，会错误地把前一个必要库从 Classpath 中删掉！
  2. **【上游 Bug 警示 2】无条件覆盖 `version.minecraft_arguments` 对原生 1.12.2 加载器元数据的破坏风险**（`launcher/profile.rs:L69`）：
     源码直接写了 `version.minecraft_arguments = partial.minecraft_arguments;`（无 `if partial.minecraft_arguments.is_some()` 判断！）。在 Modrinth 自建云端预合并元数据下虽能工作，但若对接**官方 Fabric Meta / Quilt Meta（如 1.12.2 Legacy Fabric）或 LiteLoader / OptiFine 补丁**（其 JSON 中 `minecraftArguments` 为 `null`，仅在 `arguments.game` 中追加 `--tweakClass ...`），直接覆盖会把原版 `1.7.10 ~ 1.12.2` 的 `--username ${auth_player_name} --version ... --gameDir ...` 核心参数彻底清空，且 `args.rs:L247` `if let Some(arguments) = arguments` 分支还会直接无视 `legacy_arguments`！
  3. **`13w39a+` 缓存缺失 `logging` 字段自动重拉**（`launcher/mod.rs:L1072-L1091`）：早期启动器缓存的 `version.json` 可能漏存了 `logging` 节点，源码通过比对版本在总表中的索引 `<= position("13w39a")`，一旦发现缺失自动传 `force = Some(true)` 强制刷新补齐 Log4j2 XML 配置。

* **MorphCraft 吸纳落位方案**：
  * **落位模块**：`crates/core-installer/src/merger.rs`（Phase 2 组件栈合并）与 `crates/core-launcher/src/self_heal.rs`（Phase 1 启动前自愈）。
  * **改良设计**：
    1. **禁止依赖单一私有预烘焙 Meta 后端**，在 `core-installer` 基于 `SPECIFICATION.md` 4.3 节 `instance_components` 有序组件栈自研合并器：先将 `1.12.2` 及更早版本的 `minecraftArguments` 空格切分升维为标准 `arguments.game` 数组，再按 `priority_order` 叠加加载器/OptiFine 组件参数；Maven 库去重严格解析四元组 `(group_id, artifact_id, classifier, ext)`，按 `(group_id, artifact_id, classifier)` 精确覆写版本！
    2. **完整吸纳启动前秒级 `missing_runtime_file` 探针与本地已装版本离线兜底**，缺件时自动唤起 `core-net`（走 BMCLAPI 高速镜像）静默补齐并重跑 `Processors`，告别“删了库缓存直接启动报错崩溃”。

---

#### 1.2 OS / Arch / Feature `Rules` 判定边界、模板参数替换与 Classpath 构建

* **上游源码定位**：
  * `packages/app-lib/src/launcher/mod.rs:L51-L120, L502-L506, L1043-L1047` -> `parse_rules`, `parse_rule`, `minecraft_updated` (`22w16a`)
  * `packages/app-lib/src/util/platform.rs:L6-L114` -> `trait OperatingSystemExt`, `os_rule`, `classpath_separator`
  * `packages/app-lib/src/launcher/library.rs:L8-L83` -> `trait LibraryExt` (`is_native`, `native_classifier`, `native_download`)
  * `packages/app-lib/src/launcher/args.rs:L26-L362` -> `get_class_paths`, `get_jvm_arguments`, `get_minecraft_arguments`, `is_launcher_managed_jvm_argument`
  * `packages/app-lib/src/launcher/quick_play_version.rs:L1-L102` -> `QuickPlayVersion::find_version`
  * `packages/modrinth-sandbox/src/minecraft.rs:L131-L152, L458-L473` & `src/backend/windows/mod.rs:L522-L579` -> `JVM_ARGUMENTS`, `setup_minecraft_command`, `join_windows_shell_arg`

* **核心机制拆解**：
  1. **以“目标 Java 运行时架构 `java_arch`”为核心的跨架构 `Rules` 判定**（`util/platform.rs:L29-L90`）：
     * **核心巧思**：在 macOS Apple Silicon (M1~M4) 或 Windows 11 ARM64 设备上，玩家既可能运行原生 `aarch64` Java（跑 1.19+），也可能通过 Rosetta 2 / Windows x64 仿真运行 `x86_64` Java 8（跑 1.7.10 / 1.12.2 老整合包）！如果按启动器二进制自身的 `std::env::consts::ARCH` (`aarch64`) 去匹配 LWJGL Natives，`x86_64` JVM 加载 `arm64` `.dylib`/`.dll` 会当场触发 `UnsatisfiedLinkError` 崩溃！
     * `theseus` 统一传入由 `JavaInfo` 探针实测出的 **`&java_version.architecture`** 来推导 `Os::native_arch(java_arch)`：当 Apple Silicon 跑 Rosetta `x86_64` Java 时，自动退化为 `Os::Osx` 拉取 x64 LWJGL；跑原生 `aarch64` Java 时则识别为 `Os::OsxArm64`（Windows/Linux 同理识别 `WindowsArm64` / `LinuxArm64` / `LinuxArm32`）。
     * **`22w16a` (MC 1.19) `minecraft_updated` 分水岭逻辑**：Mojang 从快照 `22w16a` 起才在原版 `version.json` 的标准 `"osx"` / `"windows"` 规则下原生分发 ARM64 LWJGL 3.3.1+；而 `22w16a` 之前的旧版本在 Modrinth Meta 中带有专门修补的 `osx-arm64` / `windows-arm64` 独立规则。因此当 `minecraft_updated == true` 时，`OsxArm64` 同时匹配 `"osx"` 与 `"osx-arm64"`；当 `minecraft_updated == false` 时，严格只匹配 `&Os::native_arch(java_arch) == name`，精准隔离旧版 x64 专属原生库！
     * **有意忽略 `rule.version` 正则字段**（`platform.rs:L91-L101`）：源码长注释指出 OpenJDK 在 Windows 下读取 `kernel32.dll` 版本号实现 `os.version`，语义混乱且现代版本清单已弃用（与 PrismLauncher 策略一致）。
  2. **JVM / Game 参数净化、安全补丁注入与三代 `QuickPlay` 路由**：
     * **受管 JVM 参数防篡改拦截**（`args.rs:L28-L31, L165-L176, L206-L220`）：剥离 `version.json` 中的 `-cp` / `-Djava.library.path` 等受管项（同时在单测 `args.rs:L482` 专门确保保留 NeoForge 拆成两段的 `-p` 与 `${library_directory}/...` JPMS 模块路径！），并校验玩家自定义 `extra_launch_args`——若玩家手填了 `-cp`、`-javaagent`、`-Dlog4j.configurationFile` 等覆盖启动器受管项的参数，直接明确报错拦截而非静默拼出冲突命令。
     * **三大底层 JVM 护航参数自动注入**：
       1. **`-XX:-UseBASE64Intrinsics`（`CVE-2026-114938` 防护，`args.rs:L157-L163, L179-L180`）**：当 `java_major_version >= 17` 时强制追加该参数规避 JDK Base64 内联汇编漏洞/崩溃，且对 `Java < 17` 自动剔除以防旧 JVM 报 `Unrecognized VM option` 无法启动。
       2. **`-XX:+PerfDisableSharedMem`（`modrinth-sandbox/src/minecraft.rs:L458-L465`）**：默认禁用 JVM 在 `%TEMP%\hsperfdata_<user>` 下映射共享内存性能统计文件——在 Windows 下，杀毒软件（如 Windows Defender / 360 / 火绒）高频扫描 `%TEMP%` 争抢该内存映射文件锁，正是导致 Minecraft 周期性出现 50~200ms 莫名卡顿（GC Safepoint Stall）的隐形元凶之一！
       3. **跨模块反射放行（`sandbox.rs:L212-L221` & `MinecraftLaunch.java:L34-L61`）**：`Java >= 9` 注入 `--add-opens=java.base/java.lang.reflect=ALL-UNNAMED`，`Java >= 25` 额外注入 `--add-opens=jdk.internal/jdk.internal.misc=ALL-UNNAMED` 以兼容 JDK 25 JEP 512 紧凑主方法查找器 `MethodFinder.findMainMethod`！
     * **三代 `QuickPlay` 直连进服分代适配**（`quick_play_version.rs`）：按版本索引自动切换 `>= 23w14a` (`--quickPlayMultiplayer`)、`13w17a ~ 23w14a`（先做 DNS SRV 解析 `address.resolve().await?` 再追加 `--server <host> --port <port>`）以及 `a1.0.5_01 ~ 13w17a`（通过 `TheseusAgent` ASM 字节码注入进服）。
  3. **Classpath 组装、Windows `\\?\` 前缀剥离与 `CreateProcessW` 原生参数转义**：
     * 所有库路径、`natives` 目录与实例路径统一经 **`dunce::canonicalize`**（`util/io.rs:L49-L57`、`args.rs:L85, L184, L193`）规范化，在常规路径下自动剥离标准库 `std::fs::canonicalize` 产生的 `\\?\C:\...` Verbatim UNC 前缀（旧版 Java 8 `URLClassLoader` 与 Forge 1.7.10~1.12.2 遇到 `\\?\` 前缀会直接报 `IllegalArgumentException` 或扫不出 Mod！）。
     * Classpath 通过 `std::env::join_paths(&classpath)?` 按平台分隔符（Windows `;`，Unix `:`）安全拼接为 `OsString`，直传 `Command::args` 或由 `join_windows_shell_arg`（`modrinth-sandbox/src/backend/windows/mod.rs:L522-L579`）严格按 MSVC `CommandLineToArgvW` 规范对引号前的反斜杠执行 `2n / 2n+1` 倍增转义，全程不经过 `cmd.exe`，彻底免疫路径含空格、中文、`&`、`()`、`!` 引发的注入或截断。

* **魔鬼细节 / 隐藏防崩点**：
  1. **【上游 Bug 警示 3】`parse_rules` 将多条 `Allow` 规则错误求交集，违背 Mojang 顺序覆盖语义**（`launcher/mod.rs:L51-L120`）：
     Mojang 官方规范中，`rules` 数组应按自上而下顺序求值（默认 `disallow`，最后一条命中的规则决定最终 `allow/disallow`）。而 `theseus` 将未命中的 `RuleAction::Allow` 返回为 `Some(false)`，最后判断 `!(x.iter().any(|x| x == &Some(false)) || ...)`——只要有任何一条 `Allow` 未命中就一票否决！一旦第三方加载器或自定义 JSON 写出两条并列白名单 `[{action: "allow", os: {name: "windows"}}, {action: "allow", os: {name: "linux"}}]`，在 Modrinth 中永远返回 `false`！此外 `platform.rs:L76-L78` 将 `rule.arch` 简化为 `!matches!(arch, "x86" | "arm")`，若规则出现 `"arch": "arm64"`，在 `x86_64` 机器上也会误判为 `true`。
  2. **【上游 Bug 警示 4】`TEMPORARY_REPLACE_CHAR = "\n"` 与空白符剥离把 `"Windows 10"` 压扁成 `"Windows10"`**（`launcher/args.rs:L26, L181, L338-L361`）：
     为防止含空格路径被拆碎，`parse_arguments` 先执行 `arg.replace(' ', "\n")`，随后在 `parse_jvm_argument` 第一行执行 `argument.retain(|c| !c.is_whitespace())`（`\n` 属于 whitespace 被直接删掉！），导致原版 `version.json` 中用于修正老 JDK 系统识别的 `"-Dos.name=Windows 10"` 被篡改成了 **`"-Dos.name=Windows10"`**！且在 `Argument::Ruled` 分支中漏掉了 `.split('\n')`，若受控 Game 参数模板本身含空格，传给游戏的参数里会直接混入字面量换行符 `\n`！
  3. **【上游 Bug 警示 5】`1.6.4 / 1.7.2` 远古版本 `${game_assets}` 路径指错导致游戏无声**（`launcher/args.rs:L315` vs `download.rs:L801`）：
     虽然 `download_assets` 在 `version.assets == "legacy"` 时贴心地把资源额外复制到了 `assets/virtual/legacy/`（`legacy_assets_dir()`），但在 `parse_minecraft_argument` 中却把 `${game_assets}` 错误替换成了 `assets/` 根目录（与 `${assets_root}` 相同），导致 `1.7.2` 及更早采用虚目录资源结构的远古版本进游戏后完全没有音效和语言包！
  4. **【Natives 提取与清理缺陷】版本级共享 `meta/natives/<version_jar>/` 引发的多开文件锁与架构污染**（`launcher/download.rs:L915-L953` & `launcher/mod.rs:L1154`）：
     * `theseus` 仅在**安装阶段**调 `archive.extract(version_natives_dir)` 解压原生库，**完全忽略了 `version.json` 中的 `library.extract.exclude`（把 `META-INF/` 垃圾一并解出），且永远不清理该目录**；
     * 启动阶段仅检查 `natives_dir.exists()`（`missing_runtime_file` 甚至显式跳过了 Native 库检查！）。若玩家将同一实例的 Java 从 x64 切换为 ARM64，旧的 x64 `.dll` 仍残留在目录内；若玩家多开两个相同 MC+加载器版本的实例并在其中一个运行时重装修复另一个实例，Windows 下覆盖正在被占用的 `lwjgl.dll` 必报 `OS Error 32`，而 `download.rs:L944` 竟用 `Err(err) => tracing::error!(...)` 把解压失败错误直接吞掉放行启动！
  5. **Windows `32,767` 命令行长度天花板风险**：重型 Forge/NeoForge 整合包常含 300+ 个深层 Maven 库路径，直接拼接 `-cp <超长绝对路径串>` 在自定义深层便携目录下极易逼近 Windows `CreateProcessW` 的 `32,767` UTF-16 字符硬上限（`ERROR_FILENAME_EXCEDED_RANGE`）。

* **MorphCraft 吸纳落位方案**：
  * **落位模块**：`crates/core-launcher/src/{rules.rs, args.rs, natives.rs}`（Phase 1 原版启动 + Phase 2 加载器组装）。
  * **超越上游的防崩设计**：
    1. **标准顺序 `Rules` 求值器 + `java_arch` 跨架构感知**：保留 Modrinth 惊艳的 **`java_arch` 驱动 `Os::native_arch` + `22w16a` 分水岭机制**，但将 `eval_rules` 修正为严格的 Mojang 自顶向下“最后命中规则胜出”状态机，并精确匹配 `rule.arch` (`x86` / `x86_64` / `arm64`)。
    2. **零魔改模板替换器**：彻底摒弃 `\n` 替换 Hack，对每个原始数组元素直接做 `${var}` 字典键值替换（每个模板元素天然对应 `Command::arg` 的一个独立 `OsString`，路径含多少空格都绝不会裂开，也不会压扁 `"Windows 10"`）；当 `version.assets == "legacy" || asset_index.map_to_resources` 时，精准将 `${game_assets}` 指向实例或全局 `assets/virtual/legacy`！
    3. **隔离式 `Natives` 生命周期**：启动瞬间在实例目录下创建进程独占 `instances/<id>/.minecraft/natives-<uuid_short>/`（严格过滤 `extract.exclude` 如 `META-INF/`），游戏正常退出后由守护协程立即物理清理；启动前顺带清扫同实例下无存活进程残留的历史 `natives-*` 目录，100% 免疫多开 `.dll` 占用锁死与架构切换残留！
    4. **超长 Classpath 自动 `@argfile` 降级**：当组装出的命令行总长 `> 24,000` 字符时，`Java >= 9` 自动将 `-cp <paths>` 写入 UTF-8 临时参数文件 `@natives-<id>/cp.argfile`；`Java 8`（不支持 `@argfile`）自动计算相对于 `working_directory` 的最短相对路径或调用 Win32 `GetShortPathNameW` 压缩前缀；默认注入 `-XX:+PerfDisableSharedMem` 与 Java 17+ `-XX:-UseBASE64Intrinsics`。

---

#### 1.3 Java 运行时探测匹配、Windows ARM64 跨架构选包与 Hooks 执行链（含 `shlex` 吃反斜杠大坑）

* **上游源码定位**：
  * `packages/app-lib/src/util/jre.rs:L17-L376` -> `get_all_jre`, `JAVA_BIN`, `check_java_at_filepaths`, `check_java_at_filepath`, `extract_java_version`
  * `packages/app-lib/src/api/jre.rs:L117-L595` -> `JavaPackageQuery::new`, `INCOMPLETE_INSTALL_MARKER`, `install_java_archive`, `macos_java_executable`, `auto_install_java_inner`, `default_memory_max_mb`
  * `packages/app-lib/src/launcher/hooks.rs:L1-L120` -> `HookVariables`, `HookEnvironment`
  * `packages/app-lib/src/api/instance/run.rs:L86-L216` -> `run_credentials` (`pre_launch_hook` 执行)
  * `packages/app-lib/src/launcher/mod.rs:L1116-L1127, L1305-L1311` & `src/state/process.rs:L261-L273, L1185-L1205` -> `wrapper` 与 `post_exit_hook` 执行

* **核心机制拆解**：
  1. **全平台 Java 并发探测与抗污染字节码探针（`util/jre.rs`）**：
     * Windows 下同时扫描 `PATH`、`JAVA_HOME`、常见安装目录（`Java` / `Eclipse Adoptium`）及 **`HKEY_LOCAL_MACHINE` 的 `KEY_WOW64_32KEY` 与 `KEY_WOW64_64KEY` 双注册表视图**（涵盖 Oracle `JavaSoft`、Adoptium、Eclipse Foundation、Microsoft JDK），以 **64 并发**（`buffer_unordered(64)`）运行内嵌极简类 `com.modrinth.theseus.JavaInfo` 实测 `os.arch` 与 `java.version`（兼容 `1.8.0_412 -> 8` 与 `21.0.3-ea -> 21`）。
     * **关键抗干扰细节**（`util/jre.rs:L255`）：调用探针时显式执行 **`.env_remove("_JAVA_OPTIONS")`**！国内不少玩家电脑曾被劣质优化工具写死全局环境变量 `_JAVA_OPTIONS=-Xmx512M`（甚至非法参数），既会导致 JVM 向输出流打印 `"Picked up _JAVA_OPTIONS: ..."` 干扰解析，又可能直接把探针炸崩。
  2. **Windows ARM64 跨架构选包矩阵与 `.modrinth-incomplete` 崩溃安全解压（`api/jre.rs`）**：
     * **`JavaPackageQuery::new` 跨架构智慧**（`api/jre.rs:L117-L162`）：
       * 在 `("windows", "aarch64")` 上：若请求 **`java_version < 17`（如 Java 8 / 16）**，因 Mojang 从未发布旧版 Windows ARM64 原生库，强制将请求架构改写为 **`arch: "x86_64"`**，借助 Win11 x64 仿真运行并与 x64 LWJGL 完美对齐！若请求 **`java_version == 17`**，因 Azul 官方未发布 Win-ARM64 Java 17 的 `jre` 包（仅有 `jdk`），自动把 `package_type` 从 `"jre"` 切换为 **`"jdk"`**！
       * 在 `("linux", "aarch64")` 上：显式指定 `os: "linux-glibc"` 防止误拉 `musl` 构建导致动态库不兼容；在 macOS 上通过 `macos_java_executable` 同时兼容直铺 `Contents/Home/bin/java` 与 Java 16/18 嵌套 `zulu-16.jre/Contents/Home/bin/java` 目录结构。
     * **崩溃半成品防复用锁（`install_java_archive`）**：在全局 `JAVA_INSTALL_LOCK` 保护下，解压前先写入 `.modrinth-incomplete` 标记文件；唯有全部条目校验位于顶层包目录内（`ensure_entry_in_package` 防覆盖隔壁运行时）、完整解压且 `java` 可执行文件存在时才删除标记。下次遇到残留标记或 `check_java_at_filepath` 校验不过，立即 `remove_dir_all` 推倒重装。
  3. **三级自定义 Hooks 执行生命周期与中断策略**：
     * **变量注入（`HookEnvironment`）**：合并当前系统环境变量、自定义 `env_vars` 及 6 个内置变量（`INST_NAME`、`INST_ID`、`INST_DIR`、`INST_MC_DIR`、`INST_JAVA`、`INST_JAVA_ARGS`），既用于子进程 `.envs(...)` 注入，也在启动前通过正则 `r"\$(\w+)"` 静态展开三条 Hook 命令字符串中的 `$VAR`。
     * **执行顺序与失败容忍度**：
       1. **`Pre-launch`（`run.rs:L173-L202`）**：在进入 `launch_minecraft` 获取实例文件锁**之前**，以实例目录为 `current_dir` 同步启动并 `.wait().await` 阻塞等待；**若进程无法拉起或退出码 `!= 0`，立即 `bail!` 中止后续游戏启动**。
       2. **`Wrapper`（`launcher/mod.rs:L1305` & `process.rs:L261-L273`）**：若实例开启了沙箱则**硬报错拒绝启动**（防止 Wrapper 逃逸或破坏沙箱参数）；非沙箱下将原 `javaw` 可执行路径降级为第一个位置参数，拼接为 `<wrapper_prog> [wrapper_args...] <java_bin> [jvm_args...] <main_class> [game_args...]`（原生适配 Linux `mangohud` / `gamemoderun` / `prime-run`）。
       3. **`Post-exit`（`process.rs:L1185-L1205`）**：在游戏退出、释放 `ProcessManager` 记录与同步配置之后，**仅当 `mc_exit_status.success()`（即游戏正常退出 `code == 0`）时触发**（游戏崩溃非零退出时静默跳过！），且采用 **Fire-and-Forget（仅 `.spawn()` 不 `.wait()`）** 模式后台独立运行。

* **魔鬼细节 / 隐藏防崩点**：
  1. **【上游 Bug 警示 6】Windows 手选 `java.exe` 拼出 `java.exe\javaw.exe` 假死路径**（`util/jre.rs:L236-L244`）：
     `check_java_at_filepath` 写了 `if path.file_name()...is_some_and(|x| x != "javaw.exe") { path.join("javaw.exe") }`！它默认入参要么是 `bin` 目录要么是 `javaw.exe`；一旦 Windows 玩家在文件选择器里点选了同目录下的 **`C:\Program Files\Java\jdk-21\bin\java.exe`**，代码竟将其拼成 `...\bin\java.exe\javaw.exe` 直接报 `NoExecutable` 失败！
  2. **【上游 Bug 警示 7 — Windows 致命坑】用 POSIX `shlex::split` 解析含反斜杠的 Windows Hook 命令**（`run.rs:L179`、`launcher/mod.rs:L1119`、`process.rs:L1189`）：
     在 Windows 上，`HookEnvironment::expand` 先把 `"$INST_DIR"` 展开为 `C:\Users\ASUS\...\profiles\MyPack`，紧接着传给 **`shlex::split`**！由于 `shlex` 严格遵循 POSIX Shell 语法，**单反斜杠 `\` 被当作转义字符直接吞掉**——未加单引号的 `C:\Users\new\run.exe` 会被拆成荒谬的 `C:Usersnewrun.exe` 导致 `FileNotFound`！同时直接 `Command::new` 无法执行 Windows `.bat` / `.cmd` 批处理或内建命令，且未设 `CREATE_NO_WINDOW` 会闪出控制台黑框。
  3. **JRE 压缩包全量驻留内存与海外单源阻塞**：`auto_install_java_inner` 通过 `fetch_advanced` 将上百 MB 的 JRE/JDK `.zip`/`.tar.gz` 一次性读入内存 `bytes::Bytes` 再 `Cursor` 解压，且硬编码 `api.azul.com` 无镜像回退，国内直连极易超时或慢速卡死；此外若运行时在实例安装完成后被用户误删，`launch_minecraft` (`L1103`) 不会自动触发重下 JRE，而是直接报错退出。

* **MorphCraft 吸纳落位方案**：
  * **落位模块**：`crates/core-java/src/{scanner.rs, installer.rs}`（Phase 1）与 `crates/core-launcher/src/hooks.rs`（Phase 5）。
  * **落地方案**：
    1. `core-java`：吸纳双视图注册表 64 并发探针 + `env_remove("_JAVA_OPTIONS")`（启动游戏时也可在极客模式提供“屏蔽系统全局 `_JAVA_OPTIONS` 污染”默认开启开关！）+ **Windows ARM64 (`Java < 17 -> x64`, `Java 17 -> JDK`) 选包规则** + `.incomplete` 崩溃标记锁；修复 `java.exe` / `javaw.exe` 同级互转识别；下载改为流式落盘至 `store/caches/staging/`，默认优先走**清华 TUNA / 阿里云 Adoptium 镜像源**并在启动期缺 JRE 时自动静默自愈重装。
    2. `core-launcher/src/hooks.rs`：**跨平台差异化拆词器**——Unix 下使用 `shlex::split`，**Windows 下严禁使用 `shlex::split`**，改用 Win32 `CommandLineToArgvW` 语义拆词器（保留路径中的单反斜杠 `\` 原样不吞字！），同时兼容 `$VAR`、`${VAR}`、`%VAR%` 三种变量语法；Windows 下若目标扩展名为 `.bat` / `.cmd` 自动通过 `cmd.exe /D /S /C` 包装并默认附加 `CREATE_NO_WINDOW`；在极客模式为 `Post-exit` 提供“仅正常退出触发 / 总是触发（含崩溃）”可选策略（并注入 `$INST_EXIT_CODE` 变量）。

---

### 2. 子进程生成（Process Spawning）、脱离守护与标准输出/错误流实时捕获

#### 2.1 Windows 无黑框机制、进程脱离（Detachment vs Job Object）与跨重启时长统计盲区

* **上游源码定位**：
  * `packages/modrinth-sandbox/src/minecraft.rs:L307-L330, L532-L558` -> `MAX_LAUNCHER_JAR_AGE`, `setup_minecraft_command` (`javaw.exe`, `die_with_parent: true`)
  * `packages/modrinth-sandbox/src/backend/noop.rs:L43-L115` -> `NoSandbox::spawn` (`tokio::process::Command` + `std::io::pipe()`)
  * `packages/modrinth-sandbox/src/backend/windows/mod.rs:L71-L377, L502-L598` -> `spawn` (`CreateProcessW`, `PROC_THREAD_ATTRIBUTE_JOB_LIST`), `WindowsSandboxExitStatus`, `create_job_object` (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`)
  * `packages/app-lib/java/src/main/java/com/modrinth/theseus/MinecraftLaunch.java:L13-L64` & `rpc/TheseusRpc.java:L36-L130` -> Java 引导包装器与守护 RPC 线程
  * `packages/app-lib/src/state/process.rs:L207-L505, L1044-L1208` -> `ProcessManager::insert_new_process`, `Process::sequential_process_manager`
  * `packages/app-lib/src/api/instance/synced_options/orchestration.rs:L941-L984` -> `monitor_persisted_processes`
  * `apps/app/src/main.rs:L386-L492` -> `app.run` (`RunEvent::ExitRequested` 退出行为)

* **核心机制拆解**：

  ```mermaid
  sequenceDiagram
      participant Launcher as Modrinth App (Rust)
      participant DB as SQLite (processes 表)
      participant RPC as 本地回环 RpcServer
      participant JVM as javaw.exe (MinecraftLaunch.java)

      Launcher->>RPC: 1. 绑定 127.0.0.1 随机端口监听
      Launcher->>JVM: 2. NoSandbox (无 JobObject) 或 AppContainer (挂 KILL_ON_JOB_CLOSE) 拉起 javaw.exe
      Launcher->>DB: 3. INSERT INTO processes (pid, start_time, instance_id, post_exit_command) [失败则立即 kill 子进程]
      JVM->>RPC: 4. 守护线程连接 TCP -> 接收 set_system_property & launch 指令 (120s 超时保护)
      JVM->>JVM: 5. 反射调用 Minecraft Main.main() (Java 25+ 走 JEP 512 MethodFinder)
      Launcher->>Launcher: 6. sequential_process_manager 每 50ms try_wait 轮询，每 60s 累加 recent_time_played 写库
      Note over Launcher,JVM: 场景分支：用户在游戏运行中途关闭启动器窗口
      alt 默认非沙箱模式 (SandboxMode::Never -> NoSandbox)
          Launcher--xJVM: 启动器直接退出，关闭 PipeReader 与 RPC Socket (JVM 因无 JobObject 继续存活运行!)
          Note over Launcher,DB: 下次重开启动器：State::init 启动 monitor_persisted_processes<br/>查 processes 表 + sysinfo 校验 |start_time|<=2s -> 每 5s 轮询直至退出后同步配置并删记录
      else 开启 Windows AppContainer / Linux Bubblewrap 沙箱
          Launcher->>JVM: OS 关闭 job_handle 触发 JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE -> 游戏被当场强杀!
      end
  ```

  1. **Windows 隐藏控制台黑框的实现真相**：
     检索全仓源码可见，`theseus` **一处也没有调用 `CommandExt::creation_flags(0x08000000)` (`CREATE_NO_WINDOW`)**！它之所以在 Windows 启动游戏不弹黑框，完全依赖于：
     * 主程序 `apps/app/src/main.rs:L1-L4` 声明 `#![cfg_attr(..., windows_subsystem = "windows")]`；
     * `util/jre.rs:L209` 与 `modrinth-sandbox/src/minecraft.rs:L327` 在 Windows 下强制拼接 **`bin\javaw.exe`**（PE 头标记为 `IMAGE_SUBSYSTEM_WINDOWS_GUI` 无控制台子系统），配合 `stdin = Null`、`stdout/stderr = std::io::pipe()` 匿名管道重定向。
  2. **双面父子进程生命周期（非沙箱存活脱离 vs 沙箱连带强杀）**：
     * **默认非沙箱模式（`NoSandbox`）**：`tokio::process::Command` 默认 `kill_on_drop == false`，且未挂载任何 Windows Job Object；`Tauri` 主循环在 `RunEvent::ExitRequested` 时也未主动清理 `ProcessManager`，同时内嵌的 `theseus-<sha1>.jar` 专门设置了 **7 天超长保留期（`MAX_LAUNCHER_JAR_AGE = 7d`）** 防止关启动器或重启启动器后清理掉存活 JVM 正在读取的 Classpath Jar！因此用户关闭启动器窗口后，Minecraft 进程天然继续独立运行。
     * **Windows `AppContainer` 沙箱模式**：为防止受限沙箱逃逸残留孤儿进程，`create_job_object()`（`windows/mod.rs:L581-L598`）显式设置了 **`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`** 并通过 `PROC_THREAD_ATTRIBUTE_JOB_LIST` 绑定给 `CreateProcessW`（Linux `bubblewrap` 同样开启 `--die-with-parent`）。在此模式下，**一旦用户关闭启动器，Windows 内核会在句柄关闭瞬间直接 `TerminateProcess` 强杀正在运行的 Minecraft，极易造成未保存存档损坏**！
  3. **两阶段握手监控与崩溃尾部日志直出（`process.rs:L395-L485`）**：
     拉起 `javaw.exe` 后并不立即认为启动成功，而是进入 `100ms` 轮询 + `120s` 超时的 RPC 握手屏障：若 JVM 因参数错误（如非法 GC 参数、32 位内存超限）在连接 RPC 前秒崩，立即在 `5 秒`（`OUTPUT_DRAIN_TIMEOUT`）内排空 `stdout/stderr` 管道，从环形缓冲提取**最后 10 行输出（`LAUNCH_FAILURE_OUTPUT_LINES`）**直接拼入错误消息弹给前端，玩家无需翻找日志文件即可一眼看到 JVM 报错原因；Windows 下若退出码高位含 `0x80000000`（如显卡驱动崩溃 `0xC0000005`），`WindowsSandboxExitStatus` 自动转为直观的十六进制 `exitcode=0x...` 打印。

* **魔鬼细节 / 隐藏防崩点**：
  1. **【游玩时长漏记与半残重连盲区】关启动器后的游玩时长 100% 丢失！**
     * 在线监控协程 `sequential_process_manager`（`process.rs:L1044-L1145`）用内存 `Instant::now()` 每满 **60 秒** 才向数据库累加一次 `recent_time_played`。一旦玩家启动游戏后随手关掉启动器（国内玩家极其普遍的习惯，为了省内存），该协程立即随启动器消亡！
     * 即便玩家随后重新打开启动器，`State::init` 派生的 `monitor_persisted_processes`（`orchestration.rs:L941-L984`）**仅仅是每 5 秒干等该 PID 消失以执行 `reconcile_instance` 同步游戏设置**：
       ① **完全没有累加关窗期间及重开后的游玩时长**（`time_played` 永久停留在关窗前那一刻）；
       ② **没有把存活进程重新注册回内存 `ProcessManager`**（前端实例卡片可能显示运行态锁死无法改 Mod，但进程列表 `api::process::get_all()` 为空，无法点击“强行终止”或查看实时日志）；
       ③ **虽然 `processes` 表大费周章持久化了 `post_exit_command` 列（`process.rs:L364`），但全仓没有任何代码去 `SELECT post_exit_command` 并在重连监听退出后补跑它**！
  2. **【匿名管道断流与 `SIGPIPE` 隐患】**：
     非沙箱模式下，启动器退出会直接关闭父进程持有的 `stdout` / `stderr` 匿名管道读端（`PipeReader`）以及 `RpcServer` Socket。虽然 `TheseusRpc` 运行在 `setDaemon(true)` 守护线程（读到 `EOF` 抛 `NullPointerException / UncheckedIOException` 仅死掉后台 RPC 线程不影响主游戏线程），且 Java `System.out` (`PrintStream`) 内部会吞掉 `Broken pipe` 异常，但：
     ① 关窗后直至游戏结束的所有控制台标准输出再也无法写入 `logs/launcher_log.txt`；
     ② 在 Linux / macOS 下，若通过 `Wrapper` 包裹的工具或 JNI 原生 C/C++ 库直接向 `fd 1/2` 调用 `write()` 且未屏蔽 `SIGPIPE` 信号，关闭启动器瞬间会直接收到内核 `SIGPIPE` 把整个游戏进程意外杀死！

* **MorphCraft 吸纳落位方案**：
  * **落位模块**：`crates/core-launcher/src/{spawner.rs, supervisor.rs}`（Phase 1 基础进程守护 + Phase 5 极客 Hooks & 崩溃捕获）。
  * **全方位闭环改进架构**：
    1. **Windows 双重无黑框保障与绝对脱离守护**：启动游戏统一解析使用 `javaw.exe` **并同时显式附加 `#[cfg(windows)] cmd.creation_flags(0x08000000)` (`CREATE_NO_WINDOW`)**（彻底杜绝用户误选 `java.exe`、跑 Forge `Processors` 或触发 `Pre-launch / Post-exit` 控制台脚本时狂闪黑框，也避免 `javaw` 连续 30 次触发 Windows 鼠标后台忙碌转圈指针！）；默认**绝不挂载 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`**，Unix 下在 `pre_exec` 中显式将 `SIGPIPE` 设为默认忽略或安全会话分离，保证关闭启动器后游戏 100% 稳健运行。
    2. **跨启动器重启的“真·无缝重连与零误差时长统计”**：
       * 扩充 Stage 1-A 规划的 `running_processes` 表为：`running_processes (pid INTEGER PRIMARY KEY, start_time INTEGER NOT NULL, instance_id TEXT NOT NULL, last_accounted_at INTEGER NOT NULL, log_path TEXT NOT NULL, post_exit_hook TEXT)`；
       * 在线期每 60s 更新 `total_playtime_sec += (now - last_accounted_at)` 并推进 `last_accounted_at = now`；
       * **玩家关掉启动器游玩 3 小时后再重开启动器（或游戏仍在跑）时**：`supervisor::reattach_persisted_processes` 查表并通过 `sysinfo` 校验 `|actual_start - start_time| <= 2s`：
         * **若游戏仍在运行**：立即补算离线期间流逝的 `(now - last_accounted_at)` 计入 `total_playtime_sec`，将该进程**重新注册进内存 `ProcessManager`**（Windows 下通过 `OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE, false, pid)` 拿回原生等待与强杀句柄，前端“运行中 / 强制关闭”按钮与计时器无缝复活！），同时以 `SeekFrom::End` Tail 追踪 `.minecraft/logs/latest.log` 恢复实时日志控制台，并在其最终退出时完整触发 **`Post-exit` Hook 与崩溃分析**！
         * **若重开启动器时游戏已在离线期间退出**：读取 `.minecraft/logs/latest.log` 文件最后修改时间 `mtime`（钳制在 `[last_accounted_at, now]` 区间内）精准追回离线游玩时长后再清理记录！

---

#### 2.2 `stdout` / `stderr` 双模日志管道、Windows 中文 GBK 断流致命 Bug 与内存防护

* **上游源码定位**：
  * `packages/app-lib/src/state/process.rs:L30-L89, L283-L355, L590-L950` -> `LogRingBuffer` (`50_000`), `Process::process_output`, `Log4jEvent`
  * `packages/app-lib/src/util/blocking_reader.rs:L1-L171` -> `struct Blocking<T>` (`MAX_BUF = 2 MiB`)
  * `packages/app-lib/src/api/logs.rs:L34, L93-L195, L465-L527` -> `LOG_COMPACTION_THRESHOLD = 20`, `read_compacted_log`, `get_generic_live_log_cursor`
  * `packages/app-lib/src/util/redactions.rs:L14-L248` -> `CensoredString`, `Redactor`, `LOG_PATTERNS`

* **核心机制拆解**：
  1. **跨平台异步管道适配 + Log4j2 XML / 纯文本双模流式解析**：
     * 针对 Rust `std::io::PipeReader`，在 Unix 下直接转为非阻塞 `tokio::net::unix::pipe::Receiver`，在 Windows 下通过自研 `Blocking<PipeReader>`（`spawn_blocking` 每次最多读 `2 MiB` 缓冲块）包装为 `AsyncRead`。
     * 当 `version_info.logging.is_some()`（1.12+ 默认注入 `-Dlog4j.configurationFile` 输出 XML 事件流）时，启用 `quick_xml::Reader::read_event_into_async`（关闭语法严格检查 `enable_all_checks(false)`）实时拆解 `<log4j:Event logger="..." timestamp="..." level="..." thread="...">`、`<log4j:Message>` 与 `<log4j:Throwable>`，结构化推送给前端彩色控制台，同时嗅探 `"Connecting to <host>, <port>"` 自动记录玩家进服历史；旧版无 XML 配置时退回 `BufReader::read_line` 按行推送，并同步落盘至 `logs/launcher_log.txt`（Unix 下使用 `open_no_follow` / Linux `openat2(RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS)` 防实例内软链接劫持写越界）。
  2. **刷屏日志折叠（Log Compaction）与字节级隐私脱敏（`Redactor`）**：
     * 读取历史或实时全量日志（`api/logs.rs:L112-L165`）时，若检测到连续 **`>= 20` 行（`LOG_COMPACTION_THRESHOLD`）** 完全相同的日志（常见于渲染报错每帧刷屏数万行），自动折叠为单行并标注 `(x{count} times - compacted by Modrinth App)`，同时向 UI 发出折叠提示。
     * 导出日志或诊断包前（`util/redactions.rs`），基于 `regex::bytes::Regex` 自动擦除所有账户 `access_token` / `refresh_token`、`--accessToken \S+`、`(Session ID is token:...)`、三平台用户主目录用户名（`C:\Users\{COMPUTER_USERNAME}\`、`/Users/...`、`/home/...`）及公网 IPv4 / IPv6 地址（甚至对导出的 SQLite 诊断快照执行 `PRAGMA secure_delete = ON` + 清空 Token 表 + `VACUUM` 物理覆写磁盘页！）。

* **魔鬼细节 / 隐藏防崩点**：
  1. **【核弹级上游 Bug 警示 8 — 中国大陆 Windows 必现】非 UTF-8（GBK）字节与 `stderr` 非 XML 输出直接导致日志捕获协程永久暴毙！**
     逐行核查 `state/process.rs:L590-L855` 发现了两处极易在中文 Windows（默认活动代码页 `CP936 / GBK`）上触发日志管道假死的致命缺陷：
     * **缺陷 A（纯文本模式遇到 1 个 GBK 字节当场断流，`process.rs:L820`）**：
       ```rust
       while let Ok(bytes_read) = buf_reader.read_line(&mut line).await { ... }
       ```
       `tokio::io::AsyncBufReadExt::read_line(&mut String)` 底层强制校验严格 UTF-8！在未注入 `-Dsun.stdout.encoding=UTF-8` 的中文 Windows 上，一旦 JVM 抛出原生网络/文件异常（如 `java.net.SocketException: 连接重置` 的 GBK 字节流）、JNI `.dll` 打印中文或远古版 MC 输出中文聊天，`read_line` 立即返回 `Err(ErrorKind::InvalidData, "stream did not contain valid UTF-8")`！而外层竟写了 **`while let Ok(...)`**——遇到这一个 `Err` 后**循环当场 `break` 退出，整个 `stdout_reader` 协程直接销毁并关闭父进程管道读端**！此后游戏哪怕崩溃，启动器控制台也一片死寂！
     * **缺陷 B（将 `stderr` 也当成 Log4j XML 解析，`process.rs:L349, L613`）**：
       `insert_new_process` 把 `xml_logging = true` 同时传给了 `stdout` 和 **`stderr`**！而 Log4j2 XML 配置通常只接管 `stdout`，JVM 自身的警告、Mixin 原始堆栈或原生库报错是直接裸写 `stderr` 纯文本的——只要 `stderr` 文本里恰巧出现未转义的 `<`（如 `<init>` 方法签名！）或 `&` 触发 `quick_xml` 解析 `Err(e)`，`L613` 同样执行 **`Err(e) => { tracing::error!(...); break; }` 永久掐断 `stderr` 管道**！
  2. **【单行超长日志爆内存漏洞】**：
     `LOG_BUFFERS` 虽然限制了 `50,000` 行容量（`process.rs:L34`），但无论是 `read_event_into_async(&mut buf)` 还是 `read_line(&mut line)`，**对单条事件/单行字节数没有任何上限**！当某些魔改材质/数据包 Mod 报错把整段 100 MB 的 Base64 贴图或巨型 NBT 单行吐出时，Rust 端多次 `.clone()` 拼接加上 IPC 序列化会瞬间暴涨近 GB 内存卡死启动器。

* **MorphCraft 吸纳落位方案**：
  * **落位模块**：`crates/core-launcher/src/{log_pipeline.rs, redactor.rs}`（Phase 1 基础捕获 + Phase 5 彩色虚拟控制台与 `mclo.gs` 脱敏上传）。
  * **面向中国大陆复杂环境的铁壁日志管道设计**：
    1. **源头编码统一 + 管道 `UTF-8 -> GB18030` 无损双模解码**：
       * 启动 JVM 时自动按版本注入标准 UTF-8 输出参数（Java 8~17 注入 `-Dfile.encoding=UTF-8 -Dsun.stdout.encoding=UTF-8 -Dsun.stderr.encoding=UTF-8`，Java 18+ 额外附加 JEP 400 `-Dstdout.encoding=UTF-8 -Dstderr.encoding=UTF-8`；极客模式可为个别必须 GBK 的远古中文整合包一键关闭）。
       * **Rust 读取端严禁调用 `read_line(&mut String)`**！统一使用基于字节缓冲区的有界行/事件扫描器：对切出的每段 `&[u8]` 先执行零开销 `std::str::from_utf8(bytes)`，**若失败则立即调用 `encoding_rs::GB18030.decode_without_bom_handling(bytes)`**（100% 完美解码中文 Windows 全部 GB2312/GBK/CP936 系统报错与 `hs_err_pid` 堆栈，彻底告别 `` 乱码块与协程断流！）。
    2. **`stdout` 与 `stderr` 解析物理分治 + 永不 `break` 容错状态机**：
       * `stderr` 永远走纯文本有界字节行解析器（默认标为 `WARN/STDERR` 级别）；
       * `stdout` 在开启 Log4j XML 模式下若遇到非 `<log4j:` 前缀的原生杂音行或 XML 局部损坏，**自动将该片段降级作为普通 `Legacy` 文本行输出并重置 XML 状态机继续读取下一行，绝不因局部格式错误 `break` 关闭管道**！
    3. **单行 `64 KiB` 硬截断 + 总内存字节双水位环 + `33ms / 256 行` IPC 批处理**：
       单行超过 `64 KiB` 时立即截断并附加 `... [单行超长已截断，完整内容见 latest.log]`，环形缓冲区同时限制 `max_lines = 50_000` 与 `max_total_bytes = 16 MiB`；吸纳 Modrinth 连续 `>= 20` 行刷屏折叠与 `Redactor` 正则脱敏矩阵用于一键分享日志至 `mclo.gs`。

---

### 3. `.mrpack`（Modrinth Modpack）解析、安全校验与边界条件

#### 3.1 `modrinth.index.json` 完整字段规范、双哈希分工、`env` 过滤与多源回退

* **上游源码定位**：
  * `packages/app-lib/src/api/pack/install_from.rs:L26-L90, L156-L312, L530-L662` -> `PackFormat`, `PackFile`, `PackFileHash`, `EnvType`, `PackDependency`, `CreatePackFile`, `get_instance_from_pack`, `set_instance_information`
  * `packages/app-lib/src/state/cache.rs:L580-L587` -> `pub enum SideType { Required, Optional, Unsupported, Unknown }`
  * `packages/app-lib/src/api/pack/install_mrpack.rs:L282-L460, L540-L1038` -> `get_external_files_from_mrpack`, `install_zipped_mrpack_files_with_reporter_inner`
  * `packages/app-lib/src/state/content_store/commands/acquire_content.rs:L17-L82` -> `ContentStore::get_or_download_file`
  * `packages/app-lib/src/util/fetch.rs:L368-L374, L519-L561` -> `REQWEST_CLIENT` (`https_only(true)`), `fetch_file_mirrors_in`

* **核心机制拆解**：
  1. **`modrinth.index.json` (`PackFormat`) 字段与加载器依赖精确映射**：
     * 顶层字段：`game`（强制校验 `== "minecraft"`，否则拒绝导入）、`formatVersion: i32`、`versionId: String`、`name: String`、`summary: Option<String>`、`dependencies: HashMap<PackDependency, String>`、`files: Vec<PackFile>`。
     * **`dependencies` 映射规则**：`PackDependency::Minecraft` 提取基础 MC 版本（缺失直接报错 `"pack did not specify Minecraft version"`）；加载器键精确识别 `"forge"`、`"`neoforge`"`（**含兼容性别名 `#[serde(alias = "neo-forge")]`**）、`"fabric-loader"`、`"quilt-loader"`；无加载器键时归为 `ModLoader::Vanilla`。若指定的具体加载器版本号在远端与本地均未找到，会先置为 `None`，待后续 `install_minecraft_inner` 自动降级选用该 MC 版本对应的 `"stable"` 稳定版加载器。
  2. **`hashes`（`sha512` + `sha1`）双哈希正交分工机制**：
     * `PackFileHash` 枚举采用 `From<String>` 自定义转换（识别 `"sha1"`、`"sha512"`，其余落入 `Unknown(String)` 保持向前兼容）。
     * **`sha512` 是文件下载完整性与 CAS 入库的唯一强校验凭证**：`install_mrpack.rs:L900` 将 `hashes.get(&PackFileHash::Sha512)` 传给 `ContentStore::get_or_download_file`——首先校验必须是 128 位小写十六进制字符串（`validate_digest(sha512, 128)`），按 `sha512` 哈希分片获取 64 路并发去重锁 `download_lock(sha512)`（若本地 CAS 池已存在且文件大小/哈希完好直接 `reused = true` 零网络秒复用）；下载期间边写临时文件边流式计算 SHA-512，落盘刷入介质后严格比对 `sha512 == download.sha512`！**若 `modrinth.index.json` 某条目缺失 `sha512`，Modrinth App 会直接报错中止安装**！
     * **`sha1` 专用于批量 API 元数据反查与外部非托管文件安全审计**：收集所有 `files[].hashes["sha1"]`（以及流式计算 `overrides/` 下所有 `.jar`/`.zip` 的 SHA-1）批量请求 `CachedEntry::get_file_many`，一方面为受管文件关联 Modrinth `(project_id, version_id)` 以支持后续单 Mod 更新检测，另一方面筛出所有**不在 Modrinth 官方库中的外部文件（`external_files_in_modpack`）**（自动豁免 `.toml`/`.json`/`.cfg`/`.rpo` 等纯配置文件，`install_mrpack.rs:L47-L59`），在导入前弹窗警示玩家并在 `SandboxMode::Unrecognized` 模式下自动为该整合包强制开启沙箱隔离！
     * **超大本地包内存保护**：`CreatePackFile::Path(PathBuf)` 始终以磁盘文件流按索引随机读取 `.mrpack`，绝不把几百 MB 的整合包读入内存；且当本地包 `> 1 GiB`（`MAX_LOCAL_FILE_HASH_LOOKUP_SIZE`，`install_from.rs:L156, L204`）时自动跳过整包 SHA-1 预检，避免导入大包卡死。
  3. **`env` (`client: required | optional | unsupported`) 客户端过滤规则**：
     * **仅服务端文件跳过**：当 `project.env` 存在且 `env.get(&EnvType::Client) == Some(&SideType::Unsupported)` 时（`install_mrpack.rs:L802-L817`），直接跳过下载，并调用 `mark_downloaded(project_size, ContentFileSkipped)` 补齐文件计数与字节权重，确保总进度条准确到达 100%。
     * **必选与缺省**：`env` 缺省、`client` 缺省或 `client == Required` 时正常并发下载（并发度 `MODPACK_CONTENT_DOWNLOAD_CONCURRENCY = 4`）。
     * **可选客户端 Mod（`client == Optional`）现状**：见源码 `L801` 注释 `//TODO: Future update: prompt user for optional files in a modpack`——目前 `theseus` **尚未实现可选 Mod 交互勾选框，所有 `client: optional` 条目均被视作必选静默全量安装**（除非作者在 `path` 末尾显式写成了 `.jar.disabled`，此时 `install_stored_file` 会识别并按禁用状态落盘）。
  4. **多 `downloads` URL 回退顺序与 HTTPS 硬红线**：
     * `fetch_file_mirrors_in`（`util/fetch.rs:L519-L561`）严格按 `files[].downloads` 数组下标 `0 -> N-1` **顺序串行回退**；
     * 客户端强制使用开启了 **`.https_only(true)`** 的 `REQWEST_CLIENT`（`15s` 连接超时 + `30s` 读超时）——任何非加密 `http://` 链接直接拒绝并切入下一个备用 URL；每个 URL 遇到网络抖动或 `5xx` 最多尝试 `3` 次（`FETCH_ATTEMPTS + 1`），遇到 `4xx`（如 `404` / `403`）立即切入下一条 `downloads` URL；入库持久化 `sources` 时还会主动剥离含 Basic Auth 用户名密码或带 Query 签名参数的临时 URL（`acquire_content.rs:L62-L72`）。

* **魔鬼细节 / 隐藏防崩点**：
  1. **【上游 Bug 警示 9 — 多源回退被脏响应一击必杀】SHA-512 校验未包入镜像回退循环！**
     对比 `downloads.rs:L16` 与 `acquire_content.rs:L47` 可见：`fetch_file_mirrors_in` 调用时传入的是 `sha1: None`！只要 `downloads[0]` 返回了 `HTTP 200 OK`（哪怕该镜像节点文件损坏、CDN 缓存截断或校园网/运营商返回了 200 HTML 认证页），`fetch_file_mirrors_in` 就立刻宣布成功退出循环；紧接着外层 `get_or_download_file` 校验 `sha512 != download.sha512` 发现不匹配，**直接 `bail!` 炸毁整场整合包安装，根本不会尝试 `downloads[1]` 官方备用直链**！
  2. **同逻辑路径 `.jar` 与 `.jar.disabled` 双影冲突前置阻断**（`install_mrpack.rs:L303-L343`）：
     恶意或手误打包的 `.mrpack` 可能在 `files[]` 或 `overrides/` 中同时塞入 `mods/sodium.jar` 和 `mods/sodium.jar.disabled`。源码在预检阶段统一 `trim_end_matches(".disabled")` 建表查重，提前拦截报错，防止落盘后实例状态机精神分裂。
  3. **`formatVersion` 未做上限校验 & `PackDependency` 缺少未知键容错**：
     `PackFormat` 解析了 `format_version: i32` 却未断言 `pack.format_version == 1`；且 `PackDependency` 未像 `PackFileHash` 那样设计 `Unknown(String)` 变体，若未来规范扩展新依赖键会直接导致 JSON 反序列化失败。

* **MorphCraft 吸纳落位方案**：
  * **落位模块**：`crates/core-modplatform/src/mrpack/{manifest.rs, installer.rs}`（Phase 4）。
  * **针对国内网络与玩家体验的全面增强**：
    1. **多源回退闭环校验 + MCIM 镜像前置加速**：在 `core-net` 下载器中，针对 `.mrpack` 的 `downloads[]` URL 列表，自动在队首插入经 `MCIM` (`mod.mcimirror.top`) 重写的高速国内镜像 URL，**并将 `SHA-512` + `SHA-1` 流式校验直接内嵌在镜像回退循环内部**——一旦国内镜像 404、超时或出现 SHA 哈希失配，无缝静默切回 `downloads[0..]` 原始 HTTPS 直链重试，实现“国内满速 + 100% 校验兜底”！同时入库 `cas_blobs` 时一次流式扫描同步算出 `sha256`（主键）、`sha512`、`sha1` 三哈希。
    2. **补齐 `client: optional` 渐进式勾选体验**：解析 `modrinth.index.json` 发现存在 `env.client == Optional` 条目时，在导入确认面板折叠展示「包含 N 个可选客户端组件（默认启用，可按需取消勾选）」，取消勾选的项可选择“不下载”或“下载为 `.disabled` 备用”。
    3. 严格校验 `game == "minecraft" && format_version == 1`，并对 `PackDependency` 增加未知键安全告警而非反序列化硬崩。

---

#### 3.2 `overrides` 合并优先级漏洞剖析与四层 Zip Slip 路径穿越纵深防御

* **上游源码定位**：
  * `packages/path-util/src/lib.rs:L10-L191` -> `pub struct SafeRelativeUtf8UnixPathBuf`, `is_safe_file_name`, `is_reserved_windows_device_name`
  * `packages/app-lib/src/state/content_store/domain/paths.rs:L21-L73` -> `validate_relative`, `is_managed_content_path`
  * `packages/app-lib/src/state/content_store/commands/read_content.rs:L214-L227` -> `ContentStore::instance_path`
  * `packages/app-lib/src/state/content_store/adapters/filesystem.rs:L14-L21, L131-L150` -> `symlink_metadata_if_exists`, `validate_parent_directories`
  * `packages/app-lib/src/api/pack/install_mrpack.rs:L140-L265, L462-L508, L1040-L1294, L1574-L1698` -> `MrpackZipReader`, `is_supported_override_path`, `extract_zip_entry`, `override_file_entries`
  * `packages/app-lib/src/util/io.rs:L158-L290` -> `open_no_follow`, `try_openat2`

* **核心机制拆解（四层 Zip Slip 与路径沙箱纵深防御体系）**：
  对照 `SPECIFICATION.md` 第 6.1 节安全红线，`theseus` 对 `.mrpack` 的 `files[].path` 与 `overrides/` 条目构建了极为严密的**四层纵深防御**，每一层都精准封堵了一类跨平台文件系统攻击向量：

  | 防御层级 | 核心函数与源码定位 | 精确拦截的恶意路径与系统级怪癖攻击向量 |
  | :--- | :--- | :--- |
  | **第 1 层：类型级反序列化门禁** | `SafeRelativeUtf8UnixPathBuf::deserialize` (`packages/path-util/src/lib.rs:L31-L65, L104-L130`) | 1. 借 `typed_path::Utf8TypedPathBuf::from` 强制要求 `Unix` 路径形态，当场击毙 Windows 盘符前缀（`C:/...`、`C:file`）与 UNC 网络路径（`//server/share/...`）；<br/>2. 拒绝空路径、根目录 `/` 及任何父目录穿越段 `..`；<br/>3. 显式拦截段内混入反斜杠 `!component.as_str().contains('\\')`（防止在 Linux 打包 `overrides/..\..\evil.dll` 绕过 Unix `/` 分隔符解析后在 Windows 落盘穿越！）；<br/>4. 大小写不敏感拦截全部 **28 个 Windows DOS 保留设备名**：`CON`、`PRN`、`AUX`、`NUL`、`COM1..9`、**上标变体 `COM¹/²/³`**、`LPT1..9`、**`LPT¹/²/³`**、`CONIN$`、`CONOUT$`（连带拦截 `NUL.txt` 扩展名伪装与 `COM1.txt:ads` 备用数据流！）。 |
  | **第 2 层：Win32 静默截断与 ADS 净化** | `content_store::validate_relative` (`state/content_store/domain/paths.rs:L21-L40`) | 1. 拒绝路径中出现任何冒号 `:`（彻底封死普通文件挂载 NTFS Alternate Data Streams `config/a:b.txt` 隐藏载荷）；<br/>2. 拒绝空路径段 `//` 与当前目录段 `.`；<br/>3. **拦截段尾点号 `part.ends_with('.')` 与段尾空格 `part.ends_with(' ')`**：Win32 文件 API 会静默剥离路径末尾的点和空格（例如写入 `"mods. /evil.jar"` 在 Windows 实际落入 `"mods/evil.jar"` 绕过目录黑名单，或创建出资源管理器无法删除的畸形文件！）。 |
  | **第 3 层：磁盘祖先链符号链接 `LSTAT` 巡检** | `ContentStore::instance_path` -> `validate_parent_directories` (`adapters/filesystem.rs:L131-L150`) | 防御**“二阶软链接跳板穿越”**：即便相对路径字面上是合法的 `config/foo.toml`，若实例目录内先前已被植入指向沙箱外的目录符号链接 `instances/A/config -> C:\Users\ASUS\AppData\...`，单纯的字符串规范化会被完全绕过！`validate_parent_directories` 从 `profiles` 根起逐级 `push(component)` 并调用 **`tokio::fs::symlink_metadata`（不跟随链接！）**，一旦发现任何已存在的父级不是纯目录（`!metadata.is_dir()`，对软链接返回 `false`），立即报错中止！ |
  | **第 4 层：无 `symlink` 原语的同目录临时文件原子落盘** | `MrpackZipReader::extract_entry` -> `extract_zip_entry` (`install_mrpack.rs:L225-L265, L474-L508`) | **彻底免疫 ZIP 内置符号链接条目**：`theseus` **绝不调用 `zip::ZipArchive::extract`**，而是自行按 `256 KiB` 缓冲流从 `archive.by_index(index)` 读取原始解压字节，写入目标父目录下的 `NamedTempFile::new_in(parent)`，刷盘后在异步主协程调用 `temporary.persist(&destination)`。全程不解析 Unix `S_IFLNK (0o120000)` 权限位、不调用 OS `symlink` 系统调用，恶意软链接条目最多变成含路径文本的普通死文件；且支持 `0x7075` Info-ZIP Unicode 扩展字段无乱码提取中日韩文件名（单测 `L1574` 验证）。 |

  * **受管内容自动入 CAS 池**：在解压 `overrides/` 与 `client-overrides/` 时（`install_mrpack.rs:L1193-L1291`），若条目相对路径匹配 `is_managed_content_path`（即位于顶层 `mods/*.jar`、`resourcepacks/*.{zip,jar}`、`shaderpacks/*.{zip,jar}`、`datapacks/*.{zip,jar}`，含 `.disabled` 后缀），并非直接散落写进实例目录，而是先解压入 `content_store` 临时区并调用 `store_file` + `install_stored_file` 正式纳入全局 CAS 内容库与 SQLite `instance_files` 追踪表！

* **魔鬼细节 / 隐藏防崩点**：
  1. **【重磅上游 Bug 警示 10】`overrides/` 与 `client-overrides/` 提取顺序未排序，存在违反 `.mrpack` 规范的反向覆盖漏洞！**
     根据 Modrinth 官方 `.mrpack` 规范，合并优先级必须严格为：**`files[]` < `overrides/` < `client-overrides/`**（客户端下完全忽略 `server-overrides/`）。
     然而逐行审查 `install_mrpack.rs:L1060-L1099` 与 `L1184-L1293` 发现：
     * 代码**仅仅**对 `servers.dat` 和 `options.txt` 等 5 个同步设置文件编写了硬编码的 `shadowed_sync_override`（当 `client-overrides/options.txt` 存在时跳过 `overrides/options.txt`）；
     * 对于**其余所有 `config/*`、`mods/*`、`kubejs/*` 等常规 Override 文件**，`override_file_entries` 直接按 `zip_reader.entries().iter().enumerate()` 的 **ZIP 中央目录原始物理顺序** 依次解压覆盖！一旦打包工具在生成 ZIP 时把 `client-overrides/config/sodium-options.json` 排在了 `overrides/config/sodium-options.json` **前面**，后解压的通用 `overrides/` 就会把高优先级的 `client-overrides/` 反向覆盖掉！同理，`L601-L611` 提取整合包图标 `icon.png` 时也是按 ZIP 物理顺序“先遇到谁用谁”，而非严格按 `client-overrides/icon.png > overrides/icon.png > icon.png` 优先级选取！
  2. **【Zip 炸弹（Zip Bomb）与符号链接静默写垃圾风险】**：
     * `MrpackZipReader` 读取 `entry.size()` 仅采信了 ZIP 头部声明的未压缩大小（攻击者可将其伪造为 `100` 字节），而 `extract_zip_entry` 内部 `reader.read(&mut buffer)` 无字节上限钳制——若恶意 `.mrpack` 内嵌一个 1 MB 压缩为 50 GB 全零数据的 Zip Bomb，解压线程会一直狂写直至撑爆用户磁盘；
     * 对于 ZIP 内置的 Unix 符号链接条目（`entry.is_symlink() == true`），虽然不会创建真软链接，但把目标路径字符串当作损坏的 `.jar` 或配置文件写进实例目录会导致游戏启动报莫名的 Zip/TOML 解析错误，应当直接显式拦截或跳过。

* **MorphCraft 吸纳落位方案**：
  * **落位模块**：`crates/core-storage/src/safe_path.rs`（全局通用四层路径沙箱，Phase 0/3）与 `crates/core-modplatform/src/mrpack/extractor.rs`（Phase 4，并在 `THIRD_PARTY_NOTICES.md` 登记借鉴 `theseus/path-util` 的 Windows 保留设备名完备集 `COM¹..³ / LPT¹..³` 校验思想）。
  * **严丝合缝的落盘实现方案**：
    1. **预归并优先级索引表（修复上游顺序 Bug 并消除重复写盘）**：
       扫描 `.mrpack` ZIP 目录时，显式分两趟构建 `IndexMap<SafeRelPath, usize>`：第一趟扫描写入所有 `overrides/<rel_path>` 的 `zip_index`，**第二趟扫描 `client-overrides/<rel_path>` 直接覆写同名键的 `zip_index`**（忽略 `server-overrides/*`；图标同理严格按 `client-overrides/icon.png -> overrides/icon.png -> icon.png` 定向查找）。如此既在数学上 100% 保证 `client-overrides/` 优先级高于 `overrides/`，又对同名被遮蔽文件省去了第一遍白费磁盘寿命的无效解压！
    2. **升级版五层防穿越与防炸弹归档提取器（`core-storage::safe_archive`）**：
       * 完整融合上述第 1~4 层防护，并在 Windows 的第 3 层祖先链检查中通过 `std::os::windows::fs::MetadataExt::file_attributes()` 显式断言 `(attrs & FILE_ATTRIBUTE_REPARSE_POINT) == 0`，连同 NTFS 目录联接点（Junction）一并封死；
       * 新增**第 5 层（符号链接显式拒绝 + Zip Bomb 双重熔断）**：在读取 ZIP 条目头时若 `entry.is_symlink()` 为真直接拒绝导入；流式解压读取器强制套上 `entry.take(MAX_SINGLE_OVERRIDE_BYTES + 1)`（如单文件上限 `512 MiB`、整包累计解压上限 `8 GiB`），超限立即熔断并触发 `TempPath` RAII 零残留回滚！
    3. **Override 内置 Mod 无缝入 CAS 池并赋能 Phase 4 原地升级**：与 Modrinth 对齐，将 `overrides/` 及 `client-overrides/` 下落入 `mods/`、`resourcepacks/`、`shaderpacks/` 的资源包统一封存入 `store/blobs/` 只读硬链接池，并在 `instance_files` 表记为 **`origin = 'modpack'`**——当整合包从 `v1.0` 无损原地升级到 `v1.1` 时，哪怕作者删改的是放在 `overrides/mods/` 里的定制魔改 Mod，三向差异合并器也能精准识别清理，绝不误伤玩家手加的 `origin = 'user'` Mod！

---

### 4. Stage 1-C 对 MorphCraft 架构规范（`SPECIFICATION.md`）的反向补充建议汇总

> 以下发现将与 Stage 1-A、Stage 1-B 一并汇总至 Pre-Phase 总验收文档 `docs/research/00_SYNTHESIS_PLAN.md`：

1. **【数据库 Schema 扩充（升级 Stage 1-A 提议的 `running_processes` 表）】**：
   * 将跨重启进程表完善为：
     ```sql
     CREATE TABLE running_processes (
         pid INTEGER PRIMARY KEY,
         start_time INTEGER NOT NULL,          -- OS 进程启动秒级时间戳 (±2s 防 PID 复用)
         instance_id TEXT NOT NULL REFERENCES instances(id) ON DELETE CASCADE,
         last_accounted_at INTEGER NOT NULL,   -- 上次计入 total_playtime_sec 的心跳时间戳 (解决关启动器后时长漏记!)
         latest_log_path TEXT NOT NULL,        -- 重开启动器后无缝 Tail 续接控制台日志
         post_exit_hook TEXT                   -- 重开启动器重连守护后仍可在退出时补跑钩子
     );
     ```
2. **【`core-launcher` 与 `core-java` 关键防崩规范补充】**：
   * **编码与日志防崩铁律**：游戏输出管道**严禁使用 `AsyncBufReadExt::read_line(&mut String)`**，必须使用单行 `64 KiB` 上限的有界字节行扫描器 + **`UTF-8` 优先、`GB18030` 兜底解码** + `stdout` (XML 容错不 `break`) / `stderr` (纯文本) 分离管道，彻底杜绝中文 Windows GBK 报错掐断日志协程。
   * **跨平台进程与参数规范**：Windows 启动游戏与后台脚本统一施加 `javaw.exe` / `CREATE_NO_WINDOW (0x08000000)`，不挂 `KILL_ON_JOB_CLOSE`；Windows Hooks 拆词**严禁使用 POSIX `shlex::split`**（防吞路径反斜杠 `\`）；超长 Classpath 自动启用 Java 9+ `@argfile`；`Natives` 采用每次启动独占目录 + 退出/下次启动双清扫机制；Java 探针与启动器支持 `env_remove("_JAVA_OPTIONS")` 及 Windows ARM64 跨架构自动选包（`Java < 17 -> x64`、`Java 17 -> JDK`）。
3. **【`core-modplatform` & `core-storage` 安全红线细化（补充 `SPECIFICATION.md` 第 6.1 节）】**：
   * 将 `.mrpack` / `.zip` 解压安全红线明确量化为**五层校验**（Unix 相对路径形态 + 禁反斜杠 `\` + 28 个含上标 `COM¹..³` 的 Windows 保留设备名 + 禁 `:` ADS 与尾部点/空格 + 祖先链 `symlink_metadata` / `FILE_ATTRIBUTE_REPARSE_POINT` 校验 + 禁 `is_symlink()` 与 Zip Bomb `take()` 限流）；
   * 明确多镜像下载回退必须将 **Hash 完整性校验包入回退循环内部**，以及 `.mrpack` Override 必须先通过内存 `IndexMap` 按 `overrides/ -> client-overrides/` 归并去重后再解压落盘。

---

## 第 1 站（Modrinth App / Theseus）全切片总收获小结

至此，Modrinth App (`theseus`, Commit `40db6f53`) 的 **Stage 1-A、1-B、1-C** 三个深度切片已全部精读并落盘完毕。作为与 MorphCraft 技术栈高度同构（Rust `edition = "2024"` + Tauri v2 + `sqlx` SQLite WAL）的现代标杆启动器，本站调研为我们的底座工程提供了极高价值的架构资产与避坑指南：

1. **可直接对标吸纳的五大同构工程精髓**：
   * **无死锁状态引擎（1-A）**：`State::init` 与 `State::get` 三原语分离（彻底消灭异步 `OnceCell` 可重入自死锁）、三信号量物理隔离（避免重度下载饿死前台 UI 请求）、SQLite 写事务强制 `BEGIN IMMEDIATE` + 迁移前 `VACUUM INTO` / `-wal` 裸拷双模热备、以及重启期预挂载 7 步幂等目录迁移机。
   * **五层实例并发锁与无漂移 CAS 外键钉住（1-A）**：分域 `InstanceLocks` + 全局严格锁序 + `tokio::task_local!` 安装协程重入豁免 + `FileWatcher` 四级防风暴漏斗；用 `store_retained_refs` (`ON DELETE RESTRICT`) 取代极易并发失步的手工 `ref_count` 整数列，并采用 Win32 `FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES` 句柄神技破解 Windows NTFS 只读硬链接删除难题。
   * **四态可取消长任务与原子恢复闭环（1-B）**：`Running / Paused / Canceling / Finishing`（保护最终提交临界区不可腰斩）、`mpsc::channel(1)` 阻塞解压背压秒断、`TempPath` RAII 异步主协程 `persist`、范围快照备份（天然排除 `saves/`）与 `#![warn(clippy::large_futures)]` 防 Windows 栈溢出红线。
   * **跨架构运行时感知与底层护航（1-C）**：以实测 `java_arch` 驱动 `Os::native_arch`（完美兼容 Apple Silicon Rosetta 与 Windows ARM64 `Java < 17 -> x64` 仿真）、启动前 `missing_runtime_file` 缺件自愈、`-XX:+PerfDisableSharedMem` 消除杀软扫 `%TEMP%` 引起的周期性掉帧。
   * **工业级路径穿越纵深防御（1-C）**：涵盖 28 个 Windows 保留设备名（含 `COM¹..³`）、Win32 尾部点/空格截断陷阱、NTFS `:ads` 数据流及父目录链 `LSTAT` 防二阶软链接跳板。

2. **通过逐行审阅提前排掉的十大上游真实暗雷（MorphCraft 弯道超车点）**：
   * 排掉了旧版 `Drop` 内 `tokio::spawn` 发事件 + 前端无代数锁回拉导致的 **99% 永久幽灵进度条**，以及 `postcard-bindgen` 非 ASCII 中文乱码大坑（MorphCraft 采用 `tauri-specta` + 20Hz 脏采样批推 + 全局单调 `seq: u64`）；
   * 排掉了 **`AsyncBufReadExt::read_line` 遇中文 Windows GBK 字节当场掐断日志管道** 与 `stderr` 套 XML 解析遇 `<` 暴毙的本土化致命伤；
   * 排掉了 **Windows 下用 POSIX `shlex::split` 拆 Hook 命令吞光路径反斜杠 `\`**、手选 `java.exe` 拼出 `java.exe\javaw.exe`、`"\n"` 替换压扁 `"Windows 10"`、`${game_assets}` 指错目录导致远古版无声、`parse_rules` 多 `Allow` 求交集、带 Classifier Maven 库去重错乱、共享 `natives` 多开锁死、关启动器后游玩时长永久漏记、多镜像下载 SHA-512 校验脱节不回退、以及 `.mrpack` `overrides/` 与 `client-overrides/` 按 ZIP 物理顺序反向覆盖等 10 处隐蔽 Bug！

3. **开源许可证边界备忘**：
   * `packages/app-lib` (`theseus`) 为 **`GPL-3.0-only`**，而子库 `packages/modrinth-sandbox`（含 Win32 `CreateProcessW` 参数转义与沙箱机制）为 **`MIT OR Apache-2.0`**。MorphCraft 将对 `theseus` 的优秀设计采用纯自研改进型 Rust 代码实现（并在 `00_SYNTHESIS_PLAN.md` 最终敲定主仓库协议条款与 `THIRD_PARTY_NOTICES.md` 完整署名清单）。下一站可正式推进至 **第 2 站：XMCL (`MIT`)**。
