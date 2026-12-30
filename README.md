# MorphCraft

English | [简体中文](README_cn.md)

MorphCraft is an open-source, cross-platform launcher for **Minecraft: Java Edition**, built with Rust, Tauri, and React.

## Features

- **Accounts & 3D Skin Preview**: Supports Microsoft account sign-in (OAuth 2.0), Yggdrasil external authentication (`authlib-injector` / LittleSkin), and offline profiles for local testing, with an interactive 3D skin and cape preview on the home screen.
- **Game & Mod Loader Installation**: Downloads vanilla Minecraft versions and installs Fabric, Forge, NeoForge, Quilt, OptiFine, and LiteLoader automatically, along with matching Java runtimes.
- **Mods & Modpacks**: Search, install, and update mods and modpacks from Modrinth and CurseForge (with optional BMCLAPI and MCIM mirror acceleration for users in Mainland China). Supports importing `.mrpack`, CurseForge, MultiMC / Prism, HMCL, and MCBBS modpacks.
- **Instance Management & Crash Hints**: Isolated game directories per version, save backups, and plain-language troubleshooting hints when the game crashes.
- **LAN & Peer-to-Peer Multiplayer**: Built-in EasyTier virtual LAN support for playing with friends without port forwarding.

## Microsoft Authentication & Privacy

- **Official OAuth 2.0 Device Code Flow**: Microsoft sign-in uses Microsoft's standard public-client OAuth 2.0 Device Code flow (`XboxLive.signin` and `offline_access` scopes). You complete authentication directly on Microsoft's official page in your browser — MorphCraft never asks for, sees, or stores your Microsoft password.
- **Game Ownership Verification**: Before launching in online mode, MorphCraft verifies valid Minecraft: Java Edition ownership (including Xbox Game Pass entitlements) through official Minecraft Services endpoints.
- **Local-Only Token Storage**: Refresh and access tokens are stored strictly on your local machine (via the OS credential store or local encrypted storage) and are never transmitted to any third-party server.
- **No Redistributed Game Assets**: This repository does not contain or redistribute any proprietary Minecraft client binaries or textures. All game files are downloaded from official endpoints (or user-selected mirrors) or read locally from an existing Minecraft installation.

## Download

Prebuilt binaries will be published on the [GitHub Releases](https://github.com/Morphling0717/MorphCraft/releases) page. You can also build MorphCraft directly from source below.

## Building from Source

### Prerequisites

- [Rust](https://rustup.rs/) (stable toolchain)
- [Node.js](https://nodejs.org/) 22+ and [pnpm](https://pnpm.io/)
- Platform WebView dependencies required by [Tauri v2](https://v2.tauri.app/start/prerequisites/)

### Build Steps

```bash
pnpm install
pnpm run build
cargo build -p morphcraft-tauri --release --features custom-protocol
```

> **Note for developers**: Official Microsoft sign-in requires an approved Microsoft Entra (Azure) Application Client ID. To test Microsoft login in your own local build, copy [`.env.example`](.env.example) to `.env.local` and set `MORPHCRAFT_MS_CLIENT_ID` to your own registered Azure Client ID.

## License & Credits

MorphCraft is free and open-source software licensed under the [GNU General Public License v3.0 or later (`GPL-3.0-or-later`)](LICENSE).

Acknowledgments for upstream open-source projects, libraries, and community mirror services (including HMCL, Prism Launcher, XMCL, Modrinth, PCLHelp, EasyTier, BMCLAPI, and MCIM) are documented in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

---

NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.
