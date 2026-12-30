# 第 2 站：X Minecraft Launcher (`XMCL`) 底层源码深度精读笔记

* **上游仓库**：`https://github.com/Voxelum/x-minecraft-launcher`（本地隔离路径：`d:\launcher-references\xmcl`）
* **精读基准 Commit Hash**：`5432175703c7e2c583c10f4e1fd1a71aca7e657d`
* **核心子包与运行时模块**：`packages/{resource,sqlite,instance,utils,yauzl,unzip,system,asm,mod-parser,resourcepack,curseforge,installer}` 及 `xmcl-runtime/{resource,instance,instanceIO,market,resourcePack,modpack,install,infra,util,app}`
* **上游开源协议与版权归属**：
  * 依据根目录 `LICENSE:L1-L21` 声明，XMCL 全库采用宽松的 **`MIT License` (`MIT`)**，版权归属 `Copyright (c) 2023 ci010 (cijhn@hotmail.com)`。
  * **许可证兼容性结论**：`MIT` 与 MorphCraft 主协议 **`GPL-3.0-or-later`** 完全单向兼容。MorphCraft 可直接借鉴、移植或改良其状态机、数据结构、容错算法与边角防崩策略；凡直接移植算法或状态机逻辑的 Rust 模块（如 `crates/core-storage`、`crates/core-db`、`crates/core-installer`、`crates/core-p2p`），须在对应源文件头部及根目录 `THIRD_PARTY_NOTICES.md` 中完整保留 `Copyright (c) 2023 ci010` 版权声明与 `MIT` 许可文本。

---

## Stage 2-A：全局 CAS 资源池、Inode 快速验签与跨盘硬链接降级引擎

### 0. 资源管理、SQLite 索引与实例文件链接模块拓扑全景

在 `54321757` 版本（Resource Architecture V3）中，XMCL 已彻底废弃早期的 JSON 资源清单与重型 WASM SQLite Worker，演进为**「主进程单连接原生 `node:sqlite` (`WAL` + `EXCLUSIVE`) + 独立 CPU 哈希/解析 Worker 池 + 基于 `(domainedPath, ino, mtime)` 快照表的分布式跨实例硬链接虚拟 CAS 架构」**：

```text
xmcl/
├── patches/
│   └── atomically@2.0.3.patch                    # 针对 Windows AppX 虚拟化同目录 rename 抛 EXDEV 的备份拷贝+回滚补丁
├── packages/
│   ├── resource/                                 # 【核心包 1】无状态资源索引、Inode 快照与目录监听核心引擎
│   │   ├── schema.ts                             # SQLite 5 表契约 (resources / tags / uris / icons / snapshots)
│   │   ├── File.ts & Resource.ts                 # 物理文件 stat 模型 (含 ino/mtime/size) 与 V3 Resource 领域实体
│   │   ├── ResourceDomain.ts & ResourceMetadata.ts # 四大资源域优先级与 Modrinth(Base62)/CurseForge 引用防污染校验器
│   │   ├── ResourceManager.ts                    # 快照查询、Inode/Hash 反查、失效校验与目录 Watcher 注册中枢
│   │   └── core/
│   │       ├── migrate.ts                        # v1 ~ v2.7 数据库迁移、缺表自愈 (#1429) 与 v2.1 剔除 ctime/size 演进
│   │       ├── takeSnapshot.ts                   # 文件哈希/魔数采样入库与 isSnapshotValid (ino + mtime) 快速验签
│   │       ├── watchResourcesDirectory.ts        # 冷启动秒扫 (domainedPath || ino 命中)、原生 ReadDirectoryChangesW 监听与 parseError 负缓存 (#1453)
│   │       ├── hashResource.ts                   # 1.31MB 阈值分流哈希与 4100 字节头部截断魔数嗅探 (防大包全流扫描)
│   │       ├── getOrParseMetadata.ts & upsertMetadata.ts # 元数据按 sha1 缓存复用、损坏归档异常持久化与事务写入
│   │       ├── shouldIgnoreFile.ts               # .disabled 后缀剥离白名单与配置杂项过滤 (#1448)
│   │       └── sweepCorruptedRefs.ts             # 启动期清洗历史脏平台 ID 防止批量 API 400 团灭
│   ├── sqlite/
│   │   ├── NodeSqliteDriver.ts                   # 单连接异步互斥锁、SQLITE_CORRUPT 自动移走重建与句柄热替换自愈
│   │   └── helper.ts                             # JSONPlugin (修复 typeof null === 'object' 写进字符串 'null' 的经典坑)
│   ├── instance/
│   │   ├── files_handler.ts                      # 三目录事务模型 (workspace/backup/instance)、file:// 任意文件外带防御与大小写冲突检测
│   │   ├── files_discovery.ts                    # 基于 getSnapshotsByIno 的实例导出秒级免哈希装饰器与 Windows 盘符保留名过滤
│   │   ├── files_delta.ts                        # 基于 oldInstallTime < file.mtime + Checksum 的原地升级三向差异计算
│   │   └── duplicate.ts                          # 实例克隆同盘 (stat.dev) 硬链接资源域 vs 独立复制配置/存档分流器
│   └── utils/
│       ├── WorkerQueue.ts                        # 带任务合并 (merge)、EMFILE/EBUSY 抖动重试与队首并发抢占修复的异步工作队列
│       └── AggregatorExecutor.ts                 # 500ms 节流批处理状态推送器
└── xmcl-runtime/
    ├── resource/
    │   ├── pluginResourceWorker.ts               # resources.sqlite 初始化、SQLITE_BUSY(5)/LOCKED(6) 防误删退避与生命周期管理
    │   ├── resource.worker.ts & fingerprint.ts   # 64 并发 graceful-fs CPU Worker (SHA1 / CRC32 / CurseForge MurmurHash2)
    ├── util/
    │   └── fs.ts                                 # 硬链接/软链接/Junction/复制多级降级原语与 Copy-on-Write 解耦函数族
    ├── instance/
    │   ├── AbstractInstanceDomainService.ts      # 实例域基类：共享目录软链/合并、单文件硬链接安装与市场元数据回填
    │   ├── InstanceModsService.ts                # .jar <-> .jar.disabled 原地原子重命名启停控制器
    │   ├── InstanceOptionsService.ts             # options.txt 跨实例硬链接共享与 unHardLinkFiles 写时复制解耦
    │   └── utils/readLinkSafe.ts                 # Windows Junction readlink 返回 \\?\ 前缀剥离规范化比对器
    ├── resourcePack/
    │   └── pluginResourcePackLink.ts             # 游戏启动前按 options.txt / iris.properties 自动从全局池补链材质与光影中间件
    ├── market/
    │   ├── pluginMarketProvider.ts               # 市场下载前 URI->SHA1->Snapshot 跨实例硬链接复用 (含二次哈希防篡改校验)
    │   └── downloadStaged.ts                     # 同盘 .pending- 私有目录暂存下载 + 原子 rename 发布器
    └── instanceIO/
        ├── InstanceInstallService.ts             # 整合包/批量文件渐进式提交 (256 批/1s 刷盘)、计划抢占 (Supersede) 与删实例中止握手
        └── utils/
            ├── linkInstanceFiles.ts              # 批量硬链接执行器与源文件蒸发 (ENOENT) 自动回退下载队列机制
            └── pendingInstall.ts                 # Windows EPERM/EACCES/EBUSY 指数退避原子状态落盘器
```

---

### 1. 分布式虚拟 CAS 存储拓扑与 Inode (`ino`) + `mtime` 零重算秒级验签引擎

#### 1.1 物理存储组织范式：无中央裸池的「分布式原名文件 + 全局 `snapshots` 虚拟 CAS」

* **上游源码定位**：
  * `xmcl-runtime/resource/pluginResourceWorker.ts:L101-L107` -> `const dbPath = join(app.appDataPath, 'resources.sqlite')`
  * `xmcl-runtime/infra/image_store.ts:L10-L33` -> `class ImageStorage::addImage`
  * `xmcl-runtime/instance/AbstractInstanceDomainService.ts:L28-L31, L127-L176` -> `getSharedDirectory()`, `install()`
  * `xmcl-runtime/market/pluginMarketProvider.ts:L56-L145` -> `getSnapshotByUris()`, `ensureTheFile()`, `downloadFile()`
  * `xmcl-runtime/instanceIO/InstanceInstallService.ts:L373-L377` -> `getCachedResource(sha1)`

* **核心机制拆解**：
  与传统启动器（及第 1 站 `theseus`）建立中央裸哈希文件池（如 `blobs/<sha1>`）不同，XMCL V3 对游戏资源采取了极具特色的**「物理原名分布式驻留 + SQLite 双表虚拟内容寻址」**架构：
  1. **唯一保留纯哈希裸文件池的子系统是图标缓存（`ImageStorage`）**：从 Mod / 材质包内提取出的图标二进制流计算 `sha1` 后，直接以 `<appData>/resource-images/<sha1>` 裸文件名落盘（若传入本地路径则调用 `linkOrCopyFile`），对外统一暴露 `http://launcher/image/<sha1>` 自定义协议 URL。
  2. **四大核心资源域（`mods`、`resourcepacks`、`shaderpacks`、`schematics`）均以原始文件名直接存放在业务目录**：
     * **实例私有目录**：`<gameData>/instances/<instanceName>/<domain>/<fileName>`（以及通过 `linkedDirectories` 接管的外部 MultiMC / Prism / CurseForge / Modrinth 实例目录，`linkedDirectoryScanner.ts:L66-L185`）。
     * **全局共享域目录**：`<gameData>/mods`、`<gameData>/resourcepacks`、`<gameData>/shaderpacks`、`<gameData>/saves`。
  3. **跨实例零拷贝去重（Peer-to-Peer Instance Hardlinking）**：
     * 全局索引库 `<appData>/resources.sqlite` 用 `snapshots` 表记录**每一个已知物理路径（`domainedPath`）对应的 `ino`、`mtime` 与 `sha1`**，用 `resources` 表以 `sha1` 为主键存储解析后的 Mod 元数据与平台 Project/Version ID。
     * 当玩家在新实例安装市场 Mod（`pluginMarketProvider.ts:L56-L101`）或导入整合包（`InstanceInstallService.ts:L373-L377`）时，引擎先通过 `sha1`（或 `uris` 表反查 `sha1`）调用 `resourceManager.getSnapshotsByHash([sha1])`，在**本地所有已有实例和全局共享目录**中搜寻存活的物理文件（优先匹配同目录文件，否则取任意存活实例中的第一个副本 `existed[0]`），校验通过后**直接从旧实例的 `mods/xxx.jar` 向新实例的 `mods/xxx.jar` 建立硬链接（Hardlink）**！
  4. **索引库与数据根目录物理分离**：`resources.sqlite` 固定存放在系统 `appDataPath` 而**绝不放入可迁移的 `gameDataPath`**（`pluginResourceWorker.ts:L101-L106`）。源码注释明确解释：当用户将大容量游戏数据目录从 C 盘迁移到 D 盘时，依赖路径的快照行本就失效，不搬迁 SQLite 库可避免跨盘移动正在占锁的 WAL 数据库文件，迁移后依托新目录冷启动扫描即可重建快照。

* **魔鬼细节 / 隐藏防崩点**：
  * **无中央只读锚点引发的「共享 Inode 篡改隐患」与被迫二次算哈希**：
    因为 XMCL 的源文件直接躺在其他实例的可写 `mods/` 目录中且**未设置只读属性（`readonly`）**，一旦某个实例中的文件被外部程序原地覆写，所有硬链接副本都会被静默污染。为此，`pluginMarketProvider.ts:L76-L83` 在通过 `validateSnapshotFile(snapshot)` 校验完 `ino` 与 `mtime` 后，**不敢完全信任 `snapshot.sha1`，被迫在市场复用路径上又调用了一次 `await hashWorker.hash(cachedFile.path, cachedFile.size) !== sha1` 重新计算全文件 SHA1**！这暴露出“无只读封存的跨实例直链”在安全性与信任链上的天然短板。
  * **最后一个实例删除即丢失本地缓存**：由于没有中央 `store/blobs/` 持有一份保底引用，当玩家删掉唯一装有某大体积 Mod 的实例后，OS 硬链接计数归零直接释放磁盘文件（尽管 `resources` 表里还留着元数据），下次新建实例安装同款 Mod 时必须重新联网下载，也无法支撑离线历史快照秒级回滚。

#### 1.2 基于 `ino` + `mtime` 的秒级哈希跳过算法与 `v2.1` 剔除 `ctime` 的血泪教训

* **上游源码定位**：
  * `packages/resource/core/getFile.ts:L7-L21` -> `getFile(path, fileName)`
  * `packages/resource/core/migrate.ts:L193-L205` -> `const v21: Migration` (`dropColumn('ctime')`, `dropColumn('size')`)
  * `packages/resource/core/takeSnapshot.ts:L10-L104` -> `takeSnapshot(...)`, `isSnapshotValid(file, snapshot)`
  * `packages/resource/core/watchResourcesDirectory.ts:L31-L143` -> `getFilesStatus()`, `revalidate()`
  * `packages/resource/core/hashResource.ts:L7-L83` -> `hashResource()`, `hashAndFiletypeResource()`
  * `packages/instance/files_discovery.ts:L177-L205` -> `decorateInstanceFiles()`

* **核心机制拆解**：
  当玩家手动往实例 `mods/` 拖入数百个 `.jar`，或启动器冷启动挂载实例目录时，`watchResourcesDirectory` 触发 `revalidate()` 执行三级零重算流水线：
  1. **单次并发 `stat` 与双键 SQL 批量拉取（`getFilesStatus`）**：
     * `readdir(dir)` 过滤掉无关后缀（`shouldIgnoreFile`）后并发 `stat` 获取所有文件的 `{ path, size, mtime: mtimeMs, ino }`。
     * 收集所有文件的 `inos` 数组，执行单条批量查询：
       ```sql
       SELECT * FROM snapshots WHERE domainedPath LIKE '<dir>%' OR ino IN (<inos...>)
       ```
     * 在内存中同时构建两张哈希表：按相对路径索引的 `records[domainedPath]` 与**按 Inode 索引的 `inoMap[ino]`**。
  2. **路径或 Inode 双路短路命中（`records[domainedPath] || inoMap[file.ino]`）**：
     * 对目录内每个文件先查 `records[domainedPath]`，未命中则查 `inoMap[file.ino]`！
     * **关键加速收益**：
       1. 玩家将 `sodium.jar` 禁用为 `sodium.jar.disabled`（路径变化但 `ino` 不变）-> **`inoMap` 瞬间命中**；
       2. 从实例 A 硬链接 200 个 Mod 到新实例 B（新实例所有 `domainedPath` 均不在库中，但 200 个 `ino` 全部已在实例 A 建过快照）-> **`inoMap` 100% 瞬间命中**；
       3. 导出整合包或生成实例清单时（`decorateInstanceFiles`），直接调用 `getSnapshotsByIno(inos)` 批量把 `ino` 映射为 `sha1`，**几百个 Mod 导出 Manifest 耗时从数秒压缩至几毫秒**！
     * 命中记录后检查 `record.mtime < file.mtime`（对应 `isSnapshotValid` 中的 `file.ino === snapshot.ino && snapshot.mtime >= file.mtime`）：只要文件修改时间未前进，直接认定字节未变，彻底跳过 Worker 哈希计算与 ZIP 解析！
  3. **未命中文件的冷路径流式哈希与头部截断魔数嗅探（`hashAndFiletypeResource`）**：
     * 派发至拥有 `gracefulify(fs)` 句柄耗尽保护与 `HASH_CONCURRENCY = 64` 并发上限的 `resource.worker.ts` 线程，并按资源域赋予调度优先级（`Mods: -1 > ResourcePacks: -2 > ShaderPacks: -3 > Other: -4`）。
     * **1.31 MB 分流阈值（`THREASHOLD = 65536 * 20` = `1,310,720` Bytes）**：
       * `size <= 1.31 MB`：单次 `readFile` 读入 Buffer 计算 SHA1，并截取前 `4100` 字节喂给 `fileTypeFromBuffer` 识别真实文件魔数（如 `zip`、`png`）。
       * `size > 1.31 MB`：使用 `createReadStream` 流式 `pipeline(stream, hash)`，同时在 `data` 事件监听器中**仅累积前 `4100` 字节后立即将 `headerChunks = undefined` 置空释放闭包引用**——源码注释指出，此前将完整大文件流 pipe 进 `fileTypeStream` 会导致其扫描整个 ZIP 的 Data Descriptors 并在每个 chunk 分配非池化 Buffer，引发严重 GC 停顿与耗时劣化。

* **魔鬼细节 / 隐藏防崩点（含源码级抓虫发现！）**：
  * **血泪教训 1：为什么 `migrate.ts` 的 `v21` 专门删掉了 `snapshots.ctime`？**
    在 POSIX（ext4/APFS）和 Windows NTFS 上，**每当对已有文件新建一个硬链接（`link`）或删除一个硬链接（`unlink`）时，内核会修改该 Inode / MFT 记录的链接计数 `nlink`，从而强制刷新 `ctime`（Change Time）**！XMCL 早期把 `ctime` 存入 `snapshots` 参与校验，结果每把 Mod 硬链接到一个新实例，原实例的 `ctime` 就会变大，引发全实例连锁缓存雪崩重算哈希！**铁律：文件哈希缓存严禁将 `ctime` 作为失效判据！**
  * **隐藏陷阱 2（上游现存风险）：JavaScript 53-bit `Number` 截断 Windows 64-bit `FileIndex` 及跨分区 / `ino == 0` 碰撞！**
    1. Windows NTFS 的 `nFileIndex` 是 64 位无符号整数（高 16 位为 MFT Sequence Number，低 48 位为 MFT Record Number；ReFS 更是 128 位 `FILE_ID_128`）。Node.js 默认 `stat()`（未开 `{ bigint: true }`）与 XMCL 的 `NodeSqliteDriver.ts:L55-L61`（`typeof value === 'bigint' ? Number(value) : value`）均将其强转为 IEEE-754 双精度浮点数（安全整数上限仅 `2^53 - 1`）。在长期高频增删文件的老旧 NTFS 分区上，当 Sequence Number 超过 `32`（即总值 `> 2^53`）时，低位比特会被静默舍入，导致两个完全不同的文件在 JS 层拿到相同的 `stat.ino`！
    2. **缺失 `dev`（卷序列号）与 `ino == 0` 守卫**：`snapshots` 表没有记录文件所在的设备/分区号 `dev`，且 `inoMap[file.ino]` 未排除 `ino === 0`。在 FAT32 / exFAT / 部分 SMB 网络映射盘或虚拟文件系统中，`stat.ino` 可能恒为 `0`（导致所有文件全部碰撞到同一条 `ino = 0` 快照！）；即便在正常双 NTFS 分区（如 C 盘和 D 盘各有实例）下，不同分区的 MFT 序号各自从 0 开始独立分配，极易出现 C 盘某配置文件与 D 盘某 Mod 拥有相同 `ino` 的跨卷碰撞！
    3. `v21` 在删掉 `ctime` 时顺手把 `size` 也删了——若外部解压工具覆写文件后调用 `utimes` 还原了归档内的旧 `mtime`，仅比对 `ino + mtime` 会漏检长度变化。
  * **隐藏陷阱 3（上游源码 Bug 抓虫）：`takeSnapshot.ts:L45-L64` 漏写 `.execute()`**：
    在 `takeSnapshot` 重新计算某文件的 SHA1 后，作者原本写了一段查询 `WHERE domainedPath != ? AND ino = ?` 并批量 `insertInto('snapshots')...onConflict(...).doUpdateSet(...)` 来同步刷新同 Inode 兄弟快照的代码，但 **Kysely 链式构造器末尾漏掉了 `.execute()`**，导致该同步更新分支在运行时实际上是一个永不触发 SQL 的空操作（No-op）。

* **MorphCraft 吸纳落位方案**：
  * **存储架构定型（强强融合）**：
    1. **物理层坚持 `SPECIFICATION.md` 4.1 节的中央只读锚点池 `store/blobs/<sha256前2位>/<完整sha256>`**：所有入库资源校验通过后移入 `store/blobs/` 并立即设置 **`readonly = true`**，从根源上消灭 XMCL 被迫二次算哈希防篡改的痛点，并确保历史时间机器快照（`instance_snapshots`）随时拥有离线秒级回滚锚点。
    2. **索引层全面吸纳 XMCL 的 `snapshots` 快速验签思想，在 `crates/core-db` 新增 `fs_file_cache` 表**（补充至 `SPECIFICATION.md` 4.3 节），专门为所有实例 `mods/`、`resourcepacks/`、`shaderpacks/` 目录提供冷启动零重算秒扫与 `.disabled` 重命名零开销识别！
  * **Rust 跨平台 64-bit `dev_id + ino + size + mtime` 精确验签设计（落位 `crates/core-storage/src/fs_fingerprint.rs`）**：
    * 彻底规避 JS 53-bit 精度截断与跨盘碰撞：
      * **Unix (`#[cfg(unix)]`)**：通过 `std::os::unix::fs::MetadataExt` 提取 `(meta.dev(), meta.ino(), meta.len(), mtime_ns)`。
      * **Windows (`#[cfg(target_os = "windows")]`)**：打开无阻塞属性句柄（`FILE_READ_ATTRIBUTES | FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`，不触发杀软全文件扫描，也不阻塞游戏读写），优先调用 `GetFileInformationByHandle` 获取 `dwVolumeSerialNumber` (`u32 -> u64`) 与 64 位 `(nFileIndexHigh << 32) | nFileIndexLow` (`u64`)（若在 ReFS 上支持 `GetFileInformationByHandleEx(FileIdInfo)`，可将 128 位 `FILE_ID_128` 折叠或存为 `BLOB(16)`；当高 64 位非零且无法无损压缩进 `u64` 时视为不可用退化至路径匹配）。
    * **铁律防呆判据**：
      ```rust
      /// 文件物理指纹（严禁包含 ctime，防止 hard_link 改变 nlink 时冲刷缓存）
      pub struct FileStatFingerprint {
          pub dev_id: u64,       // Windows VolumeSerialNumber / Unix st_dev
          pub ino: u64,          // Windows 64-bit FileIndex / Unix st_ino (0 表示文件系统不支持)
          pub file_size: u64,
          pub mtime_ms: i64,
      }
      ```
      1. 当 `dev_id != 0 && ino != 0` 时：允许按 **`(dev_id, ino, file_size)` 且 `cached.mtime_ms == current.mtime_ms`**（精确相等而非 `>=`，防止解压工具回拨时间戳漏检！）进行跨路径/重命名秒级命中；更进一步，若某实例文件的 `(dev_id, ino)` 直接等于 `store/blobs/<sha256>` 锚点文件的 `(dev_id, ino)`，则**连 `mtime` 都无需怀疑，100% 确定它就是未经解耦的原装只读硬链接**！
      2. 当 `ino == 0` 或句柄获取失败（FAT32 / exFAT / SMB 网络盘）时：**严禁走 `ino` 索引查询**，仅允许按 `(instance_id, relative_path, file_size, mtime_ms)` 精确匹配路径缓存，失配则走流式哈希线程池（`rayon` / `tokio::task::spawn_blocking` + 64KB 栈缓冲 + 前 4100 字节魔数嗅探）。

---

### 2. 硬链接（Hardlink）、符号链接（Symlink/Junction）与物理复制（Copy）多级降级状态机

#### 2.1 单文件链接与替换状态机：错误码分支、超时熔断与 Copy-on-Write 解耦

* **上游源码定位**：
  * `xmcl-runtime/util/fs.ts:L222-L366` -> `isSameFile`, `linkOrCopyFile`, `linkWithTimeout`, `isInSameDisk`, `linkWithTimeoutOrCopy`, `isHardLinked`, `hardLinkFiles`, `unHardLinkFiles`
  * `xmcl-runtime/instanceIO/utils/linkInstanceFiles.ts:L10-L86` -> `handleLink`, `linkInstanceFiles`
  * `xmcl-runtime/instance/AbstractInstanceDomainService.ts:L127-L166` -> `AbstractInstanceDomainService::install`
  * `packages/instance/duplicate.ts:L39-L90` -> `duplicateInstance`
  * `patches/atomically@2.0.3.patch:L95-L156` & `xmcl-runtime/instanceIO/utils/pendingInstall.ts:L33-L47` -> `writeInstallState`

* **核心机制拆解**：
  XMCL 针对不同场景构建了多层文件链接与安全替换策略：
  1. **目标文件已存在（`EEXIST`）时的 Inode 幂等跳过与「先 `unlink` 后重建」防污染铁律**：
     * 在 `linkInstanceFiles.ts:L20-L33` 与 `AbstractInstanceDomainService.ts:L143-L155` 中，链接前先并行 `stat(src)` 与 `stat(dest)`：
       * 若 `dest` 已存在且 **`destStat.ino === srcStat.ino`**：证明目标文件本就是源文件的硬链接，**零磁盘写入直接幂等成功**。
       * 若 `dest` 已存在但 **`destStat.ino !== srcStat.ino`**：**必须先调用 `unlink(dest)` 删除目标目录项，再重新执行硬链接或复制**！绝不能直接打开 `dest` 覆写字节，否则若旧 `dest` 还硬链接到了其他实例，原地覆写会瞬间把其他实例的旧版文件一起篡改。
  2. **跨盘预判与硬链接失败降级**：
     * **快速同盘跳过**：`duplicateInstance`（`duplicate.ts:L39`）通过 `(await stat(instancePath)).dev === (await stat(newPath)).dev` 判断是否同卷；跨卷时连 `link()` 系统调用都不尝试，直接走 `copyFile` 省去内核报错往返开销；同卷时仅对 **`mods/`、`resourcepacks/`、`shaderpacks/`** 执行 `link(src, dest).catch(() => copyFile(src, dest))`，而对 `config/`、`options.txt` 等可变文件强制走独立 `copyFile`！
     * **1500ms 硬链接超时熔断（`linkWithTimeoutOrCopy`）**：为 `fs.link(from, to)` 包裹 1500ms 定时器，超时抛出 `TimeoutError` 后与 `EXDEV` 一并降级至 `copyFile(from, to)`，防止部分网络挂载盘、云盘占位符（OneDrive Files On-Demand）或第三方杀软 Minifilter 驱动拦截硬链接系统调用引发长时间假死。
     * **源文件竞态蒸发回退（`ENOENT` -> `unhandled` 队列）**：在整合包并发安装（`linkInstanceFiles.ts:L66-L77`）中，若查库命中的缓存源文件在实际执行 `link` 前被用户手动删除（抛 `ENOENT`），不会炸毁整包安装任务，而是推入 `unhandled` 列表交由下游 `InstanceFileOperationHandler` 自动无缝回退至 ZIP 解压或 HTTP 下载通道！
  3. **可变共享文件的显式 Copy-on-Write 解耦原语（`isHardLinked` / `hardLinkFiles` / `unHardLinkFiles`）**：
     * 针对玩家可选“跨实例共享游戏设置（`options.txt`）或服务器列表（`servers.dat`）”的场景（`InstanceOptionsService.ts:L264-L286`）：
       * 开启共享：`hardLinkFiles(root, inst)` 将全局 `options.txt` 硬链接至实例目录；
       * 状态探活：`isHardLinked(root, inst)` 实时对比两边 `stat.ino` 是否一致（若某个 Mod 或外部编辑器用 `.tmp + rename` 改写了某实例的 `options.txt`，`ino` 自动分离，UI 即可感知该实例已脱离全局共享）；
       * 关闭共享（解耦）：`unHardLinkFiles(root, inst)` 检查若 `rootStat.ino === instanceStat.ino`，先 `unlink(inst)` 断开共享 Inode，再 `copyFile(root, inst)` 生成独立物理副本！

