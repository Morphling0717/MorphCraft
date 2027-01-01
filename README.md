<div align="center">
  <img src="src-tauri/icons/128x128.png" width="72" height="72" alt="MorphCraft" />
  <h1>MorphCraft</h1>
  <p>A free, open-source, cross-platform launcher for Minecraft: Java Edition</p>
  <p>
    <b>English</b> · <a href="README_cn.md">简体中文</a> · <a href="CHANGELOG.md">Changelog</a> · <a href="https://github.com/Morphling0717/MorphCraft/releases">Download</a>
  </p>
  <p>
    <a href="https://github.com/Morphling0717/MorphCraft/releases"><img src="https://img.shields.io/github/v/release/Morphling0717/MorphCraft?label=Release" alt="Release" /></a>
    <a href="https://github.com/Morphling0717/MorphCraft/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/Morphling0717/MorphCraft/ci.yml?branch=main&label=CI" alt="CI" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0--or--later-blue" alt="License" /></a>
  </p>
</div>

MorphCraft is an open-source launcher for **Minecraft: Java Edition** on Windows, macOS, and Linux. It brings a classic Minecraft-style interface (chests, enchanting table, inventory, and vanilla options screens) to everyday version management, mod and modpack installation, and multiplayer with friends.

## Features

- **Classic Minecraft-Style UI & 3D Skin Preview**: Rotate and inspect your character's 3D skin and cape right on the home screen. Drag and drop a local `.png` skin file onto the window to try it on, with automatic detection for classic (4px Steve) and slim (3px Alex) arm models.
- **Account Support**:
  - **Microsoft Accounts**: Official OAuth 2.0 sign-in for accounts owning Minecraft: Java Edition or PC Game Pass;
  - **Yggdrasil External Auth**: Works with LittleSkin, Blessing Skin, and other `authlib-injector` skin servers (including drag-and-drop server setup from your browser);
  - **Offline Profiles**: Local profiles for single-player testing with customizable skin and arm width.
- **Automatic Game, Loader & Java Setup**: Installs vanilla Minecraft versions along with Fabric, Forge, NeoForge, Quilt, OptiFine, and LiteLoader. Automatically selects and downloads a matching Java runtime (Java 8, 17, or 21) when needed — no manual `PATH` setup required.
- **Mods, Resource Packs, Shaders & Modpacks**:
  - Built-in Modrinth and CurseForge browser with automatic dependency installation and a batch install queue;
  - Imports and updates Modrinth (`.mrpack`), CurseForge, MultiMC / Prism, HMCL, and MCBBS modpacks while keeping your extra mods and keybind/options changes intact during updates;
  - Optional BMCLAPI and MCIM download mirrors for faster downloads in Mainland China.
- **Instance Management & Crash Troubleshooting**:
  - Separate game directories per version: enable, disable, or lock mods, browse world saves, and back up or restore configs directly from the chest view;
  - Optional automatic IME switching on Windows to avoid accidental input popups while moving in-game;
  - Plain-language crash explanations with quick-fix actions and automatic token/username redaction when exporting logs to ask for help.
- **Peer-to-Peer LAN Multiplayer**: Built-in EasyTier virtual LAN rooms so friends can join with a room code without port forwarding or a public IP, with optional one-click mod and config sync from the host.

## Download & Installation

Grab the latest release from **[GitHub Releases](https://github.com/Morphling0717/MorphCraft/releases)**:

- **Windows Portable ZIP (Recommended)**: Download `MorphCraft_<version>_x64-portable.zip`, extract the folder to a normal local path (for example `D:\Games\MorphCraft`), and run `morphcraft.exe`. All settings and game caches stay inside `launcher_data/` next to the executable.
  - Avoid running directly inside an unextracted archive preview window, paths containing `!` (which breaks Java and Forge classloaders), or cloud-synced folders such as OneDrive.
- **Installers & Other Platforms**: Windows NSIS installers (`-setup.exe`, x64 & ARM64), macOS Universal `.dmg` (Apple Silicon & Intel), and Linux `.deb` / `.AppImage` packages are available on the Releases page.

## Microsoft Authentication & Privacy

- **Official OAuth 2.0 Device Code Flow**: Microsoft sign-in uses Microsoft's standard public-client OAuth 2.0 Device Code flow (`XboxLive.signin` and `offline_access` scopes). You sign in directly on Microsoft's official page in your own browser — MorphCraft never asks for, sees, or stores your Microsoft password.
- **Game Ownership Verification**: Before launching in online mode, MorphCraft checks valid Minecraft: Java Edition ownership (including Xbox / PC Game Pass entitlements) against official Minecraft Services endpoints.
- **Local-Only Token Storage**: Refresh and access tokens are stored encrypted strictly on your local computer (OS credential store or local encrypted vault) and are never sent to any third-party server.
- **No Redistributed Game Assets**: Neither this repository nor prebuilt releases bundle or redistribute proprietary Minecraft client binaries or textures. On first launch, MorphCraft fetches ~0.5 MB of basic UI sprites directly from official endpoints into your local cache.

## Building from Source

### Prerequisites

- [Rust](https://rustup.rs/) 1.85+ (stable toolchain, Edition 2024)
- [Node.js](https://nodejs.org/) 22+ and [pnpm](https://pnpm.io/)
- Platform WebView build dependencies listed in the [Tauri v2 Prerequisites](https://v2.tauri.app/start/prerequisites/)

### Build Commands

```bash
pnpm install
pnpm run build
cargo build -p morphcraft-tauri --release --features custom-protocol
```

> **Note on custom builds**: Official API credentials are not committed to the source repository. Offline profiles, Yggdrasil servers, Modrinth, and CurseForge via MCIM work out of the box without keys. If you are building a custom fork and want to test Microsoft sign-in or direct CurseForge API requests, copy [`.env.example`](.env.example) to `.env.local` and supply your own `MORPHCRAFT_MS_CLIENT_ID` and `MORPHCRAFT_CURSEFORGE_API_KEY`.

## Feedback & Bug Reports

Found a bug or have a suggestion? Open an issue on [GitHub Issues](https://github.com/Morphling0717/MorphCraft/issues). For game launch or crash problems, attaching the redacted diagnostic zip exported by the launcher helps track things down quickly.

## License & Credits

MorphCraft is free and open-source software licensed under the [GNU General Public License v3.0 or later (`GPL-3.0-or-later`)](LICENSE).

Upstream open-source projects, libraries, and community mirror services referenced or used in MorphCraft (including HMCL, Prism Launcher, XMCL, Modrinth, PCLHelp, skinview3d, EasyTier, BMCLAPI, and MCIM) are credited in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

---

NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.
