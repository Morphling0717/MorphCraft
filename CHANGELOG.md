# 更新日志 / Changelog

---

## v0.1.0 (2027-01-01)

### 简体中文

首个正式版发布。

#### 正版登录与下载源
- **微软正版登录与 CurseForge 官方源开箱即用**：已完成 Mojang 官方白名单与 CurseForge 接口审核，下载正式版后可直接登录微软正版账号、直连或镜像搜索下载 CurseForge 资源，无需任何手动配置。

#### 原版风格界面重做
- **箱子管理页**：打开箱子即可按原版物品栏体验管理已安装模组、资源包、光影包、世界存档以及配置备份，文字提示全部改为直白易懂的常规用语。
- **附魔台下载页**：在书页列表中直接展示图标、中英文名称与简介，右侧翻页查看详情与版本兼容情况，支持直接安装或先加入待装栏批量安装。
- **下界传送门联机页**：支持点火创建房间或输入/粘贴口令加入好友房间，保留房间内成员延迟查看、聊天与一键同步房主模组配置。
- **物品栏账号页与原版选项页**：账号管理改为原版生存物品栏角色框风格（支持拖拽切换账号与拖入 `.png` 换肤）；全局与单版本设置页改为原版泥土背景选项样式；主界面按钮、底栏与左上角玩家皮肤正脸头像统一为原版配色与正版图标。
- **窗口缩放防遮挡**：重做大窗口与最大化时的 3D 角色站位计算，避免窗口放大后右侧角色被面板遮挡。

#### 打开速度与运行性能
- **点开即显、减少等待转圈**：启动器在后台空闲时提前准备好常用下载目录、模组图标、版本信息与本机 Java/内存状态，打开箱子、下载页、新建版本、设置页和联机页时直接呈现内容；当启动游戏或正在执行下载任务时，后台预加载自动暂停，不抢占电脑资源。
- **缩短游戏启动前等待**：已安装就绪的游戏版本会复用本地校验结果并提前续期临近过期的登录令牌，点击「启动游戏」更快拉起客户端。

#### 问题修复
- 修复部分 3px 细臂（Alex）皮肤在 Mojang 接口未返回模型字段或拖入本地 `.png` 换肤时被套在 4px 宽臂模型上的问题，现支持根据皮肤 PNG 贴图像素自动识别粗细臂，并支持所有类型账号手动切换粗细臂。
- 修复部分模组与光影包缺失图标的问题，并在国内网络环境下自动通过镜像补齐图标。
- 修复存档超过 4 个时部分世界存档图标不显示的问题。
- 修复局域网端口识别、剪贴板房间口令重复读取、自定义 JVM 垃圾回收参数冲突等细节问题。

### English

First official stable release of MorphCraft.

#### Accounts & Content Sources
- **Out-of-the-box Microsoft Sign-In & CurseForge Access**: Mojang AppID allowlist approval and CurseForge API integration are now active in official builds — sign in with your Microsoft account and browse Modrinth & CurseForge right away.

#### Classic Minecraft-Style UI Overhaul
- **Chest Content Manager**: Manage installed mods, resource packs, shaders, world saves, and config backups in an authentic chest-style layout with clear, plain-language labels.
- **Enchanting Table Browser**: Browse mods, modpacks, resource packs, and shaders with icons, titles, and summaries visible at a glance, plus a book-style detail pane and batch install queue.
- **Nether Portal Multiplayer**: Create or join EasyTier P2P virtual LAN rooms through a portal-themed screen with room code sharing, peer ping display, chat, and host mod/config sync.
- **Inventory Account Wardrobe & Vanilla Options**: Manage accounts and skins in a survival-inventory character box, configure global and per-version settings on a classic dirt-background options screen, and view your active skin's face avatar right on the top bar.
- **Responsive Character Framing**: Adjusted 3D character placement across window sizes and maximized viewports so UI panels never cover the character on the right.

#### Responsiveness & Performance
- **Instant Screen Transitions**: Frequently used catalogs, mod icons, instance files, and Java/memory checks are prepared quietly during idle time so opening the chest, browser, new-version screen, options, or multiplayer view shows content immediately without loading spinners. Background preloading pauses automatically while a game or download task is running.
- **Faster Game Launch**: Ready-to-play instances reuse verified local file checks and refresh expiring tokens ahead of time for quicker startup after clicking Play.

#### Bug Fixes
- Fixed 3px slim (Alex) skins rendering on 4px classic arms when Mojang/Yggdrasil omits model metadata or when dragging in a local `.png` skin; added pixel-level PNG UV model auto-detection and manual wide/slim toggling for all account types.
- Fixed missing icons on certain mods and shader packs, with automatic mirror fallback for users in Mainland China.
- Fixed world save icons not appearing beyond the first 4 saves.
- Fixed LAN server port detection, repeated clipboard polling on the multiplayer screen, and duplicate GC flags when custom JVM arguments already specify a collector.

---

## v0.1.0-beta.1 (2026-12-30)

### 简体中文

首个公开测试版（Pre-release）：
- 支持 3D 空岛主界面与角色皮肤/披风预览，首次打开自动完成约 0.5 MB 官方基础界面材质初始化。
- 支持原版 Minecraft 及 Fabric、Forge、NeoForge、Quilt、OptiFine、LiteLoader 与对应 Java 运行时自动安装。
- 支持 Modrinth 与 CurseForge 搜索、下载、更新（含 BMCLAPI / MCIM 镜像加速），以及 `.mrpack`、CurseForge、MultiMC / Prism、HMCL、MCBBS 整合包导入。
- 支持外置登录（LittleSkin / Yggdrasil）、离线账号、崩溃原因分析与 EasyTier 免公网联机。

### English

First public beta pre-release:
- Interactive 3D voxel island home screen with 360° player skin/cape preview and one-time ~0.5 MB official UI texture setup.
- Automatic installation for vanilla Minecraft, Fabric, Forge, NeoForge, Quilt, OptiFine, LiteLoader, and matching Java runtimes.
- Built-in Modrinth & CurseForge browser/updater (with BMCLAPI & MCIM mirror support) and `.mrpack`, CurseForge, MultiMC/Prism, HMCL, and MCBBS modpack import.
- Yggdrasil external sign-in, offline profiles, plain-language crash hints, and EasyTier P2P virtual LAN multiplayer.
