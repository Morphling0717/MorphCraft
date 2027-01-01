<div align="center">
  <img src="src-tauri/icons/128x128.png" width="72" height="72" alt="MorphCraft" />
  <h1>MorphCraft</h1>
  <p>免费开源的 Minecraft: Java Edition 跨平台启动器</p>
  <p>
    <a href="README.md">English</a> · <b>简体中文</b> · <a href="CHANGELOG.md">更新日志</a> · <a href="https://github.com/Morphling0717/MorphCraft/releases">下载</a>
  </p>
  <p>
    <a href="https://github.com/Morphling0717/MorphCraft/releases"><img src="https://img.shields.io/github/v/release/Morphling0717/MorphCraft?label=Release" alt="Release" /></a>
    <a href="https://github.com/Morphling0717/MorphCraft/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/Morphling0717/MorphCraft/ci.yml?branch=main&label=CI" alt="CI" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0--or--later-blue" alt="License" /></a>
  </p>
</div>

MorphCraft 是一款面向 **Minecraft: Java Edition** 的开源跨平台启动器，支持 Windows、macOS 与 Linux。界面参考 Minecraft 原版的箱子、附魔台、物品栏与选项风格设计，用来装游戏、搜模组、跑整合包和跟朋友联机都很顺手。

## 功能介绍

- **原版风格界面与 3D 皮肤预览**：主界面可直接拖拽旋转角色查看 3D 皮肤和披风；把本地 `.png` 皮肤图片拖进窗口即可更换外观，自动识别粗臂（Steve）与细臂（Alex）贴图。
- **多种登录方式**：
  - **微软正版登录**：直接登录拥有 Minecraft Java 版或 Xbox Game Pass 的微软账号；
  - **外置登录**：支持 LittleSkin、Blessing Skin 等 Yggdrasil 皮肤站（支持把皮肤站网页上的「拖拽到启动器」按钮直接拖进启动器窗口添加）；
  - **离线登录**：供本地单机测试使用，可切换粗细臂或自定义本地皮肤。
- **自动安装游戏、加载器与 Java**：支持下载各版本原版客户端，支持自动安装 Fabric、Forge、NeoForge、Quilt、OptiFine 与 LiteLoader；缺少对应版本的 Java（8 / 17 / 21）时会自动匹配并下载，不需要手动配置环境变量。
- **模组、资源包、光影与整合包下载**：
  - 内置 Modrinth 与 CurseForge 搜索和下载，带常见模组中文译名与 MC 百科跳转，安装时自动补齐前置模组，也支持把多个模组先放进待装栏一起安装；
  - 支持导入和更新 Modrinth（`.mrpack`）、CurseForge、MultiMC / Prism、HMCL、MCBBS 格式的整合包，更新整合包时自动保留你额外添加的模组和修改过的按键设置；
  - 国内网络环境支持切换 BMCLAPI 与 MCIM 镜像源加速下载。
- **多版本管理与报错排查**：
  - 不同游戏版本目录互相独立，可在箱子界面里直接启用、禁用或锁定模组，查看世界存档，备份与恢复配置；
  - 支持进入游戏时自动切换英文输入法，减少移动时误出候选框；
  - 游戏崩溃后直接给出常见报错原因和修复操作；需要发日志求助他人时，导出的诊断包会自动抹除登录令牌与电脑用户名。
- **好友异地联机**：内置基于 EasyTier 的免公网 IP 点对点联机，创建房间后把口令发给朋友就能进服，支持一键同步房主的模组与配置。

## 下载与使用

前往 **[GitHub Releases](https://github.com/Morphling0717/MorphCraft/releases)** 下载最新版本：

- **Windows 绿色便携版（推荐）**：下载 `MorphCraft_<版本>_x64-portable.zip`，**完整解压**到任意普通文件夹（例如 `D:\Games\MorphCraft`）后运行 `morphcraft.exe`，所有设置和下载缓存都会保存在同目录的 `launcher_data` 文件夹下。
  - 请不要在压缩软件窗口里直接双击运行，也尽量避开带感叹号 `!` 的文件夹路径或 OneDrive 等网盘自动同步目录，以免导致模组加载失败或存档损坏。
- **安装版与其他系统**：Windows 同时提供 `-setup.exe` 安装程序（x64 / ARM64）；macOS 提供 `.dmg`（Apple Silicon 与 Intel 通用）；Linux 提供 `.deb` 与 `.AppImage`。

## 关于微软登录与隐私安全

- **微软官方 OAuth 2.0 授权**：正版登录使用微软官方公共客户端 OAuth 2.0 设备代码（Device Code）流程（仅申请 `XboxLive.signin` 与 `offline_access` 权限）。你在自己常用的浏览器中打开微软官方页面完成登录，启动器不会要求输入、也不会接触你的微软账号密码。
- **正版资格校验**：在线启动前通过 Minecraft 官方接口校验账号是否拥有有效的 Minecraft: Java Edition 授权（含 PC Game Pass）。
- **令牌仅保存在本机**：刷新令牌与访问令牌仅加密存储在本机设备（系统凭据管理器或本地加密存储），不会上传到任何第三方服务器。
- **不分发原版游戏文件**：代码仓库与安装包均不包含任何 Minecraft 原版客户端或材质文件；首次打开启动器时，仅从官方源按需获取约 0.5 MB 基础界面图标缓存在本地。

## 从源码编译

### 环境要求

- [Rust](https://rustup.rs/) 1.88 及以上（stable 工具链，Edition 2024）
- [Node.js](https://nodejs.org/) 22 及以上与 [pnpm](https://pnpm.io/)
- [Tauri v2 系统编译依赖](https://v2.tauri.app/start/prerequisites/)

### 编译步骤

```bash
pnpm install
pnpm run build
cargo build -p morphcraft-tauri --release --features custom-protocol
```

> **自行编译说明**：公开仓库中不包含官方发布版的 API 密钥。离线模式、外置登录、Modrinth 以及通过 MCIM 镜像访问 CurseForge 均可直接编译使用；如果你在自己的修改版或本地编译版本中需要测试微软正版登录或直连 CurseForge 官方接口，请将 [`.env.example`](.env.example) 复制为 `.env.local`，填入你自己申请的 `MORPHCRAFT_MS_CLIENT_ID` 与 `MORPHCRAFT_CURSEFORGE_API_KEY`。

## 问题反馈

遇到 Bug 或有功能建议，欢迎在 [GitHub Issues](https://github.com/Morphling0717/MorphCraft/issues) 提交反馈。若是游戏启动或崩溃问题，建议附上启动器导出的脱敏诊断包以及复现步骤。

## 开源协议与致谢

本项目基于 [GNU General Public License v3.0 or later (`GPL-3.0-or-later`)](LICENSE) 协议开源。

开发过程中参考或使用的上游开源项目、开源库及社区服务（包括 HMCL、Prism Launcher、XMCL、Modrinth、PCLHelp、skinview3d、EasyTier、BMCLAPI、MCIM 等）均已在 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) 中列出并致谢。

---

本项目并非 Minecraft 官方产品，未获 Mojang 或 Microsoft 批准，亦与 Mojang 或 Microsoft 无关。  
NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.
