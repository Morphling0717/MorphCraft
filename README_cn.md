# MorphCraft

[English](README.md) | 简体中文

MorphCraft 是一款开源、跨平台的 **Minecraft: Java Edition** 启动器，基于 Rust、Tauri 与 React 开发。

## 主要功能

- **账号登录与 3D 皮肤预览**：支持微软正版登录（OAuth 2.0）、外置登录（LittleSkin / Yggdrasil / `authlib-injector`）以及用于本地测试的离线模式，主界面内置可拖拽旋转的 3D 角色皮肤与披风预览。
- **游戏与加载器安装**：支持下载 Minecraft 原版客户端，支持自动安装 Fabric、Forge、NeoForge、Quilt、OptiFine 与 LiteLoader，并可按游戏版本自动匹配和下载所需 Java。
- **Mod 与整合包**：内置 Modrinth 与 CurseForge 搜索、下载与更新（针对国内网络支持 BMCLAPI 与 MCIM 镜像源加速），支持导入 `.mrpack`、CurseForge、MultiMC / Prism、HMCL、MCBBS 等常见整合包格式。
- **版本管理与崩溃提示**：支持多版本目录隔离、存档备份，以及游戏崩溃后常见报错原因提示。
- **局域网与异地联机**：内置基于 EasyTier 的点对点虚拟局域网功能，无需公网 IP 即可与好友联机。

## 关于微软登录与隐私安全

- **微软官方 OAuth 2.0 授权**：正版登录采用微软官方公共客户端 OAuth 2.0 设备代码（Device Code）流程（仅申请 `XboxLive.signin` 与 `offline_access` 权限）。用户在浏览器打开微软官方页面完成登录授权，启动器不会收集或接触微软账号密码。
- **正版资格校验**：在线启动前通过 Minecraft 官方接口校验账号的 Java 版正版授权（含 Xbox Game Pass 资格）。
- **凭据仅保存在本地**：登录产生的刷新令牌仅加密存储在用户本地设备（系统凭据管理器或本地加密存储），不会上传至任何第三方服务器。
- **不分发原版游戏资源**：本仓库不包含、也不分发任何 Minecraft 原版客户端文件或材质资源，所有游戏文件均通过官方源（或用户所选镜像源）按需下载，或从用户本地已安装客户端读取。

## 下载

打包好的可执行文件将发布在 [GitHub Releases](https://github.com/Morphling0717/MorphCraft/releases) 页面，也可以按下方步骤直接从源码编译。

## 从源码构建

### 环境要求

- [Rust](https://rustup.rs/)（stable 工具链）
- [Node.js](https://nodejs.org/) 22+ 与 [pnpm](https://pnpm.io/)
- [Tauri v2](https://v2.tauri.app/start/prerequisites/) 对应系统的基础编译环境

### 编译命令

```bash
pnpm install
pnpm run build
cargo build -p morphcraft-tauri --release --features custom-protocol
```

> **开发者提示**：微软正版登录需要经过白名单审核的 Microsoft Entra（Azure）应用 Client ID。自行编译如需测试微软登录，可参考 [`.env.example`](.env.example) 在本地新建 `.env.local` 并填入自己的 `MORPHCRAFT_MS_CLIENT_ID`。

## 开源协议与致谢

本项目基于 [GNU General Public License v3.0 or later (`GPL-3.0-or-later`)](LICENSE) 协议开源。

开发过程中参考与使用的上游开源项目、依赖库及社区镜像服务（包括 HMCL、Prism Launcher、XMCL、Modrinth、PCLHelp、EasyTier、BMCLAPI、MCIM 等）均已在 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) 中完整署名致谢。

---

本项目并非 Minecraft 官方产品，未获 Mojang 或 Microsoft 批准，亦与 Mojang 或 Microsoft 无关。  
NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.