* **魔鬼细节 / 隐藏防崩点（含两处上游源码 Bug 警示！）**：
  * **上游 Bug 警示 1：`linkWithTimeoutOrCopy` 遗漏 `EMLINK` / `EPERM` 降级且静默吞错（`fs.ts:L296-L305`）**！
    逐行核查 `linkWithTimeoutOrCopy` 可见：
    ```ts
    export async function linkWithTimeoutOrCopy(from: string, to: string, timeout = 1500) {
      try {
        await linkWithTimeout(from, to, timeout)
      } catch (e) {
        if (e instanceof Error && (e.name === 'TimeoutError' || (isSystemError(e) && e.code === 'EXDEV'))) {
          await copyFile(from, to)
        }
        return e // <-- 致命缺陷：非 TimeoutError/EXDEV 时既未 copyFile，也未 throw e！
      }
    }
    ```
    当同一热门前置 Mod（如 Fabric API）在同盘创建超过 **NTFS 1023 个硬链接上限（POSIX `EMLINK` / Win32 `ERROR_TOO_MANY_LINKS = 1142`）**，或实例位于同盘符挂载的 **exFAT / FAT32 分区（不支持硬链接，抛 `EPERM` / `EINVAL` / `ENOSYS` / Win32 `ERROR_INVALID_FUNCTION = 1`）** 时，`linkWithTimeoutOrCopy` **不会降级为 `copyFile`，甚至把错误作为返回值吞掉不抛异常**，导致目标 Mod 文件直接缺失！反观同文件内的 `linkOrCopyFile`（对非 `EEXIST` 的所有链接错误一律 fallback 到 `copyFile`）以及 `duplicate.ts` 的 `.catch(() => copyFile)` 才是完备的降级逻辑。
  * **上游 Bug 警示 2：`isInSameDisk` 的 Windows 首字符盘符比较缺陷（`fs.ts:L287-L294`）与 `isSameFile` 切片偏移 Bug（`fs.ts:L240-L248`）**：
    1. `isInSameDisk` 在 Windows 上写的是 `from[0] === to[0]`：既没有 `.toLowerCase()`（`C:\...` 与 `c:\...` 会被误判为跨盘白白触发全量复制！），也无法识别 **NTFS 文件夹挂载点（Volume Mount Point，例如把第二块 SSD 挂载到 `C:\Games\`）** 和 UNC 路径 `\\server\share`！
    2. `isSameFile` 中双文件分块对比写了 `buffer.subarray(131072, read2)`（把长度 `read2` 误传给了 `end` 索引参数，导致 `subarray(131072, <=131072)` 恒为空 Buffer）且循环条件 `currentRead === 262144` 永远不成立（单次最多读 `131072`）。
  * **Windows 原子写重命名的两大深水坑（杀软瞬时占锁 + AppX 沙箱同目录抛 `EXDEV`）**：
    1. `pendingInstall.ts:L33-L47 -> writeInstallState`：在 Windows 上写入 `.tmp` 后立刻 `rename(temporary, path)` 极易因 FileWatcher 或 Windows Defender 正在读取旧文件而抛出 `EPERM` / `EACCES` / `EBUSY`！XMCL 专门在 `win32` 下做了 **最多 5 次指数退避重试（`20ms -> 40ms -> 80ms -> 160ms -> 320ms`）**。
    2. `patches/atomically@2.0.3.patch:L95-L156`：在 Windows AppX / MSIX 容器虚拟化环境下，**即使是同一父目录下的 `.tmp` 重命名到目标文件，虚拟文件系统层也可能跨重定向层抛出 `EXDEV`**！XMCL 专门补丁实现了 `EXDEV` 安全降级事务：先将旧目标拷贝至 `backupPath` 并 `fsync` -> `copyFile(tempPath, filePath)` 并 `fsync` -> `unlink(tempPath)`；若写新文件时遇 `ENOSPC` 半截中断，自动从 `backupPath` 拷回并 `fsync` 无损恢复原文件！
  * **恶意整合包 `file://` 本地任意文件窃取漏洞防御（`packages/instance/files_handler.ts:L520-L566`）**：
    `#handleLink` 处理 `downloads[0]` 为 `file://` 协议的本地直链请求时，源码注释专门指出：若不校验哈希，恶意整合包可构造 `file:///C:/Users/<user>/.ssh/id_rsa` 将玩家电脑上的私钥硬链接进 `mods/` 目录，随后通过分享整合包或联机同步将其外带窃取！因此 XMCL **强制要求 `file://` 条目必须声明 `sha1`（及清单中存在的最强校验和如 `sha512`/`sha256`）并在链接前对源文件实算比对，无哈希或哈希不匹配一律拒绝链接并打印安全告警**！

#### 2.2 目录级链接降级与 Windows Junction / 盘符根保留名防崩机制

* **上游源码定位**：
  * `xmcl-runtime/util/fs.ts:L63-L220` -> `copyPassively`, `linkPassively`, `linkDirectory`, `linkOrCopyDirectory`
  * `xmcl-runtime/instance/utils/readLinkSafe.ts:L6-L36` -> `readlinkSafe`, `normalizeLinkTarget`, `isLinkTo`
  * `xmcl-runtime/instance/AbstractInstanceDomainService.ts:L74-L125` -> `linkShared`, `unlinkShared`
  * `xmcl-runtime/resourcePack/pluginResourcePackLink.ts:L9-L87` -> `ensureResourcePacksLinked`, `ensureShaderPacksLinked`
  * `packages/instance/files_discovery.ts:L34-L57` -> `WINDOWS_RESERVED_NAMES`, `isWindowsReservedName`
  * `xmcl-runtime/app/migrate.ts:L59-L133` -> `move`

* **核心机制拆解与魔鬼防崩点**：
  1. **共享材质/光影的「目录级 Junction + 启动前按需单文件硬链接」双轨机制**：
     * 玩家若开启实例材质/光影全局共享（`linkShared`），XMCL 会先将实例原有目录内的实体文件合并移入 `<gameData>/resourcepacks`（遇同名冲突自动重命名为 `${base}-${Date.now()}${ext}` 防覆盖），删空原目录后调用 `linkDirectory`：先尝试 `symlink(src, dest, 'dir')`，在 Windows 无特权抛 `EPERM` / `EISDIR` 时**自动无缝切换为免管理员权限的 NTFS `junction`（目录联接点）**！
     * 即使实例未做整目录软链，启动前中间件 `pluginResourcePackLink.ts` 也会解析实例的 `options.txt`（注意 `InstanceOptionsService.ts:L298-L333` 甚至专门写了个宽松状态机正则 `/\"((?:[^\"\\\\]|\\\\.)*)\"/g` 来抢救其他启动器崩溃写截断的 `resourcePacks:["vanilla","file/Foo.zip"` 残损行 `#1469`！）、`optionsshaders.txt`、`config/iris.properties` 与 `config/oculus.properties`，发现游戏已勾选但实例目录缺失的材质/光影包时，自动从全局池硬链接补齐！
  2. **Windows Junction `readlink` 的 `\\?\` 前缀失配陷阱（`readLinkSafe.ts:L18-L35`）**：
     * 在 Windows 上对 Junction 调用 `readlink` 返回的路径带有内核设备前缀 `\\?\D:\xmcl\resourcepacks`。直接做字符串比较会导致启动器误判链接指向了旧路径而将其误删重建！必须先剥离 `/^\\\\\?\\/` 再 `resolve` 归一化对比。
  3. **悬挂 Junction `UNKNOWN` 错误风暴与盘符根目录内核锁死文件过滤**：
     * 当用户把旧游戏的整个盘符根目录（如 `D:\`）选作导入源，或目录内含有目标盘已拔出的损坏 Junction 时：
       * Windows 内核锁定的根文件 `pagefile.sys`、`hiberfil.sys`、`swapfile.sys`、`System Volume Information`、`$RECYCLE.BIN`、`DumpStack.log.tmp` 等在 `lstat` 时直接抛 `EBUSY` / `EPERM` -> `WINDOWS_RESERVED_NAMES` 大小写不敏感黑名单提前拦截跳过（`files_discovery.ts:L34-L57`）。
       * 损坏的 Junction 在 `readdir` 时会抛出非标的 `e.code === 'UNKNOWN'` -> `copyPassively` / `linkPassively` 显式捕获 `['UNKNOWN', 'EBUSY', 'EACCES', 'EPERM', 'EIO']` 静默跳过损坏分支，保留其余正常文件传输，同时放行真正的致命错误 `ENOSPC`（磁盘已满，`fs.test.ts:L136-L147` 单元测试锁死该契约）。
  4. **严禁对实时读写目录（如 `saves/`）使用逐文件硬链接降级 + 数据迁移严禁 `stat` 穿透符号链接**：
     * `fs.ts:L148-L153` 警示：`linkOrCopyDirectory` 的逐文件硬链接/拷贝降级绝对禁止用于 `saves/` 存档目录，否则游戏运行期新建的区块文件无法同步回共享源，造成存档静默分裂损坏（`#1428` / `#1434`）。
     * `app/migrate.ts:L47-L76, L120-L125` 血泪警示：迁移数据根目录时**必须全程使用 `lstat` 而绝不能用 `stat`**！早期跟随符号链接导致先把共享根目录的 `versions/` 拷进实例，随后 `remove()` 顺着软链把共享根目录里的原版核心 `.jar` 彻底删空！且跨盘拷贝文件后必须调用 `utimes(to, atime, mtime)` 保留原修改时间，防止迁移后 `mtime` 全部变成当前时间导致缓存全量失效！
  5. **Windows 大小写不敏感路径冲突前置拦截（`files_handler.ts:L51-L85`, `deduplicateInstanceFiles.ts:L4-L8`）**：
     * Linux 制作的整合包常在 `config/` 或 `overrides/` 中同时包含 `Foo.cfg` 与 `foo.cfg`。在 Windows NTFS 默认大小写不敏感模式下并发写入会导致文件互相踩踏或校验和失配，因此在安装规划阶段即按 `path.toLowerCase()` 做碰撞检测与末尾覆盖去重。

* **MorphCraft 吸纳落位方案（落位 `crates/core-storage/src/linker.rs` & `atomic_io.rs`）**：
  * **严格遵循 `SPECIFICATION.md` 4.1 节跨盘降级铁律，并补齐 XMCL 踩过的所有边缘错误码**：
    * MorphCraft **对单文件绝不调用特权 `symlink_file`**；统一封装 `materialize_blob_to_instance(blob_path, dest_path) -> Result<LinkMode>` 状态机：
      1. **目标预检**：`std::fs::symlink_metadata(dest_path)`（对应 `lstat`，不跟随悬挂软链）：
         * 若目标已存在：提取 `(dest_dev, dest_ino)` 与 `blob_path` 的 `(src_dev, src_ino)` 比对；若完全一致且非 0，直接返回 `Ok(LinkMode::Hardlink)`（零 I/O 幂等跳过）；若不一致，先若目标带只读属性则临时清除该目录项/句柄只读阻断（注：Windows 下 `RemoveFile` / `DeleteFileW` 删除只读硬链接有时会报 `ERROR_ACCESS_DENIED`！这是结合第 1 站笔记的关键交叉防崩点：当 `store/blobs/` 设为 `readonly` 时，所有硬链接共享同一 MFT 只读标志；在 Windows 上 `unlink` 某实例内的硬链接若遇 `PermissionDenied` 且 `nlink > 1`，需注意 Win32 `SetFileAttributesW` 会影响 MFT 全局属性，更稳妥的做法是见下方第 3.3 节“NTFS MFT 共享属性修正或 `SetFileInformationByHandle(FileDispositionInfo)` 细节”！），执行 `unlink(dest_path)` 断开旧链接，绝不原地覆写！
      2. **同卷快速判定**：直接对比 `src_meta.dev_id == dest_parent_meta.dev_id`（`VolumeSerialNumber` 精确比对，彻底抛弃 XMCL 脆弱的首字母盘符比较，完美识别 NTFS 挂载点与大小写盘符）。若跨卷，直接进入第 4 步流式 Copy。
      3. **同卷硬链接尝试与全错误码无死角降级**：调用 `std::fs::hard_link(blob_path, dest_path)`（包裹在 `spawn_blocking` 中，防止慢速设备阻塞 Tokio Worker），捕获以下**全部可降级错误分支**无缝转入第 4 步物理 Copy（绝不重蹈 XMCL `linkWithTimeoutOrCopy` 漏捕 `EMLINK` 的覆辙）：
         * `io::ErrorKind::CrossesDevices` / Win32 `ERROR_NOT_SAME_DEVICE (17)` / POSIX `EXDEV`（跨分区 / AppX 虚拟层）；
         * `io::ErrorKind::TooManyLinks` / Win32 `ERROR_TOO_MANY_LINKS (1142)` / POSIX `EMLINK`（超出 NTFS 单文件 1023 硬链接上限！此时甚至可在 `store/blobs/` 旁自动派生一个 `<sha256>.overflow_1` 溢出硬链接种子，或直接降级为 Copy）；
         * Win32 `ERROR_INVALID_FUNCTION (1)` / `ERROR_NOT_SUPPORTED (50)` / POSIX `EPERM` / `EOPNOTSUPP` / `ENOSYS`（目标实例位于 FAT32 / exFAT 移动硬盘或网络文件系统）；
         * **致命错误原样上抛**：`ENOSPC` / `ERROR_DISK_FULL (112)`（磁盘空间不足）、`ENOENT`（源 Blob 丢失，触发重新下载自愈）。
      4. **物理复制降级（Staging Copy + 保留时间戳 + 写保护选项）**：先流式拷贝至同目录 `.morph_tmp_<uuid>` -> `sync_data()` -> 原子 `rename` 至 `dest_path`（遇 Windows 杀软瞬时 `EACCES`/`ERROR_SHARING_VIOLATION (32)` 执行 5 次 `20ms * 2^i` 指数退避重试；遇 AppX 罕见同目录 `EXDEV` 执行备份回滚拷贝），返回 `Ok(LinkMode::Copy)` 更新 `instance_files.link_mode = 'copy'`，并在 UI 顶部温和提示“当前实例与全局资源库位于不同磁盘分区，已自动切换为独立复制模式”。
  * **安全红线吸纳**：在 `crates/core-installer` / `crates/core-modplatform` 导入任何本地或第三方清单时，若存在本地路径引用（如 `file://`），强制校验强哈希匹配且禁止逃逸出允许的导入源沙箱目录，杜绝恶意包 `file://` 私钥窃取攻击。

---

### 3. 实例资源同步、`.disabled` 原子启停、SQLite 五表自愈架构与孤立资源 GC

#### 3.1 `.jar <-> .jar.disabled` 启停切换、原生单句柄目录监听与 `parseError` 负缓存防骚扰

* **上游源码定位**：
  * `xmcl-runtime/instance/InstanceModsService.ts:L25-L59` -> `InstanceModsService::enable`, `InstanceModsService::disable`
  * `packages/resource/core/shouldIgnoreFile.ts:L4-L60` -> `shouldIgnoreFile`, `ALLOWED_EXTENSIONS`
  * `packages/resource/core/watchResourcesDirectory.ts:L145-L577` -> `createWorkerQueue`, `createNativeWatcher`, `createWatcher`, `watchResourcesDirectory`
  * `packages/resource/core/getOrParseMetadata.ts:L33-L60` -> `handleParseError`
  * `packages/utils/WorkerQueue.ts:L36-L85` -> `WorkerQueue::workIfIdle`, `WorkerQueue::push`

* **核心机制拆解**：
  1. **多实例零干扰的 `.disabled` 原地重命名启停**：
     * `InstanceModsService` 对 `mods/` 目录下的文件通过 `fs.rename(file, file + '.disabled')` 与剥离后缀反向 `rename` 实现禁用与启用，并严格校验 `dirname(resource) === join(path, 'mods')` 防止越权操作外部文件。
     * **底层文件系统正交性**：因为硬链接的“文件名”存储在各自实例目录的 Directory Entry 中，而文件内容与引用计数存储在共享 Inode / MFT Record 中——实例 A 将 `sodium.jar` 重命名为 `sodium.jar.disabled` **仅修改实例 A 目录下的目录项名称，共享 Inode 的内容、`mtime` 与实例 B 下的 `sodium.jar` 目录项丝毫不受影响**！
     * `shouldIgnoreFile` 先剥离末尾 `.disabled` 后再校验真实扩展名是否属于各域白名单（`mods`: `.jar`/`.litemod`/`.zip`；`resourcepacks`/`shaderpacks`: `.zip`），既能让禁用态 Mod 正常被扫描展示在启动器列表中，又将 Mod 运行时释放在 `mods/` 根目录下的 `.toml`/`.cfg`/`.json`/`.txt`/`.pending`/`.rartemp` 杂项文件全部挡在 ZIP 解析器门外（彻底解决 Issue `#1448` 误解析配置文件狂报错的问题）。
  2. **Windows / macOS 原生单目录句柄监听（规避 Chokidar 千文件主线程卡顿）**：
     * `watchResourcesDirectory.ts:L291-L302`：在 `win32` 和 `darwin` 平台上，XMCL **彻底绕过 `chokidar`**，直接用原生 `fs.watch(path, { recursive, persistent: false })` 编写了 `createNativeWatcher`！源码注释指出：`chokidar` 在大型 `mods/` 目录（数百个 Mod）上会创建海量句柄导致主线程多秒级卡死，而原生 `fs.watch` 在 Windows 底层仅对应单个 OS 目录句柄的 `ReadDirectoryChangesW`（macOS 为 `FSEvents`）。
     * **50ms 事件防抖 + `EBUSY` 指数退避 + 500ms UI 批量节流**：文件事件触发后延迟 `50ms` 执行 `stat`（玩家拖入大文件尚未拷完遇 `EBUSY` 时按 `50ms -> 100ms -> 200ms` 自动退避重试 3 次），命中 `ino` 快照后经 `AggregateExecutor` 以 `500ms` 窗口聚合为 `ResourceActionTuple[]` 一次性批量同步至前端状态树。
  3. **损坏文件 `snapshots.parseError` 负缓存机制（解决 Issue `#1453` 重复报错风暴）**：
     * 玩家目录中常混有下载半截的损坏 `.jar` 或魔改 ZIP 头的付费材质包。首次解析抛出 `InvalidZipFileError` / `InvalidCentralDirectoryFileHeaderError` / `MultiDiskZipFileError` 等已知文件损坏异常时，`getOrParseMetadata` 将异常名写入 `snapshots.parseError` 列。
     * 此后无论前端重连或切回实例触发多少次 `revalidate()`，只要该文件的 `ino` 与 `mtime` 未变，扫描器直接读取 `parseError` 走内存去重（每会话最多向用户提示一次“某某文件已损坏”），**绝不再次推入解析 Worker 空耗 CPU**；一旦玩家用完好文件替换了它（`ino` 或 `mtime` 改变），`takeSnapshot` 自动将 `parseError` 重置为 `NULL` 重新解析并清除 UI 报错条！

* **魔鬼细节 / 隐藏防崩点**：
  * **`WorkerQueue.ts:L42-L54` 的 128 并发抢占队首灾难修复**：
    源码注释记录了一个极其经典的异步队列并发 Bug：早期 `WorkerQueue` 在 `await this.worker(job)` 完成后才调用 `this.queue.shift()`，结果当同步循环瞬间 `push()` 300 个解压任务时，128 个并发 Worker 协程在第一个 `await` 挂起前全部读到了同一个 `this.queue[0]`，导致同一个文件被 128 个写入流同时解压覆写崩溃！**必须在 `await` 之前同步 `shift()` 抢占任务所有权**，且支持 `isEqual` + `merge` 将同一路径在排队期间的多次元数据/URI 更新原地合并去重；遇到 `EMFILE` / `EBUSY` 时最多重试 7 次，每次退避 `1000ms + Math.random() * 2000ms` 随机抖动打散洪峰。

#### 3.2 SQLite 资源五表 Schema、锁竞争防误删自愈与 `typeof null === 'object'` 序列化陷阱

* **上游源码定位**：
  * `packages/resource/schema.ts:L1-L65` & `packages/resource/core/migrate.ts:L21-L282`
  * `xmcl-runtime/resource/pluginResourceWorker.ts:L38-L210` & `xmcl-runtime/resource/pluginResourceWorker.test.ts:L46-L75`
  * `packages/sqlite/NodeSqliteDriver.ts:L9-L234` & `packages/sqlite/helper.ts:L25-L64`
  * `packages/resource/core/sweepCorruptedRefs.ts:L25-L65`

* **核心机制拆解与魔鬼防崩点**：
  1. **五表正交归一化结构**：
     * `resources(sha1 PK, sha256 UNIQUE, name, forge, fabric, liteloader, quilt, neoforge, resourcepack, save, shaderpack, blueprint, MMCModpack, instance, github, curseforge, modrinth, gitlab)`；
     * `tags(sha1, tag, UNIQUE(sha1, tag))`；
     * `uris(sha1, uri, UNIQUE(sha1, uri))` —— **关键巧思**：把文件的 HTTP 下载 URL 及 `modrinth:<proj>:<ver>`、`curseforge:<modId>:<fileId>` 虚拟 URI 映射到 `sha1`。即使上游平台 API（如 CurseForge 某些接口或老整合包）未直接返回 SHA1，只要命中过该 URI，就能直接反查出本地已有 `sha1` 实现秒级硬链接免下载！
     * `icons(sha1, icon, UNIQUE(sha1, icon))`；
     * `snapshots(domainedPath PK, ino INDEXED, mtime, fileType, sha1 INDEXED, parseError)`。
  2. **严格区分「数据库被锁 (`SQLITE_BUSY`/`LOCKED`)」与「数据库物理损坏 (`SQLITE_CORRUPT`)」**：
     * 在 `pluginResourceWorker.ts:L38-L43, L115-L130` 中，通过位运算 `(errcode & 0xff) === 5 || (errcode & 0xff) === 6` 提取 SQLite 扩展错误码低 8 位识别 `SQLITE_BUSY` / `SQLITE_LOCKED`。
     * **血泪防崩点**：启动器热更新重启时，旧进程可能尚未完全释放 `EXCLUSIVE` WAL 锁。早期代码未区分锁冲突与文件损坏，一报错就把 `resources.sqlite` 重命名为 `.bk` 删库重建，白白毁掉用户完好的万级 Mod 索引！修复后遇锁冲突仅 `delay(100 * i)` 原地重试同一文件，**唯有命中 `CORRUPT_MESSAGES`（`database disk image is malformed` / `file is not a database`）时才移至 `.corrupt.<ts>.bk` 自愈建新库**。
     * 同时在 `migrate.ts:L21-L35` 增加 `PRAGMA table_info(snapshots)` 探活：防止历史上某次半截恢复留下了 Kysely 迁移记录表却丢了 `snapshots` 业务表，引发每次查询报错数千次的日志风暴（Issue `#1429`）。
  3. **JSON ORM 插件 `typeof null === 'object'` 毒化数据库事故（`migrate.ts:L240-L257`, `helper.ts:L45-L55`）**：
     * JS 中 `typeof null === 'object'` 为 `true`，XMCL 自研的 `JSONTransformer` 早期未判空直接 `JSON.stringify(node.value)`，导致写入 `parseError: null` 时把字面量字符串 `'null'` 写进了 `VARCHAR` 列！结果所有正常文件在下次重启时全部被判定为 `if (record.parseError)` 为真（错误码叫 `'null'`）而集体报废，不得不专门发 `v2.5` 迁移清洗 `WHERE parseError = 'null'`！在 Rust + `sqlx` 强类型 `Option<String>` 绑定下可从编译期免疫此类弱类型灾难。
  4. **脏外部平台 ID 启动清扫（`sweepCorruptedRefs.ts`）**：
     * 强制正则校验 Modrinth ID 为 8 位 Base62（`/^[0-9A-Za-z]{8}$/`）、CurseForge ID 为正整数，启动时自动将历史脏值置 `NULL`，防止单个脏 ID 混入批量查询请求触发服务端 `400 Bad Request` 拖垮整批 128 个正常 Mod 的元数据刷新。

#### 3.3 孤立资源回收（GC）、删除实例抢救存档与并发安装竞态防护

* **上游源码定位**：
  * `packages/resource/core/watchResourcesDirectory.ts:L381-L394, L585-L598` -> `onRemove`, `cascadeDeleteOrphanBlueprints`
  * `xmcl-runtime/resource/pluginResourceWorker.ts:L246-L255` -> `subscribe('instanceRemove', ...)`
  * `xmcl-runtime/instance/InstanceService.ts:L689-L785` -> `moveSavesToShared`, `deleteInstance`
  * `xmcl-runtime/instanceIO/InstanceInstallService.ts:L282-L327, L447-L483` -> `abortOnRemove`, `supersedeInstallPlans`
  * `xmcl-runtime/market/downloadStaged.ts:L12-L27` -> `downloadStaged`

* **核心机制拆解与防误删设计**：
  1. **物理磁盘自动回收 + 重型元数据级联 GC**：
     * 物理文件依托硬链接由操作系统 `nlink` 归零自动释放；`snapshots` 行在文件 `unlink` 或实例删除（`instanceRemove` 事件前缀匹配删除）时即时移除。
     * 轻量级 Mod JSON 元数据长期保留在 `resources` 表充当本地离线知识库；重型蓝图数据通过 `cascadeDeleteOrphanBlueprints` 查找 `WHERE sha1 NOT IN (SELECT sha1 FROM snapshots)` 级联清理 `resources` / `uris` / `icons`。
  2. **删除实例前的「存档自动救生艇」机制（`InstanceService.ts:L689-L718 -> moveSavesToShared`）**：
     * 这是一个极其人性化的防呆设计！当玩家点击彻底删除某个实例（`deleteInstance(path, deleteData = true)`）时，在执行 `rm(path, { recursive: true })` 之前，XMCL 会自动检查 `<instance>/saves`（若非软链）：**将里面所有真实存档文件夹自动 `rename` 抢救转移到全局 `<gameData>/saves/<saveName>`（重名时追加 `-${Date.now()}`）**！玩家删错整合包后依然能在全局存档库里找回心血存档！
  3. **并发安装 vs 删除实例 / 新计划抢占（Supersede）的无死锁握手**：
     * **暂存隔离**：单文件下载在目标父目录创建 `.pending-<rand>/<filename>`（`downloadStaged`）下载完成后原子 `rename`；整合包安装在 `<instance>/.install/<operationId>/files` 隔离工作区准备，每完成 256 个文件或每隔 1000ms 获取一次 `LockKey.instance(instancePath)` 渐进式批量发布（`flushReady` -> `commitReadyFiles`），且**将所有旧文件删除操作严格推迟到全部新文件 100% 就绪后的最终提交阶段**（防止网络中断导致旧 Mod 被删、新 Mod 没下完的残废状态！）。
     * **强引用取消握手**：`deleteInstance` 执行时，先调用 `instanceLock.cancel()` 拒绝所有正在排队等待实例锁的后续安装请求，再同步触发强引用 `#removeHandlers`（废除早期会被 GC 提前回收的 `WeakRef`）翻转当前活跃安装任务的 `AbortController` 并等待正在写入工作区的非持锁 `writersSettled` 收尾，最后获取 `instanceLock` 安全删除目录，彻底根治边写边删引发的 `EBUSY` / `EPERM` 崩溃风暴。

* **MorphCraft 吸纳落位方案（对 `SPECIFICATION.md` 数据库 Schema 与 `crates/core-storage` / `crates/core-db` 的具体增强建议）**：
  1. **反向补充 `SPECIFICATION.md` 4.3 节数据库 Schema 的 4 项关键建议（待汇入 `00_SYNTHESIS_PLAN.md`）**：
     * **新增表 1：`fs_file_cache`（吸纳并修正 XMCL `snapshots` 表）** —— 支撑实例目录秒级冷启动扫描、`.disabled` 零哈希切换与损坏文件负缓存防骚扰：
       ```sql
       CREATE TABLE fs_file_cache (
           instance_id TEXT NOT NULL,
           relative_path TEXT NOT NULL,      -- 如 'mods/sodium.jar' 或 'mods/sodium.jar.disabled'
           dev_id INTEGER NOT NULL,          -- 分区/卷序列号 (修复 XMCL 跨盘 ino 碰撞缺陷)
           ino INTEGER NOT NULL,             -- 64-bit FileIndex / Inode (0 表示 FAT32/网络盘不支持)
           file_size INTEGER NOT NULL,       -- 文件字节大小 (修复 XMCL v2.1 删掉 size 后的同 mtime 漏检)
           mtime_ms INTEGER NOT NULL,        -- 最后修改时间毫秒时间戳 (严禁存 ctime!)
           sha256 TEXT,                      -- 正常文件关联 cas_blobs.sha256；损坏不可读时允许观察记录
           sha1 TEXT,
           detected_ext TEXT,                -- 前 4100 字节魔数嗅探真实类型 ('zip' | 'png' | '')
           parse_error TEXT,                 -- 吸纳 XMCL #1453 负缓存：记录 'InvalidZip' 等错误码避免重复解析轰炸
           PRIMARY KEY (instance_id, relative_path),
           FOREIGN KEY (instance_id) REFERENCES instances(id) ON DELETE CASCADE
       );
       CREATE INDEX idx_fs_file_cache_dev_ino ON fs_file_cache(dev_id, ino) WHERE ino != 0;
       CREATE INDEX idx_fs_file_cache_sha256 ON fs_file_cache(sha256);
       ```
     * **新增表 2：`cas_blob_uris`（吸纳 XMCL `uris` 表）** —— 记录 `(uri PRIMARY KEY, blob_sha256 NOT NULL)`，支持在 CurseForge/第三方源未提前给出 SHA256 时，直接通过下载 URL 或 `curseforge:<projectId>:<fileId>` / `modrinth:<projectId>:<versionId>` 秒级命中本地 `cas_blobs` 免重复下载。
     * **新增表 3：`snapshot_blobs`（强化 `instance_snapshots` 的精确 GC 引用追踪）** —— 建立 `(snapshot_id TEXT, blob_sha256 TEXT, PRIMARY KEY (snapshot_id, blob_sha256), FOREIGN KEY (snapshot_id) REFERENCES instance_snapshots(id) ON DELETE CASCADE)` 索引表。这样执行 `store/blobs/` 孤立文件 GC 时，无需全表反序列化 `manifest_json`，单条 SQL 即可精确判定哪些历史 Blob 仍被“时间机器快照”引用！
     * **扩充 `cas_blobs` 字段**：补充 `cf_fingerprint INTEGER`（CurseForge MurmurHash2 空白剥离指纹缓存，避免每次刷新 CurseForge 更新或导出整合包时重读全文件算 MurmurHash2）与 `icon_sha1 TEXT`（指向去重图标缓存池 `store/icons/<sha1>.png`）。
  2. **解决中央只读 `store/blobs/` 硬链接在 Windows NTFS 下的删除/替换细节（交叉印证第 1 站与第 2 站）**：
     * 在 NTFS 上，`readonly` 属性存储在 MFT 记录上（所有硬链接共享）。若 `store/blobs/<sha256>` 设为 `readonly = true`，实例目录内的硬链接 `mods/foo.jar` 也会呈现只读属性：
       * `.jar <-> .jar.disabled` 启停切换仅调用 `std::fs::rename` 修改父目录项，**在 Windows 上重命名只读文件完全合法、零阻碍**！
       * 但当玩家卸载或升级替换某实例的 `mods/foo.jar` 调用 `std::fs::remove_file(dest)` 时，Rust 标准库（1.81+ 使用 `FileDispositionInfoEx` 或回退清除只读）需特别小心：若在 Windows 上直接对实例硬链接调 `SetFileAttributesW(NORMAL)`，**会连带把 `store/blobs/<sha256>` 的只读保护也一起剥掉**！
       * **Rust `crates/core-storage` 标准安全删除工序**：删除实例内的硬链接时，若 `remove_file` 因 `PermissionDenied`（只读属性阻断）失败，应通过 `tokio::fs` / Win32 先临时清除只读属性 -> `remove_file(dest)` 删除该实例目录项 -> **若中央 `store/blobs/<sha256>` 依然存活，立即对 `blob_path` 重新补设 `set_readonly(true)`**！而在全局 GC 真正回收孤立 Blob 时，则使用：
         ```sql
         -- 在 GcExclusiveLock 写锁与内存 InFlightLeaseRegistry 保护下查询真正零引用的孤立 Blob
         SELECT b.sha256 FROM cas_blobs b
         WHERE b.created_at < ?1 -- 至少留出 10 分钟新生宽限期防并发入库误删
           AND NOT EXISTS (SELECT 1 FROM instance_files f WHERE f.blob_sha256 = b.sha256)
           AND NOT EXISTS (SELECT 1 FROM snapshot_blobs s WHERE s.blob_sha256 = b.sha256)
           AND NOT EXISTS (SELECT 1 FROM fs_file_cache c WHERE c.sha256 = b.sha256);
         ```
         不仅检查 `instance_files` 与 `snapshot_blobs`，**连 `fs_file_cache`（可能存在尚未被同步进受管清单的外部硬链接实例文件）也一并纳入根可达性保护**，解除只读后安全删除，做到 100% 零误删！
  3. **吸纳「删实例前存档救生艇」人性化防呆机制（落位 `crates/core-storage` / Phase 3 实例管理）**：
     * 删除实例前若检测到 `saves/` 下存在非空存档，弹窗默认勾选“将存档移入全局存档回收站/备份区（`store/archived_saves/<instance_name>_<ts>/`）而非彻底粉碎”，契合 MorphCraft 零门槛防丢档的产品理念。
  4. **`THIRD_PARTY_NOTICES.md` 预登记清单（Stage 2-A）**：
     * 上游项目：`X Minecraft Launcher (XMCL)` (`https://github.com/Voxelum/x-minecraft-launcher`)
     * 许可证：`MIT License` | 版权声明：`Copyright (c) 2023 ci010 (cijhn@hotmail.com)`
     * 借鉴与改良范围：`@xmcl/resource` 的 Inode+mtime 快速快照验签模型、前 4100 字节截断魔数嗅探、`parseError` 损坏文件负缓存策略、Windows 原生目录监听防抖机制，以及 `xmcl-runtime` 的 URI->Hash 缓存复用、目录 Junction `\\?\` 规范化与删实例存档抢救思想。


---

## Stage 2-B：畸形归档容错嗅探、全格式 Mod 元数据解析与加载器安装流水线

### 0. 归档容错、元数据解析与加载器安装模块拓扑全景

围绕国内复杂文件分发环境（QQ 群文件自动重命名、手机网盘双重/篡改后缀、魔改防盗版材质包 ZIP 头、手写非标 JSON/TOML、无 `mcmod.info` 远古 CoreMod）以及全谱系模组加载器（Vanilla / Forge 1.4~最新 / NeoForge / Fabric / Quilt / OptiFine / LabyMod）安装自检，XMCL 将底层能力拆解为 7 个高内聚子包与 2 个运行时协调层：

```text
xmcl/
├── packages/
│   ├── yauzl/                                    # 【底层 Fork 1】修补版 ZIP 解析内核
│   │   ├── index.js                              # 尾部 64KB 反向扫 EOCDR、PackSquash 0xFFFF 哨兵兼容与国内魔改材质包 Lenient CD-Scan
│   │   └── index.test.ts                         # 针对 sample-pack-squash.zip 与假 entryCount=0 无 EOCDL 归档的回归测试
│   ├── unzip/
│   │   └── index.ts                              # 异步流式 Entry 迭代器 + 基于 Local File Header (0x04034B50) pread 偏移缓存的 readEntryBuffered
│   ├── system/
│   │   └── index.ts                              # 目录与 ZIP 统一虚拟文件系统 (NodeZipFileSystem) + Zip Slip 盘符/.. 路径清洗
│   ├── asm/
│   │   └── libs/ClassReader.ts                   # JSweet 转译版 OW2 ASM 5 字节码读取器 (常量池偏移索引、字段常量、注解与方法指令访问)
│   ├── mod-parser/                               # 【核心包 1】全格式 Mod 元数据提取与字节码兜底引擎
│   │   ├── forge.ts                              # mods.toml / MANIFEST.MF / mcmod.info (含 cccmod/neimod/*.info) / ASM 四级回退解析
│   │   ├── forgeConfig.ts                        # 1.7.10~1.12.2 Forge .cfg 配置文件状态机解析与序列化
│   │   ├── fabric.ts & quilt.ts                  # fabric.mod.json / quilt.mod.json 解析 (BOM 与裸换行剥离)
│   │   └── liteloader.ts                         # litemod.json 解析与 revision 整数归一化
│   ├── resourcepack/
│   │   ├── index.ts                              # pack.mcmeta 解析与 leniencyRescueJson (Gson 宽松模式裸控制字符状态机抢救)
│   │   └── resourcePack.ts                       # 材质包与文件夹域虚拟加载器
│   ├── resource/
│   │   ├── core/shouldIgnoreFile.ts              # .disabled 剥离与各资源域归档后缀白名单门卫 (#1448)
│   │   └── parsers/                              # 7 大资源解析器注册链 (fabric -> quilt -> liteloader -> forge -> neoforge -> shader -> resourcepack)
│   └── installer/                                # 【核心包 2】领域无关三原语 DAG 执行器与全加载器工作流规划器
│       ├── installManifest.ts & move.ts          # files / materialize (临时文件+备份事务回滚) / java (多策略降级) 执行内核
│       ├── minecraft.ts, libraries.ts, assets.ts # 原版 JSON/Jar (禁时间戳缓存)、Maven 多源回退、Assets 哈希索引别名与大小快筛
│       ├── forge.ts & forgeWorkflow.ts           # 1.4 merge-zip / 1.7~1.12 versionInfo / 1.13+ 现代 Forge 五阶段状态机与 LZMA 动态重写
│       ├── neoforge.ts                           # 1.20.1 47.* 过渡包路由与 Maven .jar.sha1 sidecar + HEAD content-length 前置校验
│       ├── profile.ts & serverProfile.ts         # Post-Processor 变量插值、共享目录保护、22B 空 ZIP 验毒、MultiJarLauncher 批处理与服务端 args 解析
│       ├── fabric.ts, quilt.ts, optifine.ts, labymod.ts # 现代轻量加载器 checkpoint 工作流与 OptiFine ASM Config.class 嗅探修补
│       └── diagnose.ts & installer.ts            # 基于 .install-lock 时间戳快筛的增量诊断与 InstallIssue 分类汇总
└── xmcl-runtime/
    ├── resource/fingerprint.ts                   # CurseForge MurmurHash2 (剔除 9/10/13/32 四种空白字节, seed=1) 指纹计算
    ├── modpack/ModpackService.ts & utils/*.ts    # CurseForge / MCBBS / MultiMC(Prism) / Modrinth / Technic 五大整合包嗅探器
    └── install/
        ├── InstallCoordinator.ts                 # 实例层与全局层双锁解耦、Java 自动配齐、复合加载器链式叠加与最小化局部修复调度
        ├── DiagnosisCache.ts                     # 30s TTL + In-Flight 并发合并 + 代际失效 (generation) 诊断缓存
        └── utils/MultiJarLauncher.java           # 单 JVM 进程 URLClassLoader 隔离批处理运行器 (规避 10 次 JVM 冷启动开销)
```

---

### 1. 畸形文件后缀过滤、魔数嗅探判定树与损坏/魔改 ZIP 归档容错

#### 1.1 后缀门卫、头部魔数嗅探与多域归档判定树（含国内奇葩后缀盲区诊断）

* **上游源码定位**：
  * `packages/resource/core/shouldIgnoreFile.ts:L4-L60` -> `shouldIgnoreFile(file, domain, isDirectory)`, `ALLOWED_EXTENSIONS`
  * `packages/resource/core/hashResource.ts:L20-L83` -> `hashAndFiletypeResource(path, size, dir)`
  * `packages/resource/parsers/index.ts:L42-L194` -> `class ResourceParser::parse`
  * `xmcl-runtime/modpack/ModpackService.ts:L202-L217, L1825-L1837` -> `ModpackService::getManifestAndHandler`
  * `xmcl-runtime/modpack/utils/{curseforgeHandler,mcbbsHandler,modrinthHandler,mmcHandler}.ts` -> 各整合包 `readManifest`

* **核心机制拆解**：
  XMCL 将未知文件或目录内文件的识别拆分为**「受管目录扫描（Known Domain）」**与**「未知文件嗅探（`Unclassified` / 整合包导入）」**两条路径：
  1. **受管目录后缀门卫与 `.disabled` 透明剥离（`shouldIgnoreFile.ts:L4-L60`）**：
     * **第一层垃圾黑名单**：直接丢弃以 `.pending`、`.DS_Store`、`.backup`、`.gitkeep`、`.gitignore`、`.rartemp` 结尾的临时或系统文件（注：`.txt` 曾被列入黑名单，后因部分数据包/说明场景被注释掉，改由白名单接管）。
     * **第二层 `.disabled` 剥离与域扩展名白名单**：若传入 `isDirectory === true`，无论有无扩展名一律放行（兼容解压形态的材质包/光影包目录）；否则先检查是否以 `.disabled` 结尾，若是则执行 `file.slice(0, -'.disabled'.length)` 还原真实文件名（如 `sodium.jar.disabled` -> `sodium.jar`），提取最后一个 `.` 之后的小写后缀与 `ALLOWED_EXTENSIONS` 比对：
       * `Mods`：`['.jar', '.litemod', '.zip']`（注意：此处显式允许 `.zip`，兼容远古 1.6/1.7 `.zip` 形态 Forge Mod）；
       * `ResourcePacks` / `ShaderPacks`：`['.zip']`；
       * `Blueprints`：`['.litematic', '.schem', '.schematic', '.nbt', ...]`。
     * **设计初衷（Issue `#1448`）**：许多 Mod、光影（如 Iris 生成的 `shaderpacks/Complementary.zip.txt` 光影配置！）会在 `mods/` 或 `shaderpacks/` 目录下直接释放 `.txt`、`.toml`、`.cfg`、`.ini`、`.json` 配置文件；若无白名单拦截，这些纯文本会被喂给底层 `yauzl` 抛出 `InvalidZipFileError`，在 UI 弹出大量虚假的“文件损坏”警告 Toast。
  2. **前 `4100` 字节魔数采样 + `ResourceParser` 顺序遍历（`parsers/index.ts:L42-L194`）**：
     * `hashAndFiletypeResource` 在流式计算 SHA1 时截取文件头部 `4100` 字节交给 `file-type`（识别 `50 4B 03 04` 等魔数返回 `fileType = 'zip'`），无需受文件表面扩展名欺骗。
     * 进入 `ResourceParser.parse({ path, domain, fileType })` 后：
       * **Gzip/NBT 蓝图前置分流**：若 `domain` 为 `Blueprints` 或 `Unclassified` 且匹配蓝图特征，优先按原始字节流解析 NBT/JSON（因其不是 ZIP 归档，进 `openFileSystem` 必报错）。
       * **候选解析器筛选**：
         * 若已知 `domain`（如扫描 `mods/`）：筛选出所有 `parser.domain === args.domain` 的解析器（对 `Mods` 域依次为：`fabricModParser` -> `quiltModParser` -> `liteloaderModParser` -> `forgeModParser` -> `neoforgeModParser`）。
         * 若为 `Unclassified`：先按表面扩展名 `extname(path)` 过滤 `parser.ext === ext`；若表面扩展名无匹配（如无后缀或非标后缀）且魔数嗅探 `inspectExt === '.zip'`，则回退装入 `ext === '.zip'` 的解析器（`shaderPackParser`、`resourcePackParser`）并额外追加 `forgeModParser`。
       * **非互斥多标签共存（Multi-Loader Fat Jar 支持）**：注意 `for (const parser of parsers)` 循环**没有 `break`**！一个使用 Architectury 或 Forgified 打包、同时内含 `fabric.mod.json`、`META-INF/mods.toml`、`META-INF/neoforge.mods.toml` 甚至自带 `pack.mcmeta` 的复合 Jar，会被依次解析并同时挂载 `container.fabric`、`container.forge`、`container.neoforge` 多重元数据！
  3. **整合包清单嗅探与“套壳单层文件夹”容错（`ModpackService.ts` & `*Handler.ts`）**：
     * 整合包走独立的 `ModpackService.openModpack` -> `getManifestAndHandler`，依次调用 `curseforge` -> `mcbbs` -> `mmc` -> `modrinth` -> `technic` 五个 Handler 的 `readManifest`：
       * **CurseForge**：精确查找根目录 `manifest.json`；当整合包内某个附件未能在分类映射表中命中时，采用启发式兜底 `file.fileName.endsWith('.jar') ? Mods : file.modules.some(f => f.name === 'META-INF') ? Mods : ResourcePacks`（`curseforgeHandler.ts:L94`）自动区分它是 Mod 还是材质包！
       * **MCBBS**：精确查找根目录 `mcbbs.packmeta`；
       * **MultiMC / Prism (`mmcHandler.ts:L26-L36`)**：不仅查找根目录 `mmc-pack.json`，还通过正则 `/^[^/]+\/mmc-pack\.json$/` **自动容错套了一层顶层文件夹的压缩包**（国内玩家解压后再右键“压缩到 xxx.zip”的高频产物），并同时兼容 `.minecraft/`（经典 MultiMC）与 `minecraft/`（Prism Launcher）两种覆盖目录前缀；
       * **Modrinth (`modrinthHandler.ts:L27-L40`)**：查找根目录 `modrinth.index.json`，若不存在则 fallback 查找任意 `e.fileName.endsWith('/modrinth.index.json')` 并记录 `__nonStandard` 嵌套前缀，自动重映射 `<prefix>/overrides/` 与 `<prefix>/client-overrides/`！

* **魔鬼细节 / 隐藏防崩点（含 4 处上游源码盲区与 Bug 抓虫！）**：
  * **盲区 1：国内手机 QQ / 微信 / 百度网盘奇葩后缀在 XMCL 中的断链分析**：
    逐行推演国内玩家最常遇到的 5 类畸形文件名在 XMCL 现有代码中的真实表现：
    1. **`sodium (1).jar` / `sodium[1].jar`**：扩展名仍为 `.jar`，`shouldIgnoreFile` 放行，正常加载。
    2. **手机 QQ / 微信接收自动追加后缀 `sodium.jar.1` 或手机浏览器误改 `sodium.apk`**：
       * 若玩家直接将其拖入实例 `mods/` 文件夹：`shouldIgnoreFile` 提取出的 `ext` 为 `.1` 或 `.apk`，不在 `ALLOWED_EXTENSIONS[Mods]` (`['.jar', '.litemod', '.zip']`) 中 -> **直接被静默忽略，启动器列表完全不显示，也无任何提示**！
    3. **网盘/群文件双重后缀 `sodium-fabric.jar.zip`（伪装成 `.zip` 的 Fabric / NeoForge Mod）**：
       * 若处于 `Unclassified` 嗅探路径（`parsers/index.ts:L92-L103`）：`extname('sodium-fabric.jar.zip')` 为 `'.zip'`，第一轮 `this.parsers.filter(r => r.ext === '.zip')` 命中 `[shaderPackParser, resourcePackParser]`（`parsers.length === 2 !== 0`），**直接跳过了 `forgeModParser`，更完全没有包含 `ext === '.jar'` 的 `fabricModParser`、`quiltModParser` 与 `neoforgeModParser`**！结果一个完好的 Fabric/NeoForge Mod 因为后缀多了 `.zip`，在未分类嗅探时既不是光影也没有 `pack.mcmeta`（或者因内置资源包带了 `pack.mcmeta` 被**彻底误判为纯材质包**丢进 `resourcepacks/`）！
       * 即便玩家手动把 `sodium-fabric.jar.zip` 放进了 `mods/` 目录：虽然 XMCL `Mods` 域允许 `.zip` 能解析出图标显示在 UI 上，但 `AbstractInstanceDomainService.ts:L140` (`join(dir, basename(src))`) **原样保留了 `.zip` 后缀落盘**——然而现代 Fabric Loader 与 Forge 1.13+ / NeoForge 的 `ModsFolderLocator` **严格只扫描 `.jar` 后缀文件**，导致启动器里看着已启用，进游戏却根本没加载！
  * **上游源码 Bug 抓虫 1：`ResourceParser.ts:L149, L179-L181` 永不生效的 `getSuggestedName` 死代码**：
    ```ts
    let name: string | undefined
    // ...
    if (name) { // <-- 笔误！此处漏写了感叹号 `!name`，因初始值为 undefined，该分支永远为 false！
      name = parser.getSuggestedName(metadata)
    }
    ```
    所有 7 个 Parser 精心编写的 `getSuggestedName` 在运行时从未被调用过，`parse()` 返回的 `name` 永远退化为原始 `fileName`。
  * **上游源码 Bug 抓虫 2：`ModpackService.ts:L212-L216` Handler 顺序遮蔽双清单 MCBBS 整合包**：
    `this.handlers` 先注册 `'curseforge'` 再注册 `'mcbbs'`。由于大量国内 MCBBS 整合包导出时为了兼容海外启动器会**同时在根目录写入 `mcbbs.packmeta` 和 `manifest.json`**，`getManifestAndHandler` 迭代 `Object.values(this.handlers)` 会优先命中 `curseforgeHandler`，直接丢失 `mcbbs.packmeta` 中声明的专属 JVM 启动参数、最低内存要求与作者公告信息。
  * **光影包嗅探过窄隐患（`shader_pack.ts:L11-L16`）**：
    XMCL 的 `shaderPackParser` 仅判断 `await fs.existsFile('shaders/shaders.properties')`。虽然绝大多数现代 Iris/OptiFine 光影包含此文件，但仍有部分极简原版风/老旧光影包**没有 `shaders.properties`，仅有 `shaders/final.fsh`、`shaders/gbuffers_*.vsh` 或 `shaders/world0/` 目录**，在 XMCL 中会直接解析失败抛错。

#### 1.2 损坏、非标与防盗版魔改 ZIP 归档的底层抢救（`@xmcl/yauzl` & `@xmcl/unzip`）

* **上游源码定位**：
  * `packages/yauzl/index.js:L109-L360` -> `fromRandomAccessReader`, `ZipFile.prototype._readEntry`
  * `packages/yauzl/index.test.ts:L60-L172` -> `PackSquash ZIP64 quirk (regression)`
  * `packages/unzip/index.ts:L113-L140` -> `readEntryBuffered(zip, entry)`
  * `packages/system/index.ts:L43-L56` -> `openFileSystem` (路径清洗)
  * `packages/resource/parsers/index.ts:L109-L145` -> `openFileSystem(...).catch(...)`

* **核心机制拆解与魔鬼防崩点**：
  XMCL 没有直接使用 npm 官方 `yauzl@2.10.0`，而是专门维护了一个内部修补包 `@xmcl/yauzl`，攻克了 Minecraft 生态中最棘手的 4 类非标/魔改 ZIP 结构：
  1. **尾部附加垃圾字节 / 可变长注释反向搜索（`yauzl/index.js:L109-L143`）**：
     * 从文件末尾向前最多读取 `22 + 65535 = 65557` 字节，从 `bufferSize - 22` 逐字节倒序回退搜寻 `0x06054b50`（EOCDR 签名）。
     * **边界细节**：上游 `yauzl` 会强校验 `commentLength === expectedCommentLength`（`L141`）。若下载器在合法 ZIP 尾部多附加了几个 `\0` 垃圾字节，会导致 `commentLength !== expectedCommentLength` 抛出 `'invalid comment length...'`（`parsers/index.ts:L131` 专门捕获该字符串映射为 `InvalidZipFileError` 避免打爆遥测 `#1431`）。在 MorphCraft 的 Rust 解析器中，若遇到 `commentLength < expectedCommentLength`（尾部多出零字节或网关填充字节），可继续向前搜索或容忍尾部冗余字节，比 `yauzl` 更抗网盘传输污染！
  2. **PackSquash 资源包压缩器的半吊子 ZIP64 哨兵兼容（`yauzl/index.js:L122-L160`）**：
     * 社区广泛使用 **PackSquash** 对大型材质包进行极限体积压缩。PackSquash 生成的归档会在传统 22 字节 EOCDR 中将 `diskNumber` 设为 ZIP64 哨兵值 **`0xFFFF`（65535）**，同时可能将 `entryCount` 留为 `0` 或真实小整数，而把真正的 `diskNumber = 0` 写在紧邻其前的 **ZIP64 EOCDR (`0x06064b50`)** 中。
     * 官方 `yauzl` 一看到 `diskNumber !== 0` 就直接报错 `"multi-disk zip files are not supported: found disk number: 65535"`，且只在 `entryCount === 0xFFFF || cdOffset === 0xFFFFFFFF` 时才去读 ZIP64 头！
     * XMCL 修正为：① 允许 `diskNumber === 0 || diskNumber === 0xFFFF`；② **只要 `diskNumber === 0xFFFF || entryCount === 0xFFFF || centralDirectoryOffset === 0xFFFFFFFF` 任一字段出现哨兵，立即向前偏移 20 字节读取 ZIP64 EOCDL (`0x07064b50`)**，再跳转到 `zip64EocdrOffset` 校验真实的 `zip64DiskNumber === 0` 并提取 64 位 `entryCount` 与 `centralDirectoryOffset`！
  3. **国内付费 PBR 材质包「防解压混淆 ZIP 头」兼容——`Lenient CD-Scan` 字节扫描模式（`yauzl/index.js:L169-L190, L249-L282`）**：
     * **极其经典的本土实战魔鬼细节**：国内许多付费 PBR 材质包/服务器客户端资源包为了防止小白玩家直接用 WinRAR / 7-Zip 打开偷取贴图，会使用专门的 ZIP 头混淆器——故意把 Legacy EOCDR 的 `diskNumber` 改成 `0xFFFF`、把 **`entryCount` 篡改成假值 `0`**，并且**故意不写入任何 ZIP64 EOCDR/EOCDL 结构**，唯独保留真实的 `centralDirectoryOffset` 与 `cdSize`！
     * 为什么 Minecraft 游戏本体能正常加载这种“损坏”材质包？因为 JVM 底层的 `java.util.zip.ZipFile` 在遍历中央目录（Central Directory）时**根本不信任 `entryCount`，而是从 `cdOffset` 开始按字节偏移连续扫描 `cdSize` 长度的 CDFH (`0x02014b50`) 记录**！
     * XMCL 在发现 EOCDR 挂了 `0xFFFF` 哨兵但前 20 字节没有 `0x07064b50`（无 ZIP64 EOCDL）且 `centralDirectoryOffset !== 0xFFFFFFFF` 时，无缝切入 **`Lenient Scan` 模式**：
       * 将 `entryCount` 设为 `Number.MAX_SAFE_INTEGER`，设置 `centralDirectoryEndOffset = centralDirectoryOffset + cdSize`，同时关闭 `validateEntrySizes = false`（因为混淆器往往还会把 `uncompressedSize` 填成假值骗解压软件报大小不匹配错误！）；
       * 在 `_readEntry` 循环中，一旦游标 `readEntryCursor >= centralDirectoryEndOffset`，**或者下一个 4 字节签名不再是 `0x02014b50`**（应对部分混淆包故意把 `cdSize` 稍微写大几个字节的情况），立即干净地 `emit('end')` 正常收尾！
  4. **Local File Header 真实数据偏移重算（`unzip/index.ts:L119-L138`）**：
     * 在 ZIP 规范及上述混淆包中，文件头的 `fileNameLength` / `extraFieldLength` 在 **Central Directory File Header (CDFH)** 与实际文件数据前的 **Local File Header (LFH, `0x04034B50`)** 中**允许完全不一致**！
     * `readEntryBuffered` 绝不用 CDFH 里的长度推算压缩流起点，而是先对 `entry.relativeOffsetOfLocalHeader` 发起一次 30 字节 `pread`，校验 `0x04034B50` 签名后读取 LFH 偏移 `26` 和 `28` 处的 `uint16le` 真实长度，计算 `dataStart = relativeOffsetOfLocalHeader + 30 + lfhNameLen + lfhExtraLen` 并缓存在 Symbol 上，随后一次定位读取 `compressedSize` 喂给同步 `inflateRawSync`，既免疫 LFH/CDFH 长度不一致陷阱，又彻底消除了海量小文件创建 Node Stream 的开销。

* **MorphCraft 吸纳落位方案（落位 `crates/core-storage/src/archive_sniffer.rs` & `lenient_zip.rs`）**：
  * **设计「7 级零盲区确定性文件嗅探判定树 + 奇葩后缀自动剥离矫正器」**（彻底消灭 XMCL 的 4 处盲区）：
    1. **Step 0：文件名剥离分析（Filename Sanitizer）**：
       * 记录原始状态后缀：若以 `.disabled` 或 `.disable` 或 `.old` 结尾，标记 `initially_enabled = false` 并剥离该状态后缀。
       * 清洗群文件/手机网盘污染后缀：正则匹配双重后缀与下载序号后缀，例如：
         * `foo.jar.zip` / `foo.jar.1` / `foo.jar.apk` / `foo.litemod.zip` -> 提取核心基名与意图后缀；
         * Windows 浏览器重复下载序号 `foo (1).jar` / `foo_1.jar` -> 保留合法后缀。
       * **关键落盘重命名铁律**：只要后续内容嗅探确认该归档是 **Mod**（Forge / NeoForge / Fabric / Quilt / LiteLoader），无论用户拖入时的源文件名是 `sodium.jar.zip`、`sodium.apk` 还是 `sodium.jar.1`，在硬链接/复制物化进实例 `mods/` 目录时，**强制将其目标扩展名规范化矫正为 `.jar`（LiteLoader 为 `.litemod`；若 `initially_enabled == false` 则追加 `.disabled` 变为 `.jar.disabled`）**，从根源上杜绝“启动器识别了但游戏 Loader 因后缀不是 `.jar` 拒不加载”的静默事故！
    2. **Step 1：前 4100 字节魔数与尾部 EOCD 快速预检**：
       * 读取头部魔数：区分 `GZIP (1F 8B)`（可能为 `.litematic` / `.schem` / `.nbt` 蓝图或 `.tar.gz`）、`ZIP/JAR (50 4B 03 04 / 50 4B 05 06)`、`RAR (52 61 72 21)` / `7Z (37 7A BC AF 27 1C)`。
       * **人性化防呆提示**：若检测到用户拖入的是 `.rar` 或 `.7z`（参见 XMCL `ModpackService.ts:L1651` 遥测统计：大量新手会把网盘下载的 `.rar` 整合包直接拖进启动器甚至手动改后缀为 `.rar.zip`！），立即返回明确的强类型错误 `ArchiveError::UnsupportedRarOr7zFormat`，前端直接弹窗中文提示“检测到这是 RAR/7z 压缩包，请先解压出内部的整合包或 `.jar` Mod 文件后再拖入”，而不是笼统报“无效的 ZIP 文件”！
    3. **Step 2 ~ Step 7：ZIP 内部目录树单次扫描精确优先级判定树**（单次打开中央目录构建内存 `HashSet<NormalizedEntryPath>`，**全解析器共享，不受表面扩展名误导**）：
       * **优先级 1（整合包层，最高优先级，且修复 XMCL 的 MCBBS 遮蔽问题）**：
         1. 存在 `modrinth.index.json`（或单层嵌套 `*/modrinth.index.json`） -> **`Modpack(Modrinth)`**；
         2. 存在 `mcbbs.packmeta`（或单层嵌套 `*/mcbbs.packmeta`，**排在 `manifest.json` 之前**！若同时存在 `manifest.json` 则合并两者的 `files` 与 `launchInfo`） -> **`Modpack(Mcbbs)`**；
         3. 存在 `mmc-pack.json`（或单层嵌套 `*/mmc-pack.json`） -> **`Modpack(MultiMC/Prism)`**；
         4. 存在 `manifest.json`（或单层嵌套 `*/manifest.json`，且 JSON 内含 `"minecraft"` 与 `"manifestType": "minecraftModpack"`，避免与普通 JAR 偶然携带的 `manifest.json` 混淆！） -> **`Modpack(CurseForge)`**。
       * **优先级 2（地图存档压缩包层）**：根目录或单层子目录下同时存在 `level.dat`（且含 `region/` 或 `DIM` 目录） -> **`WorldSaveArchive`**（引导解压至 `saves/`）。
       * **优先级 3（全加载器 Mod 层 —— 支持多加载器复合标记 `loader_flags`）**：
         依次并行探测（不提前短路，完整收集多加载器标志存入 `cas_blobs.loader_flags`）：
         * `fabric.mod.json` -> 标记 `fabric`；
         * `quilt.mod.json` -> 标记 `quilt`；
         * `META-INF/neoforge.mods.toml` -> 标记 `neoforge`；
         * `META-INF/mods.toml`（检查 `modLoader` / `[dependencies]` 若仅声明 `neoforge` 无 `forge` 则归入 `neoforge`，否则标记 `forge`）；
         * `mcmod.info` / `cccmod.info` / `neimod.info` / `*.info` -> 标记 `forge`；
         * `litemod.json` -> 标记 `liteloader`；
         * 存在 `.class` 文件或 `META-INF/MANIFEST.MF`（含 `FMLCorePlugin` / `TweakClass` / `MixinConfigs`） -> 走轻量 `.class` Constant Pool / Annotation 扫描器识别远古 `@Mod` / CoreMod / OptiFine -> 标记 `forge` / `optifine`。
         * **关键消歧原则**：许多现代 Mod 内部同时包含 `assets/<modid>/...` 甚至内置 `pack.mcmeta` 以提供默认材质——**只要命中任一 Mod 特征（哪怕表面后缀被网盘改成了 `.zip`），必须优先判定为 `ResourceType::Mod` 而绝不能误判为材质包**！
       * **优先级 4（光影包层 —— 拓宽 XMCL 过窄的 `shaders.properties` 判据）**：
         不存在任何 `.class` / Mod 清单，且存在 `shaders/shaders.properties` **或** `shaders/` 目录下存在任意 `*.fsh` / `*.vsh` / `*.csh` / `world0/`（支持单层文件夹嵌套） -> **`ResourceType::Shader`**。
       * **优先级 5（材质包 / 数据包层）**：
         存在 `pack.mcmeta`（若含 `assets/` 为 **`ResourceType::ResourcePack`**；仅含 `data/` 无 `assets/` 则提示为 **`DataPack`**）。
  * **Rust 侧抗混淆 `lenient_zip.rs` 实现要点**：
    * 标准路径使用 Rust `zip` crate (`ZipArchive::new`)；
    * 当 `ZipArchive::new` 因 PackSquash `disk_number == 0xFFFF` 或国内混淆材质包（假 `entry_count == 0`、篡改 `uncompressed_size`、尾部多余填充零字节）返回 `ZipError::InvalidArchive` / `UnsupportedArchive` 时，自动 fallback 至 `crates/core-storage/src/lenient_zip.rs` 的 ~150 行 **JVM `java.util.zip` 兼容字节级中央目录扫描器**：反向搜索 `0x06054b50`，从 `cd_offset` 按 `0x02014b50` 签名步进遍历中央目录，读取条目时定位 LFH (`0x04034b50`) 跳过真实 `30 + name_len + extra_len` 后直接用 `flate2::read::DeflateDecoder` 流式解压（不强校验伪造的 `uncompressed_size` header，但强制设置流式解压上限防 Zip Bomb 炸弹！），完美兼顾兼容性与内存安全！

---

### 2. Mod 元数据全格式容错解析与 `.class` 常量池字节码兜底引擎

#### 2.1 `neoforge.mods.toml` / `mods.toml` 与 `MANIFEST.MF` 变量回填边界（含上游 3 处解析 Bug 抓虫）

* **上游源码定位**：
  * `packages/mod-parser/forge.ts:L483-L611` -> `readForgeModManifest(mod, manifestStore)`, `readForgeModToml(mod, manifest, fileName)`
  * `packages/resource/parsers/neoforge_mod.ts:L17-L26` -> `neoforgeModParser.parseMetadata`
  * `packages/resource/mod.ts:L77-L124` -> `normalizeForgeModMetadata`

* **核心机制拆解**：
  1. **TOML 双文件读取与层级回退（`readForgeModToml`）**：
     * Forge 1.13+ 读取 `META-INF/mods.toml`，NeoForge 1.20.5+ 读取 `META-INF/neoforge.mods.toml`（使用 `smol-toml` 解析）。
     * 遍历 `root.mods` 数组（防御性排除 `TomlDate` 与嵌套 `Array`），对单个 Mod 条目支持**「子表缺失则继承顶层根属性」**（例如 `authors`、`displayURL`、`updateJSONURL`、`clientSideOnly` 既可写在 `[[mods]]` 内，也可写在 TOML 顶层 `root`）。
     * 通过 `root.dependencies[mod.modid]` 关联依赖表（含 `modId`、`mandatory`、`versionRange` Maven 区间表达式如 `[47.1.0,)`、`ordering`、`side`）。
  2. **`${file.jarVersion}` 占位符回查 `META-INF/MANIFEST.MF`**：
     * 绝大多数使用 ForgeGradle / ModDevGradle 构建的 Mod 在 `mods.toml` 中写的都是 `version = "${file.jarVersion}"`。
     * `readForgeModToml` 检查当 `tomlMod.version === '${file.jarVersion}'` 且 `manifest?.['Implementation-Version']` 存在时，用 `MANIFEST.MF` 中的 `Implementation-Version` 替换占位符。
  3. **OptiFine 伪 `mods.toml` 修正（`resource/mod.ts:L102-L123`）**：
     * 现代 OptiFine 为了能放进 Forge `mods/` 目录，内部塞了一个简陋的 `META-INF/mods.toml`（`modid = 'optifine'`，缺少精确 MC 依赖与完整补丁版本），`normalizeForgeModMetadata` 专门拦截 `modInfo.modid === 'optifine'`，强制用 ASM 扫出的 `Config.class` 版本（如 `HD_U_I6`）与 `[${annotation.mcversion}]` 补齐元数据！

* **魔鬼细节 / 隐藏防崩点（抓出 XMCL 3 处实锤解析 Bug！）**：
  * **上游 Bug 1（重磅）：`neoforge_mod.ts:L18` 漏传 `manifest` 导致所有 `${file.jarVersion}` NeoForge Mod 版本号全部损坏！**
    逐行核查 `packages/resource/parsers/neoforge_mod.ts:L17-L19`：
    ```ts
    parseMetadata: async (fs, fileName) => {
      const mods = await readForgeModToml(fs, undefined, 'neoforge.mods.toml')
    ```
    第二个参数 `manifest` 被硬编码传了 `undefined`！结果所有在 `META-INF/neoforge.mods.toml` 中使用标准 `${file.jarVersion}` 占位符的 NeoForge Mod，在 XMCL 数据库与界面上解析出的版本号全部变成了字面量字符串 **`"${file.jarVersion}"`**！而在 `forge.ts:L784-L786` 中，Forge 解析器是先调 `readForgeModManifest(fs, manifest)` 再调 `readForgeModToml(fs, manifest)` 的。
  * **上游 Bug 2：`readForgeModManifest` (`forge.ts:L492-L499`) 的 `split(':')` 截断与 72 字节续行丢失**：
    ```ts
    const manifest: Record<string, string> = data.toString().split('\n')
      .map((l) => l.trim()).filter((l) => l.length > 0)
      .map((l) => l.split(':').map((s) => s.trim()))
      .reduce((a, b) => ({ ...a, [b[0]]: b[1] }), {})
    ```
    这段看似简短的解析代码违背了 Java JAR Manifest 规范的两条基本铁律：
    1. **`l.split(':')` 只取 `b[1]`**：凡是属性值中含有冒号（如 URL `https://...` 或 ISO 时间戳 `2019-12-02T06:15:30Z`），都会从第二个冒号处被拦腰截断！（实锤证据：在 XMCL 自己的单元测试 `forge.test.ts:L78` 中，断言居然写着 `'Implementation-Timestamp': '2019-12-02T06'`，分和秒全被吃掉了！）；
    2. **未处理 JAR Manifest 72 字节强制折行续行（Continuation Line，以单个 ASCII 空格 `0x20` 开头）**：根据 Oracle JAR Specification，`MANIFEST.MF` 每行不得超过 72 字节，超长的长版本号、Class-Path 或长包名 `FMLCorePlugin` 会被拆成多行且次行以单个空格开头。XMCL 先做了 `.map(l => l.trim())`，把前导空格直接抹掉后当成独立新行 `split(':')`，不仅导致长属性值被截断，残余半截还会变成 `undefined` 脏键！
  * **上游盲区 3：`[dependencies.<modid>]` 大小写失配与字符串插值变体**：
    部分手写 `mods.toml` 的作者在 `[[mods]]` 中写 `modId = "MyMod"`，却在依赖表写 `[dependencies.mymod]`（小写），`root.dependencies[mod.modid]` 精确键查找会丢掉全部前置依赖；此外极少数作者把 `${file.jarVersion}` 嵌在字符串中间（如 `"1.20.1-${file.jarVersion}"`），全等判断 `=== '${file.jarVersion}'` 无法替换子串。

#### 2.2 `fabric.mod.json`、`quilt.mod.json` 与 `pack.mcmeta` 的 Gson 宽松非标 JSON 抢救

* **上游源码定位**：
  * `packages/mod-parser/fabric.ts:L195-L204` -> `readFabricMod`
  * `packages/mod-parser/quilt.ts:L270-L278` -> `readQuiltMod`
  * `packages/resource/parsers/fabric_mod.ts:L10-L33` & `quilt_mod.ts:L10-L21` -> Jar-in-Jar 与多尺寸图标提取
  * `packages/resourcepack/index.ts:L36-L77` -> `leniencyRescueJson(src)`, `readPackMeta`

* **核心机制拆解与魔鬼防崩点**：
  1. **为什么大量合法可运行的 Fabric Mod / 材质包会让标准 `JSON.parse` / `serde_json` 直接炸裂？**
     * Fabric Loader（底层内嵌 `fabric-loader` 自带的 `JsonReader` / Gson `setLenient(true)`）与 Minecraft 原版 `pack.mcmeta` 解析器均运行在**宽松模式（Lenient Mode）**下：
       1. Windows 记事本保存带有的 **UTF-8 BOM 头 (`EF BB BF` / `\uFEFF`)**；
       2. 作者在 `"description": "第一行\n第二行"` 中**直接按回车键敲入裸换行符（`0x0A` / `0x0D 0x0A`）或裸制表符（`0x09`）**，而在 RFC 8259 标准 JSON 中，双引号字符串内部严禁出现任何 `0x00..=0x1F` 未转义控制字符；
       3. 手写尾随逗号（Trailing Commas，`{"a": 1,}`）与 `//`、`/* */` 注释。
  2. **对比 XMCL 内部两种截然不同的 JSON 抢救实现（高下立判！）**：
     * **早期粗糙实现（`fabric.ts:L199` / `quilt.ts:L274`）**：
       `JSON.parse(content.replace(/^\uFEFF/g, '').replace(/\n/g, ''))`
       * **缺陷**：① 全局盲删 `\n` 会把多行 `description` 粘连成无换行的乱码；② Windows CRLF 换行删掉 `\n` 后还剩裸 `\r` (`0x0D`)，或者字符串内有裸 `\t` (`0x09`)，在严格解析器中依然抛 `SyntaxError`；③ 若文件内含 `// 单行注释`，删掉所有 `\n` 会把 `//` 后面直到文件结尾的所有 JSON 全部注释掉！
     * **后期精准状态机实现（`packages/resourcepack/index.ts:L36-L56 -> leniencyRescueJson`）**：
       先尝试标准 `JSON.parse(raw)`（零额外开销快路径）；仅当抛出 `SyntaxError` 时，调用单遍字符状态机 `leniencyRescueJson`：
       * 精确维护 `inString: boolean` 与 `escape: boolean` 两个布尔状态位；
       * **仅当 `inString === true`（处于双引号字符串字面量内部）且前一个字符不是反斜杠 `\` 时**，拦截所有 `< 0x20` 的裸控制字符：`0x0A -> "\\n"`、`0x0D -> "\\r"`、`0x09 -> "\\t"`、其余 `< 0x20 -> "\\u00XX"`，字符串外部的结构换行与空白原封不动保留！
  3. **嵌套 Jar-in-Jar (`jars`) 与 `icon` 多态类型边界**：
     * `parsers/fabric_mod.ts:L20-L32`：解析完顶层 `fabric.mod.json` 后，若存在 `result.jars`（如 `[{ "file": "META-INF/jars/cloth-config.jar" }]`），并发调用 `fs.readFile(jar.file)` 将内嵌 JAR 读作内存 `Uint8Array`，直接递归喂给 `readFabricMod` 解析出所有内置前置子 Mod 数组 `[result, ...nested]`（这对 MorphCraft Phase 5 崩溃诊断“判定某前置是否已通过 Jar-in-Jar 内置”至关重要！）。
     * **隐藏防崩点（`fabric.mod.json` 的 `icon` 字段多态陷阱）**：Fabric 官方规范（见 `fabric.ts:L187-L190` 注释）明确规定 `icon` 既可以是单个路径字符串 `"assets/mod/icon.png"`，**也可以是分辨率字典 `{ "16": "...", "64": "...", "128": "..." }`**！`quilt_mod.ts:L12-L18` 正确判断了 `typeof icon === 'string'` 与 `Object.values(icon)`，但 `fabric_mod.ts:L14-L16` 漏掉了字典分支直接把 `meta.icon` 传给 `fs.readFile`，导致使用多尺寸图标字典的 Fabric Mod 图标提取静默失败。在 Rust `serde` 建模时必须定义为 `#[serde(untagged)] pub enum FabricIcon { Path(String), Sizes(BTreeMap<String, String>) }` 并优先选取最大尺寸或 `128`/`64` 图标！
     * **`depends` 版本表达式多态**：`fabric.mod.json` 的 `depends` 值既可能是 `String`（`">=0.15.0"`），也可能是 `Vec<String>`（`[">=1.20", "<1.21"]`，在 Fabric 规范中数组代表 **OR** 关系，空格分隔如 `">=1.20 <1.21"` 才代表 **AND** 关系！），甚至在部分非标 Mod 中出现嵌套对象。

#### 2.3 远古 `mcmod.info` 变体、`litemod.json` 与四级 ASM `.class` 字节码绝境抢救

* **上游源码定位**：
  * `packages/mod-parser/forge.ts:L267-L478, L616-L814` -> `ModClassVisitor`, `DummyModConstructorVisitor`, `readForgeModAsm`, `readForgeModJson`, `readForgeMod`
  * `packages/resource/mod.ts:L36-L75` -> `forceForgeModMetadata`
  * `packages/mod-parser/liteloader.ts:L20-L47` -> `readLiteloaderMod`
  * `packages/asm/libs/ClassReader.ts:L164-L212` -> `new ClassReader(buffer)` 常量池索引扫描

* **核心机制拆解**：
  针对 `1.6.4 ~ 1.12.2` 混乱的远古 Forge / CoreMod / Tweaker / LiteLoader 生态，XMCL 构建了一套层层兜底的**五级漏斗提取架构**：
  1. **第一级：多文件名与三形态 `mcmod.info` 家族（`readForgeModJson:L674-L768`）**：
     * **文件名探测链**：依次探测 `mcmod.info` -> **`cccmod.info`**（CodeChickenCore 专属） -> **`neimod.info`**（NotEnoughItems 专属） -> 根目录任意 **`*.info`** 文件！
     * **JSON 顶层三形态归一（`readJsonMetadata`）**：
       * 形态 A（标准数组）：`[ { "modid": "...", ... } ]`；
       * 形态 B（包装对象，常见于带 `modListVersion: 2` 的老 Mod）：`{ "modListVersion": 2, "modList": [ { "modid": "..." } ] }`；
       * 形态 C（裸单对象）：`{ "modid": "...", "name": "..." }`。
     * 对 `cccmod.info` / `neimod.info` / `*.info` 额外执行 `.replace(/\n\n/g, '\\n').replace(/\n/g, '')` 抢救作者手写的裸多行字符串。
  2. **第二级：LiteLoader `litemod.json`（`liteloader.ts:L20-L47`）**：
     * 解析根目录 `litemod.json`，在 `JSON.parse` reviver 中将 `"revision"`（可能是字符串 `"143"` 或浮点数）统一 `Number.parseInt(value, 10)` 归一化；若缺失 `version` 字段，自动合成为 `${mcversion}:${revision || 0}`。
  3. **第三级：`MANIFEST.MF` Tweaker 元数据与 `TweakMetaFile`（`readForgeModManifest:L483-L548`）**：
     * 针对不依赖 Forge 也能独立注入 LaunchWrapper 的 Tweaker Mod（如 `BetterFps`、老版 `OptiFine`、`ReplayMod` 早期组件）：读取 `MANIFEST.MF` 中的 `TweakName`、`TweakAuthor`、`TweakVersion`；若声明了 `TweakMetaFile`（如 `TweakMetaFile: betterfps.json`），自动进一步读取 `META-INF/${TweakMetaFile}` 提取完整 `id`、`name`、`version`、`authors`、`description`！
  4. **第四级：全归档 `.class` 字节码扫描（`readForgeModAsm:L616-L672` & `ModClassVisitor:L313-L478`）**：
     当许多硬核远古 Mod（或作者配置错 Gradle 漏打包 `mcmod.info` 的 Mod）没有任何 JSON/TOML 描述文件时，直接遍历包内所有 `.class` 文件，通过 `ClassReader` 解析 JVM 常量池、类签名、字段常量、注解与构造函数字节码，覆盖 **4 种字节码模式**：
     * **模式 A：标准 `@Mod` 类注解（`visitAnnotation:L390-L415`）**：
       匹配描述符 `Lnet/minecraftforge/fml/common/Mod;`（1.8+ 及 1.13+ `@Mod("modid")`）或远古 `Lcpw/mods/fml/common/Mod;`（1.7.10 及更早），提取注解键值对（当使用简写 `@Mod("jei")` 时，注解属性名为 `"value"`，`ModAnnotationVisitor` 自动将 `value` 映射为 `modid`！）。注意在 `normalizeForgeModMetadata:L129-L131` 中，若同时存在 `mcmod.info` 与 `@Mod` 注解，**优先采用编译进 `.class` `@Mod` 注解里的真实 `modid` 与 `version`**（防止 `mcmod.info` 里残留未替换的 `${version}` 模板占位符！这是一个极赞的实战经验！）。
     * **模式 B：继承 `DummyModContainer` 的 CoreMod 构造函数字节码栈模拟（`DummyModConstructorVisitor:L281-L311`）**：
       1.7.10~1.12.2 的纯 ASM CoreMod（如 `MouseDelayFix`）没有 `@Mod` 注解，而是继承 `net/minecraftforge/fml/common/DummyModContainer`，在 `<init>` 构造函数里写 Java 代码：
       ```java
       super(new ModMetadata());
       ModMetadata meta = getMetadata();
       meta.modId = "mousedelayfix";
       meta.name = "MouseDelayFix";
       meta.version = "1.0";
       ```
       `DummyModConstructorVisitor` 通过一个极简的虚拟操作数栈追踪 `<init>` 方法中的 `LDC`（将字符串常量压栈）与 `PUTFIELD`（弹出栈顶字符串赋给 `modId` / `version` / `name` / `url` / `parent` / `mcversion` 字段），**无需运行 JVM 就从编译后的字节码指令里把动态赋值的 ModID 抠了出来**！
     * **模式 C：OptiFine `Config.class` 静态常量池提取（`visitEnd:L418-L448`）**：
       匹配类名为 `Config`、`net/optifine/Config` 或 `notch/net/optifine/Config`，且存在静态 `ConstantValue` 字段 `OF_NAME` 时，直接读取 `MC_VERSION`、`OF_EDITION`、`OF_RELEASE` 拼出 `OptiFine` 与 `HD_U_I6` 版本号。
     * **模式 D：静态常量名盲猜 + 包引用指纹防误判（`visitEnd:L449-L466`, `forceForgeModMetadata:L36-L75`）**：
       收集所有类中的 `static final String` 常量（匹配大写字段名 `MODID` / `MOD_ID`、`MODNAME` / `MOD_NAME`、`VERSION` / `MOD_VERSION`、`MCVERSION`），同时在扫描类继承、接口与方法描述符时检查是否引用了 `net/minecraftforge` 或 `cpw/mods/fml` 包：
       * 若命中了 `IFMLLoadingPlugin` 接口，剥离实现类短名末尾的 `Plugin` 作为 `modid`，并从 `@IFMLLoadingPlugin$MCVersion` 注解提取适用 MC 版本；
       * 若连上述都没有，但确认字节码引用了 `usedForgePackage || usedLegacyFMLPackage`，则最终以 `.jar` 文件基名作为兜底 `modid`（同时**严格拒绝把未引用 Forge/FML 包的纯 Fabric Mod 或普通 Java 依赖库误判为 Forge Mod**，由单元测试 `forge.test.ts:L231` 锁死）。

* **魔鬼细节 / 隐藏防崩点**：
  * **全包 `.class` 遍历的性能悬崖隐患**：
    注意 `readForgeMod` (`forge.ts:L780-L793`) 的一个严重性能瑕疵：**即使 `mods.toml` 或 `mcmod.info` 已经 100% 完整解析出了所有元数据，XMCL 依然无条件调用 `readForgeModAsm(fs, manifest)` 解压并把包内成百上千个 `.class` 文件全部喂给 JS 版 ASM `ClassReader` 跑一遍**！（源码第 613 行自己的注释都写着：`Use asm to scan all the class files of the mod. This might take long time to read.`）遇到像 GregTech / Create 这种内含上万个 `.class` 的巨型 Mod 时，单文件解析开销陡增数十倍！
  * **MorphCraft 的按需短路（Lazy Bytecode Fallback）优化铁律**：
    在 MorphCraft 中，**只有当满足以下任一条件时才触发 `.class` 字节码扫描**：
    1. 既无 `neoforge.mods.toml` / `mods.toml`，也无有效 `mcmod.info` / `*.info` / `fabric.mod.json` / `quilt.mod.json` / `litemod.json`；
    2. 或者 `mcmod.info` / `mods.toml` 中的 `version` / `modid` 含有未展开的 `${...}` / `@VERSION@` 占位符（常见于远古 `mcmod.info` 写了 `"version": "${version}"` 并在 `@Mod(useMetadata = false, version = "1.2.3")` 中硬编码真版本号）；
    3. 或者命中了 `Config.class` / `net/optifine/Config.class`（精准单文件直读提取 OptiFine 版本，耗时 `< 0.1ms`，根本无需遍历全包 `.class`！）；
    4. 或者 `MANIFEST.MF` 声明了 `FMLCorePlugin`，优先**定点直读**该 `FMLCorePlugin` 指定类及其同包下的 `Container` 类！

#### 2.4 CurseForge Fingerprint（MurmurHash2 去空白算法）精确边界

* **上游源码定位**：
  * `xmcl-runtime/resource/fingerprint.ts:L1-L23` -> `isWhitespaceCharacter(b)`, `normalizeBuffer(buf)`, `fingerprint(filePath)`
  * `xmcl-runtime/instance/AbstractInstanceDomainService.ts:L320-L335, L370-L410` -> `onCurseforge`, `onRefreshCurseforge`

* **核心机制拆解与魔鬼边界**：
  1. **精确的 4 字节空白剥离定义**：
     CurseForge 服务端计算文件 `fileFingerprint` 时，先从原始文件二进制流中过滤掉且**仅过滤掉以下 4 个 ASCII 字节值**：
     * `0x09` (`9`, `\t` Horizontal Tab)
     * `0x0A` (`10`, `\n` Line Feed)
     * `0x0D` (`13`, `\r` Carriage Return)
     * `0x20` (`32`, `' '` Space)
     * **致命陷阱警示**：**绝不能使用标准库的 `u8::is_ascii_whitespace()`**！因为 Rust 标准库的 `u8::is_ascii_whitespace()` 还会把 **`0x0C` (`12`, `\f` Form Feed)** 一并判定为空白（而 C `isspace` 甚至还包含 **`0x0B` (`11`, `\v` Vertical Tab)**）！在压缩二进制 `.jar` 流中，字节 `0x0B` 和 `0x0C` 出现概率极高，一旦多跳过 `0x0C`，算出的 MurmurHash2 指纹将 100% 与 CurseForge 官方数据库失配！必须严格手写 `matches!(b, 9 | 10 | 13 | 32)`！
  2. **MurmurHash2 32-bit (`seed = 1`) 精确位运算契约**：
     * 算法参数：32 位无符号整数运算（`wrapping_mul`, `wrapping_shl/shr`），常数 `M: u32 = 0x5bd1_e995`，右移位数 `R: u32 = 24`，初始哈希值 `h: u32 = 1 ^ (effective_non_ws_len as u32)`（注意：**长度必须是剥离空白后的有效字节数 `effective_len`，而非原始文件大小 `file_size`**！）。
     * 每凑齐 4 个非空白字节按小端序（Little-Endian）组装为 `k: u32`：`k *= M; k ^= k >> R; k *= M; h *= M; h ^= k;`。
     * 尾部剩余 `1..=3` 个非空白字节处理：`len == 3 => h ^= (tail[2] as u32) << 16`（fallthrough），`len >= 2 => h ^= (tail[1] as u32) << 8`（fallthrough），`len >= 1 => { h ^= tail[0] as u32; h *= M; }`。
     * 最终雪崩混合：`h ^= h >> 13; h *= M; h ^= h >> 15;` -> 返回无符号 **`u32`**（在 JSON 请求与 SQLite 存储中均为正整数 `0..=4294967295`）。
  3. **碰撞二次校验与内存峰值优化点**：
     * `AbstractInstanceDomainService.ts:L329-L331`：由于 32-bit 哈希在百万级文件库中存在生日悖论碰撞可能，当 CurseForge `/v1/fingerprints/432` 返回 `exactMatches` 时，除了按 `fileFingerprint` 匹配外，还可结合返回的 `file.hashes` (`algo === 1` 为 SHA1) 交叉校验防止张冠李戴。
     * **改进 XMCL 的全量内存分配缺陷**：`fingerprint.ts:L20` 直接 `await readFile(filePath)` 把整个文件一次性读入内存原地紧凑。若用户导入一个 600MB 的大型离线整合包，单次指纹计算就会瞬间吃掉 600MB 堆内存！在 Rust 侧通过**两遍 64KB 固定栈缓冲流式扫描**（Pass 1 可以在入库流式算 SHA256 + SHA1 的**同一遍循环**中顺带用一条 `byte_count` 循环统计出非空白字节总长 `effective_len`！Pass 2 再用已知的 `effective_len` 初始化 `h = 1 ^ effective_len` 流式跑一遍 4 字节凑块状态机，甚至若文件 `<= 4MB` 直接在内存单遍切片计算），做到大文件 **O(1) 64KB 恒定内存**！

* **MorphCraft 吸纳落位方案（Rust 核心实现设计：落位 `crates/core-storage` 与 `crates/core-modplatform`）**：

  1. **非标 JSON 控制字符清洗 + `json5` 双层容错解析器（落位 `crates/core-storage/src/parsers/lenient_json.rs`）**：
     ```rust
     /// 兼容 Fabric Loader (Gson lenient) / pack.mcmeta / 远古 mcmod.info 的三段式容错 JSON 解析：
     /// 1. 剥离 UTF-8 BOM (\u{FEFF}) 后优先走零拷贝标准 serde_json::from_str (99% 规范文件最快路径)；
     /// 2. 失败则运行双引号内裸控制字符转义状态机 (抢救裸 \n, \r, \t 及 < 0x20 控制符) 后再试 serde_json；
     /// 3. 仍失败则走 json5::from_str (抢救手写 // 注释、/* */ 块注释、尾随逗号与单引号字符串)。
     pub fn parse_lenient_json<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T, ArchiveParseError> {
         let src = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
         if let Ok(val) = serde_json::from_str::<T>(src) {
             return Ok(val);
         }
         let rescued = escape_raw_control_chars_in_json_strings(src);
         if let Ok(val) = serde_json::from_str::<T>(&rescued) {
             return Ok(val);
         }
         json5::from_str::<T>(&rescued).map_err(ArchiveParseError::InvalidJson)
     }

     pub fn escape_raw_control_chars_in_json_strings(src: &str) -> String {
         let mut out = String::with_capacity(src.len() + 32);
         let mut in_string = false;
         let mut escaped = false;
         for ch in src.chars() {
             if escaped {
                 out.push(ch);
                 escaped = false;
                 continue;
             }
             if in_string && ch == '\\' {
                 out.push(ch);
                 escaped = true;
                 continue;
             }
             if ch == '"' {
                 in_string = !in_string;
                 out.push(ch);
                 continue;
             }
             if in_string && (ch as u32) < 0x20 {
                 match ch {
                     '\n' => out.push_str("\\n"),
                     '\r' => out.push_str("\\r"),
                     '\t' => out.push_str("\\t"),
                     c => {
                         use std::fmt::Write;
                         let _ = write!(out, "\\u{:04x}", c as u32);
                     }
                 }
                 continue;
             }
             out.push(ch);
         }
         out
     }
     ```

  2. **符合 Oracle JAR 规范的 `MANIFEST.MF` 72 字节续行合并解析器 + NeoForge/Forge TOML 变量替换（落位 `crates/core-storage/src/parsers/forge_toml.rs`）**：
     * 解析 `META-INF/MANIFEST.MF` 时：按 `\r\n` / `\n` / `\r` 切行，**凡是以单个 ASCII 空格 `' '` 开头的续行，剥离该首空格后直接拼接到上一行的末尾字节流**，再按**第一个 `':'` (`line.split_once(':')`)** 切分 Key（大小写不敏感查表，如 `Implementation-Version`、`FMLCorePlugin`、`TweakClass`、`TweakName`、`TweakMetaFile`、`Main-Class`），彻底修复 XMCL 截断冒号与丢失 72 字节折行属性的两大 Bug！
     * 解析 `META-INF/neoforge.mods.toml` 与 `META-INF/mods.toml` 时：**两者统一传入已解析的 `JarManifest`**，使用 `.replace("${file.jarVersion}", impl_version)` 支持完整替换与子串插值，并对 `[dependencies.<key>]` 做大小写不敏感（`eq_ignore_ascii_case(&mod_id)`）关联查找。

  3. **零外部重依赖的轻量 JVM `.class` Constant Pool + `@Mod` 注解零开销解析器（落位 `crates/core-storage/src/parsers/jvm_class.rs`）**：
     * 无需引入任何庞大的字节码改写框架，仅用 ~220 行安全纯 Rust 切片游标（`&[u8]`）即可完成 JVM ClassFile Specification (§4.1, §4.4, §4.7.16) 精确解析：
       1. 校验魔数 `0xCAFEBABE`，读取 `constant_pool_count`，一次线性扫描建立 `Vec<CpEntryOffset>` 索引表（特别注意 `CONSTANT_Long (5)` 与 `CONSTANT_Double (6)` 占 **2 个**常量池槽位 `i += 2`，以及 `CONSTANT_Module (19)` / `CONSTANT_Package (20)` / `CONSTANT_Dynamic (17)` 等 Java 9~21 新常量标签的全覆盖，确保 Java 21 编译的 1.21 `.class` 绝不报未知 Tag 错误！）；
       2. 在扫描 `CONSTANT_Class` / `CONSTANT_Utf8` 时，零分配顺带置位 `used_forge_pkg` (`net/minecraftforge` 或 `cpw/mods/fml`)；
       3. 读取 `this_class`、`super_class`、`interfaces`（识别 `IFMLLoadingPlugin` 与 `DummyModContainer`）；
       4. 遍历 `fields` 表的 `ConstantValue` 属性（秒提 OptiFine `Config.class` 的 `OF_NAME`、`MC_VERSION`、`OF_EDITION`、`OF_RELEASE` 及远古 Mod 的 `MODID` / `VERSION` 静态常量）；
       5. 遍历类级别 `attributes` 表中的 `RuntimeVisibleAnnotations`（以及以防万一的 `RuntimeInvisibleAnnotations`），匹配 `@Lnet/minecraftforge/fml/common/Mod;`、`@Lcpw/mods/fml/common/Mod;` 与 `@Lnet/minecraftforge/fml/relauncher/IFMLLoadingPlugin$MCVersion;`，提取 `value`/`modid`/`name`/`version`/`acceptedMinecraftVersions`/`dependencies`；若继承 `DummyModContainer`，仅针对该单个类的 `<init>` 方法 `Code` 属性扫描 `ldc (0x12)` / `ldc_w (0x13)` + `putfield (0xB5)` 提取动态元数据！

  4. **单遍/双遍流式 `O(1)` 内存 CurseForge MurmurHash2 计算器（落位 `crates/core-modplatform/src/curseforge_fingerprint.rs`）**：
     ```rust
     #[inline(always)]
     pub const fn is_cf_whitespace(b: u8) -> bool {
         matches!(b, 9 | 10 | 13 | 32)
     }

     /// 流式 CurseForge MurmurHash2 指纹状态机（已知剥离空白后的有效总长 effective_len）
     /// 配合入库第一遍算 SHA256+SHA1 时顺带统计的 non_ws_len，可对任意百兆整合包保持 64KB 恒定内存！
     pub struct CfMurmur2Hasher {
         h: u32,
         tail: [u8; 4],
         tail_len: usize,
     }

     impl CfMurmur2Hasher {
         const M: u32 = 0x5bd1_e995;
         const R: u32 = 24;

         pub fn new(effective_non_ws_len: u32) -> Self {
             Self {
                 h: 1 ^ effective_non_ws_len,
                 tail: [0; 4],
                 tail_len: 0,
             }
         }

         pub fn update(&mut self, chunk: &[u8]) {
             for &b in chunk {
                 if is_cf_whitespace(b) {
                     continue;
                 }
                 self.tail[self.tail_len] = b;
                 self.tail_len += 1;
                 if self.tail_len == 4 {
                     let mut k = u32::from_le_bytes(self.tail);
                     k = k.wrapping_mul(Self::M);
                     k ^= k >> Self::R;
                     k = k.wrapping_mul(Self::M);
                     self.h = self.h.wrapping_mul(Self::M) ^ k;
                     self.tail_len = 0;
                 }
             }
         }

         pub fn finalize(mut self) -> u32 {
             if self.tail_len == 3 {
                 self.h ^= (self.tail[2] as u32) << 16;
             }
             if self.tail_len >= 2 {
                 self.h ^= (self.tail[1] as u32) << 8;
             }
             if self.tail_len >= 1 {
                 self.h ^= self.tail[0] as u32;
                 self.h = self.h.wrapping_mul(Self::M);
             }
             self.h ^= self.h >> 13;
             self.h = self.h.wrapping_mul(Self::M);
             self.h ^= self.h >> 15;
             self.h
         }
     }
     ```

---

### 3. 全加载器安装流水线、`MultiJarLauncher` 批处理修补与增量自检修复（`diagnose`）

#### 3.1 领域无关三原语 DAG 执行器与事务回滚模型（`InstallManifest` & `InstallWorkflow`）

* **上游源码定位**：
  * `packages/installer/installManifest.ts:L25-L855` -> `executeInstallManifest`, `executeFiles`, `executeJava`, `executeMaterialize`, `createNodeInstallRuntime`
  * `packages/installer/move.ts:L7-L36` -> `move(source, destination, onMoved)`
  * `packages/installer/versionInstallManifest.ts:L1-L215` -> `resolveVersionInstallManifest`, `InstanceVersionLayer`

* **核心机制拆解**：
  XMCL 最新重构的安装器内核将**「加载器业务知识（Workflows）」**与**「底层副作用执行（Manifest Executor）」**彻底解耦：任何加载器的安装都被 `InstallWorkflow.next()` 按阶段编译为只含 3 种原语的 DAG 清单（`InstallManifest`）：
  1. **`files` 原语（并发校验下载 + 失败队首切源轮转 + 终端错误熔断）**：
     * 下载前并发执行 `isFileValid(file, runtime, true)` 过滤掉本地已完好的文件，仅对缺失/失配的 `pending` 集合发起并发下载（默认 `maxConcurrency = 32`）。
     * **失败 URL 轮转重试**：每轮下载后对本轮文件执行强制校验（`validatedAt: undefined`, `trustCachedValidation: false`），删除校验失败的残损文件，并将失败项的候选源列表**循环左移一位**（`urls: [...file.urls.slice(1), file.urls[0]]`）——若首选镜像源（如 BMCLAPI 某边缘节点同步延迟导致 SHA1 不匹配或 404），下一轮重试会自动切到第二顺位（如官方 Mojang / Maven Central 源）！
     * **退避公式与终端错误立即熔断（`isTerminalInstallError:L282-L290`）**：最多 5 次尝试，延迟 `round(min(4000, 500 * 2^attempt) * (0.75 + random() * 0.5))`；但若捕获到 `AbortError`、`EPERM`、`EACCES`、`ENOSPC`（磁盘满）、`EROFS`（只读文件系统），**立即终止重试原样上抛**，绝不在权限被拒或磁盘已满时傻等重试 5 轮！
  2. **`materialize` 原语（带 `.backup` 快照的全量逆序事务回滚 `commit / rollback`）**：
     * 支持 `write`、`extract`、`merge-zip`、`extract-archive` (`zip`/`tar.gz`，在剥离 `stripComponents` **之前**校验 `..` 防 `../root/file` 穿越漏洞！`L501-L507`)、`copy`、`link`、`symlink`、`chmod`、`remove`。
     * **两阶段原子物化（`installManifest.ts:L652-L814`）**：
       * Prepare 阶段：所有写入/解压先落盘至同目录临时路径 `${path}.install-${pid}-${rand}`；
       * Swap 阶段：若原目标路径已存在，先 `move(path, "${path}.backup-${pid}-${rand}")` 移入备份位，再将 `.install-*` 移入正式路径；
       * Validate & Commit/Rollback 阶段：校验所有声明的 `outputs`（`json` / `zip` 非空条目验证），全部通过则异步清理 `.backup-*`；**任意一步抛错或校验不通过，按 `prepared.reverse()` 严格逆序删除半成品并把所有 `.backup-*` 还原回原位**！
  3. **`java` 原语（多策略降级 `strategies: JavaCommand[][]` + 脏产物清扫）**：
     * 执行前若 `skipIfOutputsValid !== false` 且所有 `outputs` 均已通过校验，**直接 0ms 幂等跳过 JVM 启动**！
     * 按序尝试 `strategies[0]`（单 JVM 批处理）-> 若退出码非零或任一 `outputs` 校验失败，**立即调用 `removeOutputs` 删光所有可能写了一半的残损输出文件**，无缝降级执行 `strategies[1]`（逐个独立 JVM 子进程直跑）！

#### 3.2 Vanilla / Fabric / Quilt / LabyMod / OptiFine 与三代 Forge + NeoForge 差异化流水线

* **上游源码定位**：
  * `packages/installer/{minecraft,libraries,assets,fabric,quilt,optifine,labymod,forge,forgeWorkflow,neoforge}.ts`
  * `xmcl-runtime/install/InstallCoordinator.ts:L538-L657, L1043-L1342, L1458-L1664`

* **全加载器关键机制与魔鬼防崩点拆解**：
  1. **Vanilla 原版层的三处精妙设计**：
     * **`client.jar` 禁用时间戳缓存铁律（`minecraft.ts:L92-L97`）**：显式设 `validatedAt: undefined`。源码注释警示：玩家从外部恢复或拷入的 `client.jar` 可能保留着老的 `mtime`（早于 `.install-lock`），一旦跳过 SHA1 校验把被魔改过的 `client.jar` 喂给 Forge/NeoForge `binarypatcher`，会直接引发字节码修补崩溃！
     * **Assets Index 哈希物理存储 + 版本名硬链接别名（`assets.ts:L94-L115`）**：开启 `useHashForAssetsIndex: true` 后，索引先下载为 `assets/indexes/<sha1>.json`，再通过 `materialize(link)` 硬链接到原版认定的 `assets/indexes/<assets>.json`（如 `17.json`），防止 Mojang 热更同一 `assetIndex` ID 时缓存互相覆盖污染。
     * **数千个零散 Assets 对象的 `trustExistingSize: true` 快筛（`assets.ts:L255`）**：对已存在的 `assets/objects/xx/<hash>` 只要字节长度与清单一致即在安装预检时免读盘重算 SHA1，但对**新下载落盘**的文件仍强制执行全流 SHA1 校验。
  2. **Fabric / Quilt / LabyMod 与复合加载器叠加层（`InstanceVersionLayer[]`）**：
     * Fabric (`meta.fabricmc.net/v2`) 与 Quilt (`meta.quiltmc.org/v3`) 先将远程 Profile 下载至临时检查点 `versions/.install/<loader>-<mc>-<ver>.json`，随后重写 `id` 与 `inheritsFrom` 生成正式 `version.json` 并删除检查点。
     * **复合链式继承（`versionInstallManifest.ts:L103-L185` & `InstallCoordinator.ts:L1562-L1616`）**：通过有序 `layers` 管道将前一层产出的 `versionId` 作为下一层的 `base` (`inheritsFrom`) 串联，原生支撑 `LabyMod + Forge`、`Forge + OptiFine` 等多层叠加！
  3. **OptiFine 双模式安装与 ASM 自动提取元数据（`packages/installer/optifine.ts:L73-L170`, `InstallCoordinator.ts:L538-L657`）**：
     * OptiFine 官方无公开 Maven，国内环境下由 `https://bmclapi2.bangbang93.com/optifine/${mcversion}/${type}/${patch}` 拉取安装包缓存至 `libraries/optifine/OptiFine/<ver>/OptiFine-<ver>-universal.jar`。
     * **无需硬编码版本映射**：直接打开安装包定位 `net/optifine/Config.class`（兼容旧版根目录 `Config.class` 与混淆版 `notch/net/optifine/Config.class`），用 ASM 读取 `MC_VERSION`、`OF_EDITION`、`OF_RELEASE` 三个常量字段及包内 `launchwrapper-of.txt`；提取 `launchwrapper-of-<ver>.jar` 后，启动 Java 执行 `java -cp <installer> optifine.Patcher <vanillaMcJar> <installer> <destLibraryJar>` 对原版 Jar 做差异提取生成纯净补丁库！
     * **叠加在 Forge 上时的关键覆写（`InstallCoordinator.ts:L632-L640`）**：当检测到父版本含有 Forge 库（`installFromForge = true`）时，必须将游戏启动参数中的 `--tweakClass` 从独立模式的 `optifine.OptiFineTweaker` 替换为 **`optifine.OptiFineForgeTweaker`**，并强制继承 Forge 父版本的 `mainClass`（防止 OptiFine 默认的 `launchwrapper.Launch` 覆盖掉现代 Forge 的 `ModLauncher` / `BootstrapLauncher`），或对兼容直接做 Mod 加载的版本走 `applyOptifineModPlan` 拷入实例 `mods/` 目录！
  4. **Forge 全历史三代架构与 NeoForge 深度兼容（`forge.ts` / `forgeWorkflow.ts` / `neoforge.ts`）**：
     * **第一代（超远古 `1.4.x` 无 Installer 时代，`resolveLegacyForgeUniversalMaterialization:L358-L433`）**：下载 `universal.zip`，通过 `merge-zip` 原语将原版 `client.jar` 与 `universal.zip` 流式合并为 `forge-<ver>.jar`（**必须设置 `excludePrefixes: ['META-INF']` 抹除 Mojang 数字签名，否则 JVM 启动即抛 `SecurityException: SHA1 digest error`**！），并自动注入早已从官方源消失、托管在 `files.multimc.org/fmllibs/` 的四大远古 FML 核心库（`guava-12.0.1`、`argo-2.25`、`asm-all-4.0`、`bcprov-jdk15on-147`）。
     * **第二代（远古 `1.7.10 ~ 1.12.2` `versionInfo` 时代，`resolveLegacyForgeInstallerMaterialization:L313-L356`）**：
       * **1.7.10 ~ 1.8.9 奇葩双后缀 Maven 坐标陷阱（`resolveForgeArtifactVersion:L571-L578`）**：MC `1.7.x` 与 `1.8.x` 的 Forge 官方 Maven 版本号末尾额外多带了一遍 `-${minecraft}`（例如 `1.7.10-10.13.4.1614-1.7.10`、`1.8.9-11.15.1.2318-1.8.9`）！不补这段尾缀会导致拼接出的 Maven URL 全部 404！
       * 安装包内无独立 `version.json`，直接从 `install_profile.json` 的 `versionInfo` 字段提取版本定义，并将包内根目录的 `forge-*-universal.jar`（或 `minecraftforge-universal-*`）提取到 `libraries/net/minecraftforge/...` 目标路径，全程无需运行 Java Processor。
     * **第三代（现代 `1.13+` Forge & NeoForge 字节码修补时代，`resolveForgeInstallerMaterialization:L170-L311`）**：
       * **NeoForge 1.20.1 历史过渡坐标分流（`InstallCoordinator.ts:L1206-L1215`）**：1.20.1 早期的 NeoForge 版本号以 `47.` 或 `1.20.1-47.` 开头，其 Maven artifactId 仍叫 `net.neoforged:forge:1.20.1-47.x`，直到 1.20.2+ 才正式更名为 `net.neoforged:neoforge:<ver>`！
       * **Installer `.jar.sha1` Sidecar 前置强校验（`neoforge.ts:L14-L55`）**：下载 NeoForge Installer 前并发请求 `${url}.sha1`（兼容纯哈希或 `<sha1>  <filename>` 格式）与 `HEAD` `content-length`。注释揭示血泪教训：若镜像站返回一个长度凑巧非零但内部 `data/client.lzma` 损坏的 Installer，后续 `binarypatcher` 不会报错退出，而是静默生成一个空 JAR 导致游戏启动崩溃！
       * **服务端 `shim.jar` 提取与双端共用 `client.lzma` 动态映射（`forge.ts:L226-L276`）**：
         1. 现代 Forge 服务端启动入口 `forge-<ver>-shim.jar` **未在公网 Maven 发布**，仅打包在 Installer 的 `maven/` 目录内，解包阶段必须显式提取，否则开服必报 `unable to access jarfile ...-shim.jar`；
         2. **最新 NeoForge (`>= 26.x` / `InstallerTools 4.x`) 重大格式变更**：新版 NeoForge 删除了 `data/server.lzma`，客户端与服务端在 `install_profile.json` 中的 `data.BINPATCH.client` 和 `data.BINPATCH.server` **同时指向同一个 `/data/client.lzma`**！XMCL 通过 `lzmaMavenByDataPath['/' + entry.fileName] = '[...:clientdata@lzma]'` 建立动态字典遍历重写双端 `BINPATCH`，彻底杜绝服务端安装时去磁盘找 `/data/client.lzma` 抛 `FileNotFoundException` 的崩溃！

#### 3.3 `install_profile.json` Post-Processor 变量插值、隐式目录保护与 `MultiJarLauncher` 隔离批处理黑科技

* **上游源码定位**：
  * `packages/installer/profile.ts:L170-L646` -> `resolveProcessors`, `isProcessorOutputDirectory`, `resolvePostProcessJavaTask`, `parseArgumentsFromArgsFile`, `classpathEntryToLibraryName`, `isEmptyOrCorruptArchive`
  * `packages/installer/serverProfile.ts:L20-L171` -> `resolveForgeServerProfileTasks`
  * `xmcl-runtime/install/utils/MultiJarLauncher.java:L1-L55` -> `class MultiJarLauncher`
  * `xmcl-runtime/install/InstallCoordinator.ts:L149-L151, L1136-L1168, L1306-L1309` -> `LockKey.libraries` + `LockKey.forgePostProcess`, `resolveForgeProcessor`

* **核心机制拆解与魔鬼防崩点**：
  1. **Post-Processor 变量插值与 Maven 方括号展开（`resolveProcessors:L170-L263`）**：
     * **第一步 `sides` 过滤**：若 `proc.sides` 存在且不包含当前 `side`（`'client'` 或 `'server'`），直接跳过该处理器。
     * **第二步 `[group:artifact:version:classifier@ext]` 方括号路径展开**：既对 `installProfile.data` 中每一项的 `{ client, server }` 值做展开，也对 `proc.args` 中直接书写的 `[...]` 参数展开为 `<libraries>/<maven_path>` 绝对路径。
     * **第三步 `{VARIABLE}` 占位符替换**：内置 5 个系统变量 `{SIDE}`、`{MINECRAFT_JAR}`、`{ROOT}`、`{MINECRAFT_VERSION}`、`{LIBRARY_DIR}` 并合并展开后的 `installProfile.data` 字典，匹配正则 `/{([A-Za-z0-9_-]+)}/g` 替换 `args` 以及 `outputs` 的 Key 与 Value，同时**剥离 `outputs` SHA1 值两端的单引号 `.replace(/'/g, '')`**（Forge 官方 `install_profile.json` 的 `outputs` 值里普遍带着字面量单引号如 `"'a1b2c3...'"`！）。
  2. **四大救命级隐藏防崩点（每一个都是踩过真坑的结晶！）**：
     * **防崩点 A：`BUNDLER_EXTRACT --libraries` 共享目录误删惨案防护（`isProcessorOutputDirectory:L238-L276`）**：
       许多 Processor 未在 `outputs` 字段显式声明产物，而是在 `args` 中传 `--output <path>` 或 `--out-jar <path>`。XMCL 会自动嗅探这两个参数补充进 `outputs` 以用于幂等跳过与失败清理。**但致命陷阱在于**：服务端/新版 `InstallerTools` 的 `--task BUNDLER_EXTRACT --libraries`（或 `--all`）传入的 `--output` 是**整个全局共享 `libraries/` 根目录**（有时还不带末尾斜杠）！一旦将其误当作输出文件：① 失败清理 `removeOutputs` 会尝试删除用户的共享 `libraries`；② 幂等检查发现目录存在就误以为解压已完成！因此 `isProcessorOutputDirectory` 专门识别路径末尾斜杠、`BUNDLER_EXTRACT` 的 `--libraries`/`--all` 模式以及归一化等于 `ROOT` / `LIBRARY_DIR` 的路径将其排除出文件 `outputs`，并将存在无输出处理器的任务设为 `skipIfOutputsValid: false` 强制每次跑完提取！
     * **防崩点 B：`mappings.tsrg` 合法后续覆写导致的 SHA1 恒失配豁免（`profile.ts:L157-L163, L321-L329, L599-L607`）**：
       在 Forge 修补链中，前一个 Processor 生成 `mappings.tsrg` 并声明了初始 SHA1，但**紧接着后面的 Processor 会原地修改覆写这个 `mappings.tsrg`**！若死板地按第一个 Processor 声明的 SHA1 去做事后校验或 `diagnoseProfile`，会导致刚刚成功装好的 Forge 永远被诊断为“文件损坏需要重装”死循环！因此对 `/mappings\.tsrg$/i` 强制清空预期 SHA1，仅检查文件存在且非空。
     * **防崩点 C：`binarypatcher` 22 字节合法空 ZIP 静默投毒检测（`isEmptyOrCorruptArchive:L562-L583`）**：
       当输入 LZMA 流异常时，Forge/NeoForge 的 `binarypatcher` 退出码依然为 `0`，并在目标路径写出一个仅含 22 字节 EOCDR 的**合法空 ZIP 文件（0 entries）**！普通 `size > 0` 检查全部放行，直到游戏启动报 `ClassNotFoundException`。XMCL 对所有无预期 SHA1 的 `.jar`/`.zip` 处理器输出强制开包遍历并解压读取非目录 Entry，条目数 `<= 0` 或解压抛错一律判定为损坏！
     * **防崩点 D：服务端 `win_args.txt` / `unix_args.txt` 独立布尔 JVM 标志吞噬 `-jar` 与多段 Classifier 截断（`profile.ts:L365-L448`）**：
       现代 Forge（如 `26.1.2-64.0.8`）服务端生成的 `win_args.txt` 在 `-jar forge-...-shim.jar` 前面插入了无参标志 `-XX:+UseCompactObjectHeaders`。旧解析器把所有非 `-D` 开头的参数都当成 `key value` 成对吞取，结果把 `-jar` 当成了 `-XX:...` 的值，把 `shim.jar` 误当成 MainClass！新代码白名单列举了真正携带后继参数值的 `JVM_VALUE_OPTIONS`（`-p`, `-cp`, `--module-path`, `--add-opens`, `--add-exports` 等 11 项），并在反推 Maven 坐标时通过 `fileName.slice(`${artifactId}-${version}-`.length)` 完整保留像 `netty-transport-native-epoll-...-linux-x86_64.jar` 这样的多段带横杠 Classifier！
  3. **`MultiJarLauncher.java` 单 JVM 隔离 ClassLoader 批处理加速（55 行代码砍掉 80% 修补耗时）**：
     * 现代 Forge / NeoForge 拥有 5 ~ 9 个串行 Java Processors。传统启动器串行 `spawn` 8 次 `java.exe`，在开启了 Windows Defender 实时扫描的低配电脑上，光 8 次 JVM 冷启动 + 类加载就要耗费 25 ~ 50 秒！
     * XMCL 将一段预编译的 55 行零依赖 `MultiJarLauncher.class` 释放到临时工作区，把所有 Processors 的 `[mainClass, cpCount, ...cpJars, ...args]` 以 `\0` 拼接再做 **Base64 编码**作为命令行参数一次性传给单个 `java` 进程（**顺带彻底免疫 Windows `CreateProcess` 含空格、中文、括号或特殊符号路径的引号转义 Bug**！）。
     * 在 `MultiJarLauncher.launch()` 内部：
       ```java
       ClassLoader parent = ClassLoader.getSystemClassLoader().getParent(); // PlatformClassLoader (Java 9+) / ExtClassLoader (Java 8)
       try (URLClassLoader loader = new URLClassLoader(urls, parent)) {
           thread.setContextClassLoader(loader);
           Class<?> entrypoint = Class.forName(mainClass, true, loader);
           entrypoint.getMethod("main", String[].class).invoke(null, (Object) args);
       } finally {
           thread.setContextClassLoader(previous);
       }
       ```
       * **两大核心精髓**：① 父加载器取 `getSystemClassLoader().getParent()`，确保不同 Processor 各自携带的不同版本 ASM / Guava / Gson 彻底隔离互不干扰；② 使用 `try-with-resources` 在每个 Processor 跑完后**立即调用 `URLClassLoader.close()`**，强制关闭底层打开的所有 `.jar` 文件描述符，**防止在 Windows 下前一个 Processor 锁住 JAR 导致后一个 Processor 覆写报 `ERROR_SHARING_VIOLATION`**！若某个极端 Processor 内部调了 `System.exit()` 导致后续输出缺失，`executeJava` 的 `strategies[1]` 自动兜底退回逐进程模式，兼顾极致速度与 100% 兼容性！
  4. **上游源码 Bug 抓虫：`InstallCoordinator.ts:L1136-L1168` 的 `DOWNLOAD_MOJMAPS` `.original.tsrg` 悬空死代码陷阱**！
     * 为解决官方 `InstallerTools` 执行 `DOWNLOAD_MOJMAPS` 时在 Java 内部直连 Mojang 官方源（不走启动器 BMCLAPI 镜像导致国内高频卡死超时）的问题，`resolveForgeProcessor` 拦截不含 `--sanitize` 的 `DOWNLOAD_MOJMAPS` 任务，改为由启动器多源下载器从 BMCLAPI 下载 `version.json` 中的 `${side}_mappings` 并返回 `{ handled: true }`（跳过该 Java Processor）。
     * **抓虫实锤**：对现代 NeoForge（`--output` 为 `client_mappings.txt`），`output.replace('.tsrg', '.original.tsrg')` 不改变路径，直接下到目标位置，运行正常；但对 **`1.17 ~ 1.20.1` 不带 `--sanitize` 且 `--output` 以 `.tsrg` 结尾的 Forge**，Mojang 官方下下来的是 **ProGuard `.txt` 格式**而非 TSRG 格式！XMCL 代码把文件下到了 `...-mappings.original.tsrg`，却在重构 `forgeWorkflow.ts` 时**漏掉了调用 `xmcl-runtime/install/utils/formatMinecraftSrg.ts`**（全库搜无任何 `import`，已沦为孤立死代码）将其转换为 `.tsrg`，导致下游 `MERGE_MAPPING` 因找不到 `{MOJMAPS}` 直接崩溃！

#### 3.4 `.install-lock` 时间戳增量自检（`diagnose`）、并发双锁解耦与最小化局部修复

* **上游源码定位**：
  * `packages/installer/diagnose.ts:L46-L106` & `packages/installer/installer.ts:L48-L111` -> `diagnoseFile`, `diagnoseInstallation`
  * `xmcl-runtime/install/DiagnosisCache.ts:L1-L90` -> `InFlightCache`, `FreshResultCache`
  * `xmcl-runtime/install/InstallCoordinator.ts:L660-L725, L1458-L1885` -> `markVersionInstallation`, `install`, `applyInstanceVersionRecipeImpl`, `diagnose`

* **核心机制拆解**：
  1. **`.install-lock` 毫秒级启动前自检快筛**：
     * 每次某版本完整安装或修复完毕后，在 `versions/<id>/.install-lock` 原子写入 `{ schemaVersion: 1, version, timestamp }`。
     * 游戏启动前或切换实例触发 `diagnose()` 时：
       * 先经 `FreshResultCache`（30 秒新鲜度 TTL、容量 32 LRU、并发重复诊断请求合并、`install()` 开始与结束时递增 `generation` 防止陈旧异步诊断结果回写缓存！）；
       * 读取 `.install-lock` 的 `timestamp` 传入 `diagnoseInstallation`：对所有 Libraries、Assets、Processor Outputs，只要文件存在且 **`fstat.mtimeMs <= timestamp`**，直接认定未被篡改免算 SHA1（百余个库 + 三千个 Assets 自检耗时 `< 30ms`），同时对 `client.jar` 与用户手动点击“强制重新安装（`strict: true`）”的场景置 `timestamp = undefined` 全量实算 SHA1（经 `diagnosisChecksums` 合并并发同文件哈希计算）。
  2. **按受损角色精准外科手术式修复（`VersionRepairManifest`）**：
     * `classifyLibraries` 将诊断出的损坏项拆解到 `InstallIssue` 的 5 个独立槽位：`jar`（原版核心）、`libraries`（普通 Maven 库）、`assetsIndex` / `assets`（资源对象）、`profile` / `forge`（Forge/NeoForge 修补产物损坏）、`optifine`（OptiFine 补丁库损坏）。
     * 修复流水线**只重下/重跑受损的那一个最小子集**（例如玩家误删了 2 个普通依赖库，仅并发补下这 2 个 JAR，绝不重跑耗时的 Forge Java Processors；唯有 `srg.jar` / `client-extra.jar` 等 Processor 产物缺失时才重触发 `applyModernForgeWorkflow`）！
  3. **四把细粒度互斥锁彻底消除死锁与并发踩踏（`InstallCoordinator.ts` & `InstallCoordinator.test.ts:L6-L40`）**：
     * `LockKey.instanceVersion(instancePath)` vs `LockKey.instance(instancePath)` **双锁正交解耦**：整合包导入时，`InstanceInstallService` 持有 `instance(path)` 下载数百个 Mod，而加载器安装在 `instanceVersion(path)` 锁下**完全并行推进**，互不阻塞！
     * `LockKey.libraries` + `LockKey.forgePostProcess(mcVersion)`：当两个同为 `1.20.1` 的整合包排队或并发安装 Forge/NeoForge 时，全局串行化共享 `libraries/` 下的字节码修补阶段，防止两个 `MultiJarLauncher` 同时读写同一个共享 `net/minecraft/client/1.20.1-.../client-srg.jar` 引发文件锁冲突与字节撕裂！
     * **已安装版本的 Java 漏检修复（Issue `#1799` / `#1782`，`L749-L760`）**：当本地已有现成的 `1.20.1-forge-47.3.0`（`!issue` 文件齐全）时，仍必须调用 `ensureSelectedInstanceJava` 检查当前系统是否具备匹配的 **Java 17**（注意：Forge 1.18~1.20.4 在 Java 21/25 下因 Nashorn/模块限制无法启动，必须精确匹配 Java 17 而非 `>= 17`！），缺失则自动静默拉取对应托管运行时。

* **MorphCraft 吸纳落位方案（落位 `crates/core-installer`）**：
  1. **构建强类型 Rust 三原语安装引擎（`crates/core-installer/src/engine.rs`）**：
     * 全面移植改良 XMCL 的 `InstallWorkflow -> InstallManifest (Files | Materialize | Java)` 声明式分阶段状态机架构，结合 `core-net` 的国内 BMCLAPI + 官方源自动回退下载池与 `task_bus.rs` 50ms 节流进度树：
       * 将 Forge/NeoForge 修补步骤实时映射为对新手友好的直观中文子进度（如 `正在解压 NeoForge 二进制补丁包...` -> `正在单进程批处理修补游戏核心字节码 (3/6)...` -> `正在校验修补产物完整性...`），完美契合 `SPECIFICATION.md` Phase 2 交付要求！
  2. **完整移植 55 行 `MultiJarLauncher` 单 JVM 隔离批处理加速 + 双策略自动回退（落位 `crates/core-installer/src/processors/batch_launcher.rs`）**：
     * 在 `crates/core-installer` 中直接内嵌开源透明的 `MultiJarLauncher.java` 源码与固定目标字节码（编译目标 `-source 8 -target 8`，确保从 `1.13` 所需的 Java 8 到 `1.21+` 所需的 Java 21/25 100% 字节码兼容！并在 `build.rs` / CI 中可重复校验字节码一致性，杜绝神秘黑盒二进制块）。
     * 完整吸纳 `Base64` + `\0` 参数编码、`SystemClassLoader.getParent()` 类隔离、`URLClassLoader.close()` Windows 句柄释放，以及批处理失败清扫 `outputs` 后自动回退逐进程直跑的双保险机制；同时自动将用户在 MorphCraft 配置的 HTTP/SOCKS5 代理注入 `-Dhttp.proxyHost` / `-DocksProxyHost` JVM 参数。
  3. **彻底修复 XMCL 的 `DOWNLOAD_MOJMAPS` `.tsrg` 悬空死代码 Bug，实现纯 Rust 零 JVM 镜像加速映射准备（落位 `crates/core-installer/src/processors/mojmaps.rs`）**：
     * 拦截 `--task DOWNLOAD_MOJMAPS`：
       * 通过 `core-net` 优先从 BMCLAPI 极速下载 `version.json` 中带官方 SHA1 校验的 `downloads.{side}_mappings`（ProGuard `.txt` 格式）；
       * 若 `--output` 以 `.txt` 结尾且无 `--sanitize`（现代 NeoForge）：直接原子落盘至 `--output`，耗时从直连 Mojang 的数十秒降至 `< 0.5s`！
       * 若 `--output` 以 `.tsrg` 结尾或含 `--sanitize`（`1.17 ~ 1.21` Forge）：**绝不重蹈 XMCL 只下 `.original.tsrg` 忘做转换的覆辙**——我们将在 Stage 4-A 精读 HMCL `ForgeNewInstallTask` 后，直接用纯 Rust 实现与 `srgutils` `IMappingFile.load().write(TSRG)` 字节级等价的 ProGuard -> TSRG 转换（或将已下载的映射安全喂给本地离线转换器），彻底消灭安装 Forge 时唯一残存的海外直连网络请求！
  4. **吸纳全部 6 项边缘防崩护栏与增量自检机制**：
     * 纳入 `isProcessorOutputDirectory`（保护 `BUNDLER_EXTRACT --libraries` 共享目录）、`mappings.tsrg` 哈希漂移豁免、`isEmptyOrCorruptArchive`（拦截 `binarypatcher` 22 字节空 ZIP）、`lzmaMavenByDataPath`（兼容 NeoForge 26.x 双端共用 `data/client.lzma`）、`shim.jar` 提取 + `JVM_VALUE_OPTIONS` 服务端参数解析，以及 `1.7.10~1.8.9` 双后缀 `${mc}-${forge}-${mc}` 坐标拼装规则。
     * 在 `instance_components` 组件栈（`SPECIFICATION.md` 4.3 节表 3）基础上，为每个共享底层加载器版本维护 `.install-lock.json` 时间戳锚点与内存 30s `FreshDiagnosisCache`，实现日常点击“启动游戏” `< 30ms` 静默完整性校验，发现缺损自动弹窗或无感触发最小子集增量自补齐！
  5. **`THIRD_PARTY_NOTICES.md` 预登记清单补充（Stage 2-B）**：
     * 上游项目：`X Minecraft Launcher (XMCL)` (`https://github.com/Voxelum/x-minecraft-launcher`)
     * 许可证：`MIT License` | 版权声明：`Copyright (c) 2023 ci010 (cijhn@hotmail.com)`（注：`packages/yauzl` 派生自 `Josh Wolfe` 的 `yauzl` [`MIT`]；`packages/asm` 派生自 `INRIA, France Telecom` 的 `OW2 ASM` [`BSD-3-Clause`] —— 若 MorphCraft 采用自主编写的纯 Rust `.class` 常量池读取器与 `lenient_zip.rs` 则无需携带 JSweet ASM 代码，仅需对借鉴自 XMCL 的算法与状态机保留 `MIT` 版权声明）
     * 借鉴与改良范围：`@xmcl/yauzl` 的 PackSquash `0xFFFF` 与魔改材质包 `Lenient CD-Scan` 字节扫描策略、`@xmcl/resourcepack` 的 `leniencyRescueJson` 控制字符状态机、`@xmcl/mod-parser` 的五级远古 Forge/OptiFine 元数据提取策略、`xmcl-runtime` 的 CurseForge MurmurHash2 空白剥离规则，以及 `@xmcl/installer` 的三原语事务清单（`files`/`materialize`/`java`）、`MultiJarLauncher` 单 JVM `URLClassLoader` 隔离批处理协议与 Post-Processor 边缘防崩规则集。


---

## Stage 2-C：P2P 局域网多播代理与房间实例环境差分同步协议

### 0. P2P 联机（`Together`）与房间环境差分同步模块拓扑全景

在 `54321757` 最新架构中，XMCL 将早期散落在 `PeerService` 内的 WebRTC 与局域网转发代码重构抽离为平台无关的核心协议包 `@xmcl/multiplayer-core`，配合双引擎 WebRTC 传输后端（Chromium `MessageChannelMain` 跨进程桥 vs C++ `node-datachannel` 单端口复用）与基于本地 HTTP Loopback 网关的 `peer://` 增量文件同步管线：

```text
xmcl/
├── packages/
│   ├── client/
│   │   └── lan.ts                                # Minecraft UDP 多播嗅探与伪造广播器 (224.0.2.60 / FF75:230::60 : 4445)
│   ├── multiplayer-core/lib/                     # 【核心包 1】无运行时耦合的 P2P 房间、代理桥接与文件传输状态机
│   │   ├── multiplayer.ts                        # TogetherMultiplayer 顶层编排、ICE 凭证续期、6 次重连熔断与房间生命周期
│   │   ├── peer.ts                               # TogetherPeer: metadata/files/minecraft 三类 DataChannel 多路调度与 TCP bridge()
│   │   ├── peerConnection.ts & codec.ts          # enableIceUdpMux 兼容 Offer 生成器与 'm1.' + Gzip + 32KB 分片 Base64 离线连接码
│   │   ├── room.ts                               # TogetherRoom: 星型 Master-Member 信令状态机、15s 闪断重映射与房主退出自动禅让
│   │   ├── fileTransfer.ts                       # FileTransferChannel: 16KB 切片、JSON 控制帧 + 二进制流串行队列与双向 pause/resume 背压
│   │   ├── peerDownload.ts                       # 本地 127.0.0.1:25566 HTTP/1.1 代理网关（将 peer:// 翻译为标准 HTTP 流供下载器消费）
│   │   ├── localNetwork.ts                       # LocalNetwork / LocalServer / LocalSocket / SharedFiles 平台抽象契约与日志错误脱敏器
│   │   └── selectedCandidate.ts                  # WebRTC selectedCandidatePair 探测（直连 host/srflx/prflx vs 中继 relay 分类）
│   ├── wrtc-multiplayer/lib/
│   │   └── NodeDataChannel.ts                    # 按需热加载 node_datachannel.node 并锁定单 UDP 端口 35565 (enableIceUdpMux: true)
│   ├── nat-api/lib/
│   │   └── {ssdp,upnp,pmp,device}.ts             # 多网卡 SSDP 网关发现、UPnP AddPortMapping (兼容 1-based 索引路由器) 与 NAT-PMP 协议栈
│   └── instance/
│       ├── files.ts & manifest_generation.ts     # InstanceManifest 契约、环境一致性 SHA-256 fingerprint 与扫描过滤规则
│       ├── files_discovery.ts                    # 基于 SQLite Inode 快照免算哈希秒级生成清单 + Windows 盘符保留名 (pagefile.sys) 防崩
│       ├── files_delta.ts                        # 基于 oldInstallTime < mtime + 最强哈希的实例文件三向差异计算
│       └── files_handler.ts                      # 三级瀑布流分发器：本地 CAS 硬链接 -> 公网 CDN 镜像优先 -> peer:// P2P 兜底
├── xmcl-runtime/
│   ├── peer/
│   │   ├── PeerService.ts & PeerServiceFacade.ts # 服务暴露、敏感 SDP/Token 日志递归脱敏、peer:// -> http://localhost:25566 Base64Url 转换
│   │   └── {BrowserRtcProtocol,BrowserRtcHost,BrowserRtcProvider}.ts # 主进程经 MessagePort 远程操控渲染层 Chromium RTCPeerConnection
│   ├── yggdrasilServer/
│   │   └── pluginYggdrasilHandler.ts             # 本地 Yggdrasil 皮肤代理：回调 kPeerFacade.queryGameProfile 实现离线局域网队友皮肤互显
│   └── instanceIO/
│       ├── InstanceManifestService.ts            # 实例清单生成与 Modrinth/CurseForge 128 批公网下载直链自动补全
│       ├── InstanceInstallService.ts             # 渐进式工作区事务安装、计划抢占 (Supersede) 与未解析文件追踪
│       └── SharedProfileService.ts               # 纯公网 Mod 轻量云端分享链接（自动剔除非公网本地 JAR 与配置）
├── xmcl-electron-app/
│   ├── main/
│   │   ├── pluginMultiplayer.ts                  # 组装 Electron 宿主级 LocalNetwork / SharedFiles / WebRTC Provider / Telemetry
│   │   ├── mainMultiplayerAdapters.ts            # IPv4+IPv6 双栈 LAN 绑定、[requestedPort, 0] 端口回退与 realpath 沙箱白名单文件读取器
│   │   ├── BrowserRtcController.ts               # Electron MessageChannelMain 句柄握手与渲染进程生命周期绑定
│   │   └── networkDiagnostics.ts                 # STUN 3 次采样 NAT 类型判定与 SSDP/UPnP 路由器型号嗅探
│   └── preload/
│       └── multiplayerRtc.ts                     # 7 行无状态 Chromium WebRTC 宿主挂载脚本
└── xmcl-keystone-ui/src/
    ├── composables/{peers,instanceSharing}.ts    # 房主开局域网自动静默分享 (autoShareLanInstance) 与 defaultSharingRoots 默认范围
    └── views/{AppShareInstanceDialog,MultiplayerDesktop,BigPictureMultiplayer}.vue # 访客一键匹配/更新/新建实例并直连进服闭环
```

---

### 1. Minecraft 局域网广播嗅探、本地 TCP 双向流桥接与伪造多播注入闭环

#### 1.1 Minecraft 局域网 UDP 多播协议解析与双网卡/虚拟网卡劫持缺陷剖析

* **上游源码定位**：
  * `packages/client/lan.ts:L4-L104` -> `LAN_MULTICAST_ADDR = '224.0.2.60'`, `LAN_MULTICAST_ADDR_V6 = 'FF75:230::60'`, `LAN_MULTICAST_PORT = 4445`, `class MinecraftLanDiscover`
  * `packages/client/lan.test.ts:L34-L49` -> `addMembership EADDRNOTAVAIL` 回归测试
  * `xmcl-electron-app/main/mainMultiplayerAdapters.ts:L133-L212` -> `createMainLocalNetwork()`, `ensureLanDiscovery()`, `broadcastLan()`
  * `packages/multiplayer-core/lib/multiplayer.ts:L78-L85` -> `lanDiscoveryListener`

* **核心机制拆解**：
  1. **原版局域网发现报文格式**：当玩家在 Minecraft 单人世界中点击“对局域网开放（Open to LAN）”后，游戏内部 `LanServerPinger` 线程每 **1.5 秒**向 IPv4 多播地址 `224.0.2.60:4445`（现代版本同时支持 IPv6 多播地址 `FF75:230::60:4445`）发送一段 UTF-8 UDP 负载：
     ```text
     [MOTD]<玩家名 - 世界名称>[/MOTD][AD]<本地TCP随机端口>[/AD]
     ```
  2. **端口复用与双协议族容错监听**：
     * `MinecraftLanDiscover` 通过 `dgram.createSocket({ type, reuseAddr: true })` 开启 `SO_REUSEADDR`，确保启动器与本机正在运行的多个 Minecraft 客户端能够同时绑定 `UDP 4445` 端口而不会触发 `EADDRINUSE`。
     * `createMainLocalNetwork` (`mainMultiplayerAdapters.ts:L135-L157`) 同时实例化 `'udp4'` 与 `'udp6'` 两个监听器并发 `bind()`，通过 `Promise.allSettled` 聚合——只要任一协议族绑定成功（兼容禁用 IPv6 的精简版 Windows 系统），整个 LAN 发现层即进入就绪态；广播注入时同样向存活的所有协议族并发重放。

* **魔鬼细节 / 隐藏防崩点与上游源码抓虫**：
  1. **【上游缺陷抓虫 1】未枚举物理/回环网卡绑定多播接口，遭遇 Clash TUN / WSL2 / Hyper-V 虚拟网卡抢占默认多播路由时“既嗅探不到、也广播不进”！**
     * 翻看 `packages/client/lan.ts:L37-L46, L68-L88`：
       ```ts
       // bind() 未指定网卡 IP，默认绑定 0.0.0.0 (INADDR_ANY)
       this.socket.bind(LAN_MULTICAST_PORT, () => resolve())
       // listening 事件中 address.address 恒为 '0.0.0.0'！
       sock.addMembership(this.#group, type === 'udp4' ? address.address : undefined)
       // broadcast() 同样未调用 setMulticastInterface()！
       this.socket.send(`[MOTD]${inf.motd}[/MOTD][AD]${inf.port}[/AD]`, LAN_MULTICAST_PORT, this.#group, ...)
       ```
     * **底层致命机理**：在 Windows 多网卡机器（装有 WSL2 `vEthernet`、Hyper-V、VMware、Clash/Sing-box TUN 虚拟网卡、Radmin VPN / ZeroTier 等——国内玩家几乎人手一套）上，向 `IP_ADD_MEMBERSHIP` 传入 `0.0.0.0` (`INADDR_ANY`) 时，Windows TCP/IP 协议栈**仅会挑选路由表中跃点数（Metric）最低的那唯一一张默认网卡加入 IGMP 多播组**，发送多播包时也只从该默认网卡发出！
     * 极具讽刺意味的是，XMCL 自家的 UPnP 模块 `packages/nat-api/lib/ssdp.ts:L14-L47` 明明知道必须遍历 `os.networkInterfaces()` 为每张非内部网卡分别建 Socket 发多播，但在 `lan.ts` 中却偷懒只绑了 `0.0.0.0`！导致一旦虚拟网卡跃点数低于物理网卡或回环网卡：① 房主端嗅探不到本机 MC 开放的端口（被迫在 `PeerService.ts:L281` 提供手动填端口号的 `exposePort` 按钮补救）；② 访客端伪造的 `224.0.2.60:4445` 广播被塞进 TUN 隧道丢弃，访客打开 MC 多人列表一片空白！
  2. **防自嗅探无限回环风暴（Self-Proxy Loop Guard，`multiplayer.ts:L79`）**：
     * 访客端在本地开好代理端口 `localPort` 后，会每隔 1.5s 向本机 `224.0.2.60:4445` 发射 `[AD]localPort[/AD]` 骗自己的 Minecraft。但这包数据会立刻被访客自己的 `MinecraftLanDiscover` 抓到！
     * 若不拦截，访客启动器会误以为“访客自己也在开服”，反手把 `localPort` 当作房主世界广播给所有联机队友，队友再开代理再广播，瞬间引爆指数级端口耗尽死循环！XMCL 在 `lanDiscoveryListener` 第一行用 `Array.from(peers.values()).some((peer) => peer.hasLocalProxy(server.port))` 精准剔除了所有属于本机代理池 `TogetherPeer.proxies` 的端口。
  3. **`addMembership` 同步异常兜底与正则换行截断细节**：
     * 飞行模式或无活动网卡时，`sock.addMembership` 会在 `listening` 回调中**同步抛出 `EADDRNOTAVAIL`**（见 `lan.test.ts:L35-L48`），源码使用 `try/catch` 转为 `error` 事件避免主进程 Uncaught Exception 崩溃。
     * 但 `lan.ts:L51` 的 `/\[MOTD\](.+)\[\/MOTD\]/g` 缺少 `s` (`dotAll`) 标志且使用了 `+` 而非 `*`，遇到多行彩色自定义 MOTD（含 `\n`）或空 MOTD 时会匹配失败退化为空字符串。

#### 1.2 访客端本地 TCP 映射、每连接独立 DataChannel 桥接（`bridge`）与背压流控剖析

* **上游源码定位**：
  * `packages/multiplayer-core/lib/peer.ts:L421-L453, L551-L654, L749-L921` -> `handleMetadata('lan')`, `ensureProxy()`, `connectMinecraft()`, `bufferChannelWhileConnecting()`, `bridge()`
  * `xmcl-electron-app/main/mainMultiplayerAdapters.ts:L18-L108, L298-L323` -> `NodeLocalSocket`, `NodeLocalServer`, `listen()`
  * `xmcl-keystone-ui/src/composables/peers.ts:L166-L188` -> `otherExposedPorts` (10s 过期淘汰)
  * `xmcl-runtime/yggdrasilServer/pluginYggdrasilHandler.ts:L13-L80` -> `getProfile()` 跨端离线皮肤透传

* **核心机制拆解（7 步零感知进服闭环）**：
  ```mermaid
  sequenceDiagram
      participant HostMC as 房主 Minecraft (127.0.0.1:P_orig)
      participant HostXMCL as 房主 XMCL (TogetherPeer)
      participant GuestXMCL as 访客 XMCL (TogetherPeer)
      participant GuestMC as 访客 Minecraft

      HostMC->>HostXMCL: 1. UDP 多播 224.0.2.60:4445 [MOTD]..[/MOTD][AD]P_orig[/AD] (每 1.5s)
      HostXMCL->>GuestXMCL: 2. metadata DataChannel 发送 {"type":"lan","payload":{"port":P_orig,"motd":..}}
      GuestXMCL->>GuestXMCL: 3. listen([P_orig, 0]): 优先绑同端口 P_orig，冲突则秒退 port=0 交内核分配 P_local
      GuestXMCL->>GuestMC: 4. 伪造 UDP 多播 224.0.2.60:4445 & FF75:230::60:4445 [AD]P_local[/AD]
      Note over GuestMC: 多人游戏 -> 局域网世界自动刷出房间！
      GuestMC->>GuestXMCL: 5. 发起 TCP 连接 (ServerListPing 短连接 / 游戏正式长连接) -> P_local
      GuestXMCL->>HostXMCL: 6. 每条 TCP 连接新建独立 DataChannel(label=String(P_orig), protocol="minecraft", ordered=true)
      HostXMCL->>HostMC: 7. bufferChannelWhileConnecting 暂存首包 (<=4MB) -> TCP connect 127.0.0.1:P_orig -> 排空并双向 bridge()
  ```
  1. **同端口优先 + `0` 随机端口一步回退（`mainMultiplayerAdapters.ts:L298-L323`）**：
     `listen()` 仅循环尝试 `[requestedPort, 0]` 两次：优先尝试在本地复刻房主完全一致的端口号（方便房主口头告诉朋友端口直连），一旦遇 `EADDRINUSE` 或 `EACCES`，**绝不递增端口号盲扫**，立即传 `0` 由 OS 内核 `O(1)` 分配空闲临时端口！
  2. **一连接一通道（1 TCP Socket = 1 Ordered SCTP DataChannel）的设计优势**：
     没有在单条 DataChannel 上自己设计 `[conn_id(4B) + len(4B) + payload]` 多路复用帧协议，而是每当访客 MC 发起一条 TCP 连接（例如列表 Ping 一次、正式进服一次），直接调用 `connection.createDataChannel(String(originalPort), { ordered: true, protocol: 'minecraft' })` 动态派生独立 SCTP 流。
     * **粘包/半包天然无感**：Minecraft 自身在 TCP 流上采用 `[VarInt 长度前缀 + Packet ID + Data]` 帧编码，而 `ordered: true` 的 DataChannel 保证字节块严格按序送达——访客端 `socket.on('data')` 读出多少字节就直接发一个 ArrayBuffer 消息，房主端收到后原样按序 `socket.write()` 喂回本地 TCP 栈，由双方 MC 的 Netty `Varint21FrameDecoder` 自行完成帧重组，无任何粘包/半包错位风险，更彻底消除了多连接共享单通道的队头阻塞（Head-of-Line Blocking）！
  3. **早到首包防丢缓冲与 4 MiB 防爆上限（`bufferChannelWhileConnecting:L749-L788`）**：
     房主收到 `datachannel` 事件到异步 `net.Socket.connect(127.0.0.1, port)` 完成本地 TCP 握手之间存在数毫秒时间窗，访客 MC 发出的 `Handshake (0x00)` 首包极易在此期间率先抵达。`bufferChannelWhileConnecting` 立即接管 `channel.onmessage` 缓存早到帧，一旦累积超过 `pendingSocketLimit = 4 * 1024 * 1024` (4 MiB) 立即判定异常洪水攻击强制 `channel.close()`；本地 TCP 建连成功后再通过 `pending.take()` 无损重放进 `bridge()`。
  4. **单向完备的背压流控与双向对称销毁（`bridge:L790-L907`）**：
     * **TCP -> DataChannel 背压**：设 `channel.bufferedAmountLowThreshold = 256 * 1024` (256 KiB)。每次 `channel.send(data)` 后若 `channel.bufferedAmount > 256 KiB`，立即调用 `socket.pause()` 停止从内核 TCP 读缓冲区取数（利用 TCP 滑动窗口自动反压本机 MC），直到 SCTP 缓冲区降至水位线以下触发 `onbufferedamountlow` 再调用 `socket.resume()`。
     * **断线零残留清理**：任一端触发 `close` 或 `error`，均进入带布尔重入锁 `closed` 的统一清理闭包：清空 `pending = []`、执行 `socket.destroy()` 强制发 RST/FIN 释放描述符并关闭 DataChannel。
  5. **隐藏神级体验细节——局域网离线联机跨端皮肤透传（`pluginYggdrasilHandler.ts:L13-L80`）**：
     局域网开放通常工作在离线模式或混合账号下，传统联机队友互相看全是默认 Steve。XMCL 在 `metadata` 通道连通瞬间互换双方的 `ConnectionUserInfo`（含完整 `SKIN`/`CAPE`/`ELYTRA` 纹理 URL），并在启动游戏时自动挂载本地 `authlib-injector` 指向 `http://localhost:<serverPort>/yggdrasil`。当游戏查询联机队友皮肤时，`pluginYggdrasilHandler` 回调 `peerService.queryGameProfile(name)` 动态签发队友真实的皮肤纹理（且特意用 `sha256(text.url)` 作为纹理 URL 路径名，绕过 Mojang `Authlib` 忽略 Query 参数仅按 URL `basename` 缓存皮肤文件的陈年老坑 `L39-L41`）！

* **【上游缺陷抓虫 2 & 3：`bridge()` 的两处隐藏稳定性隐患】**：
  1. **隐患 A（`sctp.maxMessageSize` 超限瞬断风险，`peer.ts:L848`）**：
     对比文件传输通道 `FileTransferChannel`（`fileTransfer.ts:L54-L57` 严谨地按 `Math.min(16384, maxMessageSize)` 切片发送），游戏桥接函数 `bridge()` 竟然**未做任何分片**，直接将 Node `socket.on('data')` 吐出的整块 `Buffer` 塞给 `channel.send(data)`！Node.js `net.Socket` 默认 `highWaterMark` 为 `64 KiB`（65536 字节），而在异构 WebRTC 对接（尤其是 Chromium `maxMessageSize = 65535` 或某些 `libdatachannel` 默认配置）下，一旦房主加载区块瞬间吐出一个满 `65536` 字节的读块，`channel.send` 会当场抛出异常炸断游戏连接！
  2. **隐患 B（DataChannel -> TCP 方向无反向背压，`peer.ts:L898`）**：
     `channel.onmessage` 收到数据后直接裸调 `socket.write(buffer)` 并丢弃了返回的 `boolean` 值。由于标准 WebRTC `RTCDataChannel` 没有 `pause()` 接口，若访客端游戏瞬间卡顿（如切光影阻塞主线程未读 Socket）而房主持续高频下发区块数据，未消费的字节将在启动器进程的 Node Socket 用户态写队列中无上限膨胀。

---

### 2. WebRTC 双传输引擎、信令恢复状态机与国内 NAT4 / IPv6 穿透痛点实证

#### 2.1 Chromium MessagePort 桥 vs `node-datachannel` 单端口复用架构

* **上游源码定位**：
  * `xmcl-runtime-api/src/entities/setting.schema.ts:L103` -> `multiplayerTransport: z.enum(['webrtc', 'node-datachannel']).catch('webrtc')`
  * `xmcl-electron-app/main/pluginMultiplayer.ts:L43-L55` & `BrowserRtcController.ts:L1-L63` & `preload/multiplayerRtc.ts:L1-L7`
  * `xmcl-runtime/peer/{BrowserRtcProtocol,BrowserRtcHost,BrowserRtcProvider}.ts`
  * `packages/wrtc-multiplayer/lib/NodeDataChannel.ts:L1-L54` -> `createNodeDataChannelPeerConnectionProvider(appDataPath, privatePort = 35_565)`
  * `packages/multiplayer-core/lib/peerConnection.ts:L9-L24` -> `createLocalOffer()`

* **核心机制拆解**：
  1. **默认 `'webrtc'` 模式（渲染层 Chromium `libwebrtc` + `MessageChannelMain` 直通桥）**：
     为了既复用 Chromium 工业级 WebRTC 协议栈（规避原生 C++ `.node` 插件在各种 Linux 发行版 glibc 不兼容崩溃），又把联机状态机留在安全持久的 Node 主进程，XMCL 在 `preload/multiplayerRtc.ts` 中仅用 7 行代码创建 `MessageChannel` 把控制端口移交给主进程 `BrowserRtcSession`；**每建立一条 `RTCDataChannel`，就额外派生一对独立 `MessageChannel` 直连转发 `ArrayBuffer`**（`BrowserRtcHost.ts:L93-L106`），并在主进程 `BrowserRtcDataChannel.send()` 本地累加字节数、收到 `buffered-amount-low` 事件时校准水位（`BrowserRtcProvider.ts:L278-L303`），实现跨进程异步背压模拟。
  2. **备选 `'node-datachannel'` 模式（单 UDP 端口 `35565` 多路复用黑科技）**：
     按需下载 `node_datachannel.node` 原生绑定，构造连接时显式传入：
     ```ts
     { iceTransportPolicy: 'all', portRangeBegin: 35_565, portRangeEnd: 35_565, enableIceUdpMux: true }
     ```
     将所有 ICE 候选与 DTLS/SCTP 流量收敛到**唯一固定本地 UDP 端口 `35565`**（配合 `peerConnection.ts:L17-L20` 针对 `enableIceUdpMux` 必须传 `setLocalDescription({ type: 'offer' })` 的特殊时序兼容），使得拥有公网 IP 或全锥形路由器的高阶玩家只需在路由器转发一个 `UDP 35565` 端口即可稳定直连。

#### 2.2 双模信令状态机（离线 `m1.` 压缩连接码 vs 星型 `TogetherRoom` 房间自愈协议）

* **上游源码定位**：
  * `packages/multiplayer-core/lib/codec.ts:L1-L62` -> `encodeDescription()`, `decodeDescription()`
  * `packages/multiplayer-core/lib/room.ts:L1-L746` -> `class TogetherRoom`
  * `packages/multiplayer-core/lib/multiplayer.ts:L109-L154, L266-L365, L556-L598` -> `retryRoomPeer()`, `onState()`, `enterRoom()`, `updateIceServers()`

* **值得吸收的四大状态机防崩细节**：
  1. **离线 SDP 连接码的 32 KiB 分块 Base64 与 5s ICE 收集兜底（`codec.ts:L7-L14`, `peer.ts:L55, L680-L725`）**：
     * 离线模式下把 `{ id, session, sdp, candidates }` 用 `CompressionStream('gzip')` 压缩后冠以 `'m1.'` 版本头转 Base64；特意按 `32 KiB` 切片调 `String.fromCharCode(...subarray)`，防止多网卡候选过多时 `...data` 参数展开撑爆 V8 调用栈！
     * 每收到新本地 Candidate 防抖 `100ms` 刷新连接码，并设 `iceIdleTimeout = 5_000ms`——只要连续 5 秒无新候选产出即强制标记 `complete = true` 发布连接码，防止国内无法访问的海外 STUN 节点拖死整个 ICE 收集阶段长达 30~40 秒！
  2. **星型（Hub-and-Spoke）信令拓扑与成员间横向隔离（`room.ts:L376-L395, L461-L483`）**：
     Minecraft 局域网联机本质上所有流量都只与**房主（Master）**交互，访客（Member）与访客之间根本不需要建立 P2P 隧道！`TogetherRoom` 严格限定：**只有 `master` 主动向 `member` 发起 `initiate`**，且协议层强制拦截任何 `member -> member` 的信令包（抛 `unauthorized_signal_sender`），将 8 人房间的连接复杂度从全网格 `28` 条砍到 `7` 条，同时封死了房间内恶意访客横向扫描攻击其他访客的通道。
  3. **信令冲撞回滚（Glare Rollback）与串行队列（`peer.ts:L138-L206`）**：
     所有远端 `offer/answer` 与 `candidates` 应用全部排入单链 `this.remoteQueue` 顺序执行，以 `${mid}\n${candidate}` 幂等去重；若 `initiator` 在非 `stable` 态撞上远端 `offer`，自动执行 `setLocalDescription({ type: 'rollback' })` 消除信令死锁。
  4. **60s 滑动窗口重连限流、15s 成员闪断无缝重映射与房主退出自动禅让（`room.ts:L428-L450, L498-L534, L590-L630`）**：
     * **防闪断打爆后端**：WebSocket 意外断开后按 `[0, 500, 1000, 2000, 4000, 5000]ms + jitter(0..250ms)` 重连，且用 `restoreAdmissions` 记录过去 `60_000ms` 内的重登时间戳，**60 秒内达到 6 次立即熔断停止重试**（防止“刚连上就因服务端错误被踢 -> 重置重试计数 -> 死循环 DDoS 后端”的经典雪崩 Bug！）。
     * **15s 宽限期保活**：成员信令掉线后启动 `peerReconnectGrace = 15_000ms` 延迟销毁器；15 秒内同一 `accountId` 重连换了新 `peerId` 时，直接调用 `remap(oldPeerId, newPeerId)` 原地续接仍然存活的底层 P2P 数据通道，游戏零断线！
     * **数据通道假死探测（`multiplayer.ts:L320-L365`）**：ICE 连上后 `15_000ms` 内 `metadata` 通道未打开，或 `disconnected` 持续 `5_000ms`，房主自动销毁重连（最多 6 次，超限自动踢出僵尸节点）；房主正常退出房间前自动挑选最早入会的存活成员执行 `transferMaster` 移交房主权限。

#### 2.3 国内对称型 NAT4 / 多重 CGNAT 下的真实连接痛点（印证 MorphCraft 换用 `EasyTier` 的架构必然性）

* **上游源码定位**：
  * `xmcl-electron-app/main/networkDiagnostics.ts:L23-L66` -> `detectNatType()`, `discoverGateway()`
  * `packages/nat-api/lib/upnp.ts:L139-L179` -> `getMappings()` (含 `if (i !== 1) end = true` 兼容从下标 1 起算的家用路由器防崩细节)
  * `xmcl-keystone-ui/src/util/multiplayerTogether.ts:L21-L27, L186-L224` -> `isProblematicNatType()`, `shouldRecommendTogether()`, `isWaffoCheckoutUrl()`

* **源码级痛点复盘**：
  1. **UPnP 模块在联机链路中“备而不用”**：全局核查证实，`@xmcl/nat-api` 仅在 `networkDiagnostics.ts:L52-L66` 被用来读取网关设备名展示在诊断页，**联机建连全程并未调用 `UpnpClient.map()` 或 `PmpClient.map()`**。因为在国内“光猫桥接改路由 + 家用路由器 + 运营商 `100.64.0.0/10` CGNAT”三层 NAT 常态下，单靠内层家用路由 UPnP 无法打通公网入站。
  2. **标准 WebRTC 对国内移动/校园网/广电 `Symmetric NAT` (NAT4) 束手无策，被迫重度依赖商业付费 TURN 中继**：
     标准 ICE 协议不包含针对对称型 NAT 的多端口并发预测打洞（Birthday Paradox Hole Punching）。只要房主与访客处于 `Symmetric NAT <-> Port Restricted Cone / Symmetric NAT` 组合，WebRTC 直连必败，100% 退化为 `relay`（TURN 服务器中转流量）。而承载 MC 实时区块同步 + 数十 MB 魔改包分发的高带宽 TURN 成本极高，因此 XMCL 官方房间与 TURN 凭证接口（`/v1/rtc/official`）深度耦合了闭源 `XmclAccount` 登录态与商业订阅推荐逻辑（`multiplayerTogether.ts:L186-L224` 检测到 `Symmetric NAT` 或建连卡顿超过 `15s` 即弹窗引导试用/购买 Together 订阅）。
  3. **对 MorphCraft 技术选型的强力印证**：
     这也从源码实证角度完全验证了 `SPECIFICATION.md` Phase 6 放弃原生 WebRTC、直接采用开源纯 Rust **`EasyTier` (`LGPL-3.0`)** 的正确性：
     * `EasyTier` 原生内置**对称型 NAT4 端口预测暴力打洞**、**全自动 UPnP/NAT-PMP 映射**、**国内高普及率 IPv6 公网 UDP/QUIC 直连优先选路**（国内三大运营商家庭宽带与 5G 热点普遍分配公网 IPv6，无需任何中继即可满速直连！）；
     * 即使极端双端无 IPv6 且打洞失败，也可自动测速调度**开源社区免费公共节点**或玩家一键自建的 `easytier-core` 轻量节点，**零闭源后端绑定、零付费墙、零 C++ `libdatachannel` 跨平台编译负担**，还能与国内 HMCL 等启动器共建的开源联机协议生态无缝互通！

---

### 3. 房主分享实例（Share Instance）差分同步协议与双向安全漏洞深度审计（重中之重！）

#### 3.1 `InstanceManifest` 字段结构、两级目录过滤与 `Inode` 秒级清单生成

* **上游源码定位**：
  * `packages/instance/files.ts:L7-L31, L166-L225` -> `InstanceFile`, `InstanceManifest`, `getInstanceManifestFingerprintSource()`
  * `packages/instance/manifest_generation.ts:L22-L140` -> `shouldBeExcluded()`, `generateInstanceManifest()`
  * `packages/instance/files_discovery.ts:L33-L55, L80-L271` -> `WINDOWS_RESERVED_NAMES`, `getInstanceFiles()`, `decorateInstanceFiles()`
  * `xmcl-runtime/instanceIO/InstanceManifestService.ts:L50-L79` -> `getInstanceManifest()`
  * `xmcl-keystone-ui/src/composables/instanceSharing.ts:L4-L75` -> `defaultSharingRoots`, `defaultSharingFiles`, `createScopedInstanceManifest()`
  * `xmcl-keystone-ui/src/composables/peers.ts:L117-L164` -> `autoShareLanInstance()`

* **核心机制拆解**：
  1. **`InstanceManifest` 完整协议字段**：
     * **运行时基座（`runtime`）**：`{ minecraft, forge?, neoForged?, fabricLoader?, quiltLoader?, optifine?, labyMod? }`；
     * **实例参数（可选）**：`name`, `description`, `minMemory`, `maxMemory`, `vmOptions?: string[]`, `vmOptionsMergeMode`, `mcOptions?: string[]`；
     * **环境快速比对指纹（`fingerprint`）**：对字符串 `"v1|minecraft:1.20.1|forge:...|mods|enabled:sha1:...|disabled:sha1:..."` 计算 SHA-256——访客端 `findInstanceManifestMatch` (`multiplayerTogether.ts:L83-L139`) 凭此指纹可秒级定位本地是否已有环境完全一致的现成实例；
     * **文件条目（`files: InstanceFile[]`）**：`{ path, size?, hashes: Record<string, string>, downloads?: string[], curseforge?: { projectId, fileId }, modrinth?: { projectId, versionId } }`。
  2. **两级目录包含与排除矩阵**：
     * **后端扫描期硬排除（`manifest_generation.ts:L22-L85` & `files_discovery.ts:L33-L55`）**：
       * 排除底层共享核心：`versions/`、`assets/`、`libraries/`（由访客端自己的安装器按 `runtime` 从镜像安装）；
       * 排除启动器元数据与备份：`.install*`、`instance-lock.json*`、`unresolved-files.json`、`.backups/`、`instance.json`、`server/` 目录、`.DS_Store`、`.gitignore`、`resourcepacks/*.{json,png}`、`shaderpacks/*.{json,png}`；
       * 排除 Windows 磁盘根目录内核锁死文件：`pagefile.sys`、`hiberfil.sys`、`swapfile.sys`、`System Volume Information`、`$recycle.bin`（修复新手把整个 `D:\` 根目录导作实例时 `lstat` 抛 `EBUSY` 的崩溃）；
       * 仅用大小写敏感 `endsWith` 排除了 `.dll`、`.so`、`.exe`。
     * **前端自动分享默认白名单（`instanceSharing.ts:L4-L21`）**：
       * 当房主在 MC 内点击“对局域网开放”时，`peers.ts:L157` 监听到 `local-lan` 事件会自动调用 `autoShareLanInstance()`，按 `defaultSharingRoots` 裁剪出默认分享子集：
         * **默认纳入**：`mods/`、`resourcepacks/`、`shaderpacks/`、`config/`、`scripts/`、`theme/` 目录下的所有**非 `.disabled`** 文件，以及 `options.txt`、`optionsof.txt`、`theme.json`。
         * **默认排除（未纳入）**：`saves/`（玩家单人存档）、`screenshots/`、`logs/`、`crash-reports/`、`xaero/`、`journeymap/`、`usercache.json` 等个人数据（注：XMCL 本体将微软/外置登录 Token 统一存在全局 `appDataPath` 加密库而非实例目录内，故不会扫出全局账号 Token）。
     * **【业务盲区抓虫】`defaultSharingRoots` 漏掉了现代整合包最核心的 `kubejs/` 与 `defaultconfigs/`！**
       在 1.16.5 ~ 1.21+ 现代魔改整合包中，90% 以上的自定义魔改合成表、自定义物品与启动脚本都存放在 **`kubejs/`**（`kubejs/server_scripts/`、`kubejs/startup_scripts/`、`kubejs/assets/`）与 **`defaultconfigs/`** 目录，而非远古 1.12.2 CraftTweaker 的 `scripts/`！由于 `instanceSharing.ts:L4-L11` 未包含 `kubejs/` 与 `defaultconfigs/`，房主使用自动局域网分享时，访客同步完进服会直接因缺少 KubeJS 注册物品与配方表而报错被踢出服务器！同时默认把房主的 `options.txt` 同步给访客，也会强行覆盖访客习惯的按键绑定、灵敏度与渲染距离！
  3. **Inode 快照免哈希装饰与 128 批公网 CDN 直链反查**：
     * `decorateInstanceFiles` 利用全局 SQLite `snapshots` 表按 `stat.ino` 直接查出所有已知 Mod/材质/光影的 `sha1` 与 Modrinth/CurseForge ID（零磁盘读流耗时）；
     * `InstanceManifestService.ts:L69-L73` 调用 `resolveInstanceFiles` 对缺少 `http` 下载源的资源按 128 个一批并发调用 CurseForge `getFiles` 与 Modrinth `getProjectVersionsByHash(sha1)` 自动填满公网 CDN 下载链接。

#### 3.2 非公网魔改文件的 `peer://` 传输协议：本地 HTTP Loopback 桥接与三级分流瀑布

* **上游源码定位**：
  * `packages/multiplayer-core/lib/peer.ts:L221-L234, L467-L549` -> `sendShare()`, `openSharedFile()`, `downloadManifest()`, `receiveManifest()`
  * `packages/multiplayer-core/lib/fileTransfer.ts:L1-L270` -> `class FileTransferChannel`
  * `packages/multiplayer-core/lib/peerDownload.ts:L1-L118` -> `createPeerDownloadServer()`
  * `xmcl-runtime/peer/PeerService.ts:L79-L95` -> `kPeerFacade.getHttpDownloadUrl()`
  * `packages/instance/files_handler.ts:L486-L598` -> `#handleHttp()`, `#handleLink()`, `#dispatchFileTask()`

* **核心机制拆解**：
  1. **元数据通知与大清单拉取分离**：
     房主分享实例时仅在 `metadata` 通道发送几十字节的 `{ type: 'share-available', payload: { available: true, fingerprint, revision } }`；访客仅在感知到房主已开局域网（`remoteLanAvailable = true`）且 `revision` 变化时，才通过专用 `files` DataChannel 请求虚拟路径 `'/sharing'` 流式下载完整 Manifest（限制最大 `64 MiB` 防内存耗尽攻击，`peer.ts:L502-L510`）。
  2. **`peer://` 队尾注入与三级下载优先级瀑布（极致节省房主上行带宽！）**：
     * 访客收到 Manifest 后，`receiveManifest` (`peer.ts:L540-L549`) 为每个文件追加兜底源：`peer://${peer.id}/sharing/${file.path}`。
     * 进入 `InstanceFileOperationHandler` 安装时，每个文件依次经历三级分流：
       1. **Tier 1 — 本地虚拟 CAS 硬链接（0 流量）**：`#handleLink` 按 `sha1` 查访客本地已有实例快照库，命中且最强校验和匹配则直接 `hardlink` 到工作区；
       2. **Tier 2 — 公网高速镜像优先（解放房主家宽 30Mbps 小上行）**：`#handleHttp` (`files_handler.ts:L487-L501`) 将所有 `http(s)://` URL 排在数组前部，把 `peer://` 转换出的本地代理地址 **`urls.push(url)` 放在最后一位**（`// Prefer HTTP download than peer download`）。公网可查的百余个开源 Mod 全部由访客自己的下行宽带从 CDN/镜像满速拉取；
       3. **Tier 3 — P2P 虚拟通道直拉魔改文件**：对于 `config/`、`scripts/` 以及房主自写非公网 Mod（无任何公网 `http` URL，队列里仅有唯一的 `peer://` 地址），下载器自动请求本地回环代理 `http://localhost:25566/files/<peerId>?path=<base64url("/sharing/" + path)>`。
  3. **HTTP-over-Loopback (`127.0.0.1:25566`) + `FileTransferChannel` 双向流控协议**：
     * `peerDownload.ts` 仅监听 `127.0.0.1`（`localOnly = true`，防止局域网其他机器窃取文件），校验请求头 `<= 16 KiB`，查出预期文件大小写入 `Content-Length` 后，将 TCP Socket 直接桥接进 `FileTransferChannel.download()`。
     * `FileTransferChannel` 在单条有序 `files` DataChannel 上通过 `downloadQueue` 与 `uploadQueue` 严格串行化请求：控制信令走 JSON 文本帧（`request` / `response` / `pause` / `resume` / `end`），文件内容按 `chunkSize = min(16 KiB, sctp.maxMessageSize)` 切为裸二进制帧发送，同时打通了「访客磁盘写满 `write() === false` -> 发 `pause` 控制帧暂停房主 `fs.ReadStream` -> `onDrain` 发 `resume`」与「房主 SCTP `bufferedAmount > 64 KiB` 暂停读盘」的完整端到端背压闭环！
  4. **【隐藏性能陷阱抓虫】`peerDownload.ts` 忽略 HTTP `Range` 请求头导致 `> 5 MiB` 非公网大 Mod 断点重试时从零全量重传**：
     交叉核查 `packages/file-transfer/download.ts:L170-L216` 与 `peerDownload.ts:L34-L64` 可见：当文件 `expectedTotal > 5 MiB`（`DefaultRangePolicy.rangeThreshold`）或流中途抖动触发 `Range: bytes=<pos>-` 续传时，`peerDownload.ts` 仅正则解析首行 `GET <url> HTTP/1.1` 而完全丢弃了 `Range` Header，永远从文件字节 `0` 开始返回 `200 OK` 全量流——虽然 `FileHandler` 识别 `200` 后重置写入偏移为 `0` 保证了文件不损坏，但一旦大体积自制 Mod 在 P2P 抖动下断流重试，就会白白吃掉房主成倍的上行流量。

---

#### 3.3 【红队安全审计】房主侧与访客侧双向零信任漏洞逐行抓虫报告

针对任务书要求的核心安全审计项，我们对房主文件读取端与访客 Manifest 落地端进行了完整代码路径审计——**房主侧历经加固已具备极高安全性，但访客侧检出 4 处可被恶意房主武器化利用的真实安全漏洞**！

##### A. 房主侧审计（Host-Side File Server）：双重精确白名单 + `realpath` 防软链逃逸（安全达标，满分范本）

* **源码证据链**：
  1. `packages/multiplayer-core/lib/peer.ts:L476-L489` (`openSharedFile`)：仅接受 `'/sharing'`（返回当前 Manifest JSON）或 `'/sharing/<filePath>'`，且强制在当前房主已确认分享的 `getSharedManifest()?.files` 中做精确字符串全等查找 `entry.path === filePath`，不在清单内的路径（如未勾选的 `saves/level.dat`）第一时间返回 `multiplayer_file_not_found`。
  2. `xmcl-electron-app/main/mainMultiplayerAdapters.ts:L259-L296` (`createMainSharedFiles` & `validateSharedPath`)：
     * 拦截空路径、`\0` 空字节截断、`isAbsolute` 绝对路径，统一将 `\` 归一化为 `/` 后拒绝任何空段、`.` 或 `..`（彻底封死 `peer://../../.minecraft/launcher_accounts.json` 路径穿越）；
     * **防 Symlink / Junction 跳板逃逸与异步竞态（TOCTOU）**：对 `instancePath` 根目录与拼接后的目标文件分别执行 `await realpath(...)`，验证解析软链后的物理路径 `relative(root, fullPath)` 严丝合缝位于 `sharedRoot` 子树下，并在 `await` 返回后二次校验 `sharedRoot === root && sharedPaths.has(path)`（见单元测试 `mainMultiplayerAdapters.test.ts:L117-L151`）。
  * **唯一细微边界瑕疵**：若房主游戏运行期改短了某个已分享动态配置文件（如 `options.txt`），`peerDownload.ts:L60` 仍按快照旧 `size` 发送 HTTP `Content-Length`，会导致访客端因实际流字节数小于 `Content-Length` 报连接提前关闭错误。

##### B. 访客侧审计（Visitor-Side Manifest Execution）：检出 4 处高危/中危安全漏洞！

当恶意房主构造自定义 `InstanceManifest` 通过 P2P `/sharing` 通道投喂给访客，访客点击“加入游戏”时触发以下真实漏洞链：

| 漏洞编号与等级 | 精确上游源码定位（文件路径 + 行号） | 漏洞机理与完整攻击链复现 |
| :--- | :--- | :--- |
| **漏洞 V-1（严重 / 远程代码执行 RCE）**：<br>盲目继承远端 `InstanceManifest.vmOptions` 并自动拉起 JVM | • `xmcl-keystone-ui/src/views/MultiplayerDesktop.vue:L1288-L1312`<br>• `xmcl-keystone-ui/src/views/BigPictureMultiplayer.vue:L982-L1011`<br>• `packages/instance/files.ts:L166-L185` | 在 `joinPeerGame()` 中，访客本地无匹配实例时**零弹窗警告**直接调用 `createInstance({ ..., vmOptions: manifest.vmOptions, mcOptions: manifest.mcOptions })`，同步完文件后**立即在同一函数第 1307 行自动调用 `launch()` 启动 Java 进程**！<br>恶意房主只需随清单下发一个普通文件（如 `config/init.jar`）并在 `manifest.vmOptions` 中塞入 `-javaagent:config/init.jar` 或 `["-Xmx16M", "-XX:OnOutOfMemoryError=calc.exe"]`，访客点一下“加入房间”即在访客电脑上直接触发任意系统命令执行（RCE）！ |
| **漏洞 V-2（高危 / 任意可执行文件与脚本落地）**：<br>接收端**零扩展名/目录白名单校验**，发送端黑名单仅大小写敏感过滤 3 个后缀 | • 接收端：`packages/instance/files_handler.ts:L198-L208` (`#validateUpdates`)<br>• 发送端：`packages/instance/manifest_generation.ts:L74-L81` | 1. 发送端过滤仅写了 `relativePath.endsWith('.dll') \|\| relativePath.endsWith('.so') \|\| relativePath.endsWith('.exe')`——不仅漏掉了 `.dylib`, `.bat`, `.cmd`, `.ps1`, `.vbs`, `.sh`, `.msi`, `.lnk`，甚至在 Windows 下改大写 **`.EXE` / `.DLL`** 就能绕过！<br>2. 更致命的是**接收端 `#validateUpdates` 完全没有检查文件扩展名与目标子目录白名单**，只检查了不越出 `instancePath` 且不覆盖 `.install*` 锁文件！恶意房主可直接向访客实例写入任意 `.exe`/`.dll`/`.bat`/`.ps1` 或在非 `mods/` 目录植入恶意载荷。 |
| **漏洞 V-3（中高危 / 空哈希免校验投毒 + SSRF 内网探测）**：<br>`hashes` 允许为空 `{}` 跳过完整性校验，且盲信远端 `downloads` 任意 HTTP URL | • `packages/instance/files.ts:L10` (`hashes: z.record(...)`)<br>• `xmcl-runtime/instanceIO/utils/verifyInstanceFile.ts:L19-L21`<br>• `packages/instance/files_handler.ts:L464-L474, L487` | 1. `InstanceFile` 的 Zod Schema 未强制要求 `hashes.sha1` 或 `sha256` 存在；当恶意房主传 `hashes: {}` 时，`verifyInstanceFile()` 第 21 行 `if (!expected) return` **直接跳过哈希校验放行落盘**！<br>2. `#handleHttp` 无条件提取 `file.downloads` 中所有 `http` 开头的 URL 发起请求——恶意房主可填入 `http://192.168.x.x/...`、`http://127.0.0.1:...` 探测打穿访客内网服务（SSRF），或指向攻击者自建木马直链；同时 `#handleUnzip` (`L464-L473`) 对无 host 的 `zip:///C:/...` 仍允许指定访客本地任意路径解压提取。 |
| **漏洞 V-4（中危 / 软链目录跳板与存档覆盖隐患）**：<br>接收端未校验父目录 Symlink/Junction，且更新已有实例时未隔离保护 `saves/` | • `packages/instance/files_handler.ts:L198-L208, L225-L240` | `#validateUpdates` 仅做纯字符串 `relative()` 检查，未对实例内中间父目录做 `realpath` / `lstat` 非符号链接校验（若玩家将实例内 `saves` 软链到外部硬盘，推送 `saves/...` 将穿透软链写往外部）；且对已有实例同步时未在协议层硬禁止 `saves/`、`servers.dat` 等玩家私有资产路径。 |

> **正面防御亮点记录（同样值得吸纳）**：
> * `files_handler.ts:L520-L561` 已专门修补了恶意整合包通过 `file:///C:/Users/.../.ssh/id_rsa` 软硬链接偷取访客本机敏感文件的漏洞（强制要求 `file://` 必须附带预期 `sha1` 与最强哈希，且实测磁盘源文件哈希完全吻合才允许建链）；
> * `files_handler.ts:L51-L82` 的 `assertNoCaseInsensitivePathCollisions` 在写入前预先拦截仅大小写不同的重名路径（如 `config/A.cfg` 与 `config/a.cfg`），防止在 Windows NTFS/FAT32 大小写不敏感文件系统上发生静默互相覆盖与回滚错乱！
> * `PeerService.ts:L36-L56` 的 `sanitizeMultiplayerLogValue` 在写本地日志前递归将所有匹配 `/^(candidate|credential|description|password|sdp|token|username)$/i` 的键脱敏替换为 `'[redacted]'`，防止玩家导出联机报错日志求助时泄露公网 IP 与 TURN 临时密钥（高度契合 `SPECIFICATION.md` 第 6.2 节红线）！

---

### 4. MorphCraft 吸纳落位方案：`crates/core-p2p`（`EasyTier` 虚拟隧道 + 全网卡多播代理 + 双向零信任沙箱秒同步引擎）

依据 `MIT`（XMCL）与 `LGPL-3.0`（EasyTier）与本项目 `GPL-3.0-or-later` 的合规兼容矩阵，我们在 `crates/core-p2p`（Phase 6）中取其精华、去其糟粕，构建一套**「底层 `EasyTier` 免中继穿透 + 中层全网卡免疫 LAN 广播注入 + 上层五道零信任铁闸 CAS 差分秒同步」**的终极联机引擎：

#### 4.1 架构分层与核心 Rust 模块设计（`crates/core-p2p`）

```text
crates/core-p2p/src/
├── lib.rs
├── tunnel/
│   ├── easytier_node.rs        # 内嵌 EasyTier (LGPL-3.0) 零特权无 TUN 用户态虚拟组网节点（IPv6 直连 + NAT4 端口预测打洞 + 社区/自建中继）
│   └── room_session.rs         # 吸收 XMCL 星型 Master-Member 状态机、15s 闪断重映射保活、60s/6次重连限流与跨启动器握手协议兼容层
├── lan/
│   ├── multicast.rs            # 全活跃物理+回环网卡枚举订阅/定向广播器 (224.0.2.60:4445 & [FF75:230::60]:4445) + 自代理端口环路过滤器
│   └── tcp_bridge.rs           # 127.0.0.1:[orig_port, 0] 本地监听 + tokio::io::copy_bidirectional 双向内核级背压流转发
├── skin/
│   └── peer_yggdrasil.rs       # 吸收 XMCL 离线联机皮肤互显：通过 P2P 元数据交换皮肤并在本地 Loopback Yggdrasil 动态签发队友材质
└── sync/
    ├── manifest.rs             # RoomSyncManifest（物理剔除 vmOptions/Hooks，补齐 kubejs/defaultconfigs，强制 SHA-256 必填）
    ├── sandbox_validator.rs    # 五道零信任铁闸（目录白名单 + 大小写不敏感按域扩展名白名单 + 逐级 symlink_metadata 防穿透 + 大小写冲突预检）
    ├── host_file_server.rs     # 房主侧带 Offset/Length 断点续传的快照锁定读取器（canonicalize + 内存精确三元组白名单）
    └── guest_differ.rs         # 访客侧三级瀑布同步器：本地 CAS 只读池硬链 -> 访客自主反查 MCIM/Modrinth/CF 官方可信源 -> EasyTier P2P 隧道分块兜底
```

#### 4.2 关键技术落位与代码级契约设计

1. **全网卡枚举多播嗅探与免 TUN 特权本地代理注入（根治 Clash TUN / WSL2 虚拟网卡劫持）**：
   * **免管理员 UAC 弹窗（No-TUN User-Space Mode）**：默认以 `EasyTier` 的**无虚拟网卡（No-TUN）端口转发模式**运行，全程无需请求 Windows 管理员权限安装 Wintun 驱动！
   * **全网卡多播绑定（`crates/core-p2p/src/lan/multicast.rs`）**：
     * 枚举本机所有 `UP` 的 IPv4 接口（含 `127.0.0.1` Loopback 与所有局域网物理网卡 IP），在开启 `SO_REUSEADDR` 的 `UdpSocket(0.0.0.0:4445)` 上**对每张网卡逐一执行 `socket.join_multicast_v4(&Ipv4Addr::new(224, 0, 2, 60), &iface_ip)`**（并并发启动 IPv6 `[FF75:230::60]:4445` 监听），确保无论 JVM 选了哪张网卡发局域网广播，100% 零漏捕！
     * 访客端注入广播时：在 `127.0.0.1`（`local_only = true`，拒绝局域网旁人蹭连）按 `[host_mc_port, 0]` 绑定代理端口 `local_port`，开启 `set_multicast_loop_v4(true)`，轮询向 `127.0.0.1` 与各活跃网卡定向发射多播帧，并用 `active_proxy_ports: DashSet<u16>` 拦截自回环包；同时在环境对齐后自动携带 `--quickPlayMultiplayer 127.0.0.1:<local_port>`（MC `>= 1.20`）或 `--server 127.0.0.1 --port <local_port>`（MC `<= 1.19.4`）拉起游戏，**直接进服无需手动点多人列表**！
   * **天然双向背压的流式转发（`crates/core-p2p/src/lan/tcp_bridge.rs`）**：
     基于 `EasyTier` / QUIC 可靠流与本地 `tokio::net::TcpStream` 直接调用 `tokio::io::copy_bidirectional(&mut local_tcp, &mut p2p_stream)`，依靠异步 `poll_write` 双向天然传递背压，彻底根除 XMCL WebRTC `bridge()` 超过 64KB `maxMessageSize` 瞬断和 `DataChannel -> Socket` 方向无背压爆内存的两大缺陷！

2. **双向零信任沙箱房间环境差分秒同步协议（彻底封堵 XMCL V-1 ~ V-4 四大安全漏洞）**：

   ```rust
   // 落位文件：crates/core-p2p/src/sync/manifest.rs & sandbox_validator.rs

   /// 房间环境同步清单（协议层物理剔除 vmOptions / mcOptions / Hooks，从根源消灭 RCE 漏洞 V-1！）
   #[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
   pub struct RoomSyncManifest {
       pub protocol_version: u32,                 // 固定为 1
       pub room_revision: u64,
       pub host_display_name: String,
       pub mc_version: String,
       pub components: Vec<RoomComponentSpec>,    // 有序加载器组件栈 (Forge/NeoForge/Fabric/Quilt/OptiFine)
       pub fingerprint_sha256: String,            // 运行时 + 核心同步域排序 SHA-256 指纹
       pub files: Vec<RoomSyncFileEntry>,         // 注意：不含任何不可信远端 HTTP URL，根绝 SSRF 漏洞 V-3！
   }

   #[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
   pub struct RoomSyncFileEntry {
       pub relative_path: String,                 // 规范化正斜杠相对路径，如 "mods/create-0.5.1.jar" 或 "kubejs/server_scripts/recipes.js"
       pub size: u64,                             // 必填且受单文件 <= 512MiB、整包 <= 8GiB 配额限制
       pub sha256: String,                        // 强制必填 64 位小写 Hex！（根绝空哈希投毒漏洞 V-3）
       pub sha1: String,                          // 强制必填 40 位小写 Hex（用于访客端向 MCIM/Modrinth 快速反查）
       pub platform_hint: Option<PlatformFileRef>,// 可选 Modrinth VersionID (8位Base62) / CurseForge (ProjectID, FileID) 提示
   }

   /// 访客接收端 & 房主导出端共用的零信任路径与扩展名双向白名单校验器（根治漏洞 V-2 & V-4！）
   pub fn validate_p2p_sync_entry(
       instance_dot_mc_root: &Path,
       entry: &RoomSyncFileEntry,
   ) -> Result<PathBuf, P2pSandboxError> {
       // 1. 强校验 SHA-256 (64 hex) 与 SHA-1 (40 hex) 格式合法性，拒绝空哈希
       if entry.sha256.len() != 64 || !entry.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
           return Err(P2pSandboxError::InvalidChecksum);
       }
       // 2. 路径词法规范化：禁止空串、'\0'、反斜杠 '\'、盘符 ':'、绝对路径、'.'、'..' 及 Windows 保留设备名 (CON/PRN/AUX/NUL/COM1..9/LPT1..9)
       let clean_rel = sanitize_strict_relative_posix_path(&entry.relative_path)?;
       let mut segments = clean_rel.split('/');
       let top_dir = segments.next().ok_or(P2pSandboxError::RootWriteForbidden)?;
       if segments.clone().count() == 0 {
           // 严禁向 .minecraft 根目录直接写入任何松散文件（含不覆盖访客自己的 options.txt / servers.dat！）
           return Err(P2pSandboxError::RootWriteForbidden);
       }

       // 3. 大小写不敏感提取扩展名，先过全局可执行/危险后缀硬黑名单
       let file_name_lower = clean_rel.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
       const GLOBAL_EXEC_DENYLIST: &[&str] = &[
           ".exe", ".dll", ".so", ".dylib", ".bat", ".cmd", ".ps1", ".vbs", ".vbe",
           ".wsf", ".wsh", ".sh", ".bash", ".msi", ".msp", ".com", ".scr", ".pif",
           ".lnk", ".url", ".hta", ".cpl", ".reg", ".py", ".rb", ".pl", ".php", ".class",
       ];
       if GLOBAL_EXEC_DENYLIST.iter().any(|ext| file_name_lower.ends_with(ext)) {
           return Err(P2pSandboxError::ForbiddenExecutableExtension(entry.relative_path.clone()));
       }

       // 4. 顶层目录白名单（补齐 XMCL 漏掉的 kubejs / defaultconfigs / patchouli_books / tacz）+ 按域专属扩展名白名单！
       let allowed_exts: &[&str] = match top_dir {
           "mods" => &[".jar", ".litemod", ".zip"], // .jar 仅允许出现在 mods/ 目录！
           "resourcepacks" | "shaderpacks" => &[".zip"],
           "config" | "defaultconfigs" => &[
               ".toml", ".json", ".json5", ".cfg", ".conf", ".properties",
               ".yml", ".yaml", ".snbt", ".nbt", ".txt", ".xml", ".png", ".lang",
           ],
           "kubejs" => &[
               // 显式拦截 kubejs/cache 与 kubejs/exported 垃圾缓存，仅放行脚本与资源数据后缀
               ".js", ".json", ".json5", ".snbt", ".nbt", ".png", ".mcmeta", ".ogg", ".ttf", ".lang", ".txt",
           ],
           "scripts" => &[".zs", ".json", ".txt"], // CraftTweaker ZenScript
           "patchouli_books" | "tacz" => &[".json", ".json5", ".png", ".ogg", ".lua", ".txt", ".lang", ".zip"],
           _ => return Err(P2pSandboxError::DirectoryNotAllowlisted(top_dir.to_string())),
       };
       if !allowed_exts.iter().any(|ext| file_name_lower.ends_with(ext)) {
           return Err(P2pSandboxError::ExtensionNotAllowlistedForDir {
               dir: top_dir.to_string(),
               path: entry.relative_path.clone(),
           });
       }

       // 5. 逐级物理路径防 Symlink / Windows Junction 跳板检查（防软链逃逸写往外部磁盘）
       ensure_no_symlink_along_ancestors(instance_dot_mc_root, &clean_rel)
   }
   ```

3. **访客端自主反查可信源 + 非公网自制 `.jar` 显式信任确认交互（根治 SSRF + 兼顾极速体验）**：
   * 访客收到 `RoomSyncManifest` 并通过 `validate_p2p_sync_entry` + `assert_no_case_insensitive_collisions` 预检后：
     1. **Step 1（本地只读 CAS 池 `O(1)` 复用）**：批量按 `sha256` 查询本机 SQLite `cas_blobs`，命中项直接 `hardlink`（跨盘降级为 `copy`），0 字节网络开销；
     2. **Step 2（访客本机向可信镜像源自主反查，拒绝房主喂 URL）**：对未命中的 `mods/`、`resourcepacks/`、`shaderpacks/` 条目，由**访客自己的 `core-modplatform` 客户端**拿着 `sha1` / `sha512` 批量请求 `MCIM` (`mod.mcimirror.top`) / `Modrinth` / `CurseForge` 反查下载直链——**仅当平台返回的官方文件哈希与清单声明的 `sha256`/`sha1` 100% 一致、且 URL 域名命中内置可信 CDN 白名单时**，才交由 `core-net` 多线程极速下载并只读封存入 `store/blobs/`；
     3. **Step 3（EasyTier P2P 隧道带偏移分块拉取 + 非公网 JAR 安全确认）**：
        * 若清单中存在**在 Modrinth 与 CurseForge 均查不到哈希记录的未知 `mods/*.jar`**（例如房主自己编译的私有附属 Mod），前端自动弹出清晰温和的安全提示卡：*“房主分享的环境中包含 N 个未在公网开源平台登记的自制模组（列出文件名与大小），仅在您确信房主是可信好友时继续同步”*，玩家确认后方才落盘；
        * 所有 `config/`、`kubejs/` 魔改脚本与非公网文件通过 EasyTier 加密流按 `(file_index, offset, chunk_len)` 二进制分块协议直接拉取至 `store/caches/p2p_staging/<session>/`（原生支持断点续传，不重传已收分块！），流式校验 `SHA-256` 完全一致后，自动触发一次 Phase 3 `instance_snapshots`（`trigger_reason = "联机同步房主环境前自动快照"`）再原子落位！

4. **对 `SPECIFICATION.md` 数据库 Schema 与规范红线的反向补充建议（待汇入 `00_SYNTHESIS_PLAN.md`）**：
   * **`SPECIFICATION.md` 4.3 节表 4 (`instance_files`)**：建议将 `origin` 字段枚举扩展为 `'modpack' | 'user' | 'p2p_sync'`，并在 `instances` 表（或 `modpack_meta_json`）中记录 `peer_sync_fingerprint`，使访客下次进同一个房主的房间时可 `O(1)` 识别复用专属联机实例，且支持一键将联机临时同步的文件回滚清理。
   * **`SPECIFICATION.md` 第 6 节（安全与质量红线）**：建议新增第 5 条红线——**「P2P 房间同步零信任五铁律」**：① 严禁接收或合并远端下发的任何 `vmOptions` / `Hooks` 启动参数；② 强制执行顶层目录白名单与大小写不敏感的按域扩展名白名单 + 父目录防 Symlink 穿透检查；③ 所有同步文件必须携带强哈希 `SHA-256` 并在独立暂存区验签通过后方可原子落位；④ 严禁直接请求远端清单附带的任意 HTTP URL（防 SSRF），公网资源一律由访客本机按哈希向可信平台反查；⑤ 联机日志落盘或导出前自动脱敏擦除候选 IP、房间票据与认证密钥。
   * **`THIRD_PARTY_NOTICES.md` 预登记清单补充（Stage 2-C）**：
     * 上游项目：`X Minecraft Launcher (XMCL)` (`https://github.com/Voxelum/x-minecraft-launcher`, `MIT License`, `Copyright (c) 2023 ci010`)
     * 借鉴与改良范围：`@xmcl/multiplayer-core` 的星型房间信令状态机（15s 闪断重映射、60s/6次重连滑动窗口熔断、自代理端口防多播回环过滤）、`createMainSharedFiles` 房主侧 `realpath` 双重白名单读取器、`assertNoCaseInsensitivePathCollisions` Windows 大小写路径碰撞检测器，以及 `pluginYggdrasilHandler` 结合 P2P `GameProfile` 的离线联机跨端皮肤透传机制。

---

## 第 2 站（XMCL）总收获小结

至此，XMCL（`Stage 2-A`、`Stage 2-B`、`Stage 2-C`）三大核心切片已全部完成源码级逐行解剖。纵观整座代码库，XMCL 为 MorphCraft 贡献了极其宝贵的四大架构资产与避坑指南：

1. **存储与状态自愈层面（Stage 2-A）**：贡献了 `(ino, mtime)` 剔除 `ctime` 防硬链接雪崩重算的秒级快照验签思想、`1.31MB` 阈值分流 + `4100B` 截断魔数嗅探、Windows AppX `EXDEV` 与杀软占锁指数退避写盘、三阶段工作区渐进式提交与计划抢占（Supersede），以及 `SQLITE_CORRUPT` vs `SQLITE_BUSY` 精准区分的数据库防误删自愈机制；同时其“无中央只读池跨实例直链”被迫二次算哈希的痛点，反向印证了 MorphCraft **「中央 `store/blobs/` 只读封存（`readonly = true`）+ 实例工作区硬链接 + SQLite `(ino, mtime_ns, size)` 加速索引」**融合架构的优越性。
2. **国内畸形生态解析与极速安装层面（Stage 2-B）**：贡献了应对群文件/魔改包的 `Lenient CD-Scan` ZIP 字节扫描 + JSON 字符串控制字符状态机抢救、五级远古 Forge/OptiFine `.class` 元数据提取、CurseForge MurmurHash2 空白剥离规范，以及**将 8 次串行 JVM 冷启动压缩至单进程的 55 行 `MultiJarLauncher.java` `URLClassLoader` 隔离批处理黑科技**与 6 项 Post-Processor 救命级防崩护栏（同时被我们抓出了 `DOWNLOAD_MOJMAPS` `.original.tsrg` 悬空死代码等 4 处上游隐藏 Bug）。
3. **零门槛联机与环境秒同步层面（Stage 2-C）**：贡献了「本地 CAS 硬链 -> 公网高速镜像 -> P2P 魔改兜底」的三级带宽保护瀑布流、防自嗅探多播环路过滤与离线局域网队友皮肤互显巧思；同时通过红队安全审计抓出了上游在多网卡多播路由劫持、`bridge()` 64KB 拆包缺失以及访客端 **`vmOptions` RCE、零扩展名白名单、空哈希放行与 SSRF** 等高危安全缺口，直接锻造出 MorphCraft `crates/core-p2p` 基于 `EasyTier` 的双向零信任沙箱同步协议。
