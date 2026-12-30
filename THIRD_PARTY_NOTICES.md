# Third-Party Open Source Notices — MorphCraft

**MorphCraft** is licensed under the **GNU General Public License v3.0 or later (`GPL-3.0-or-later`)**.

In compliance with open-source licensing requirements, this document records all upstream projects, architectural patterns, schemas, datasets, diagnostic knowledge bases, and libraries referenced, adapted, or integrated into MorphCraft. Every adapted source file in `crates/` or `src/` also retains the original copyright and modification header at the top of the file.

> **GPL-3.0-or-later Compatibility Statement**: All integrated code and embedded datasets are licensed under `GPL-3.0-or-later`, `LGPL-3.0`, `MIT`, `Apache-2.0`, `ISC`, or `CC0-1.0`. References to `GPL-3.0-only` launchers (such as Prism Launcher or Modrinth App) document clean-room Rust architectural inspirations and publicly documented Minecraft ecosystem conventions only — no `GPL-3.0-only` source code is copied into MorphCraft.

---

## Upstream Reference & Attribution Registry

### 1. Modrinth App / Theseus (`modrinth/code`) — Architectural Reference (Clean-Room Rust)
- **Repository**: https://github.com/modrinth/code
- **Upstream License**: `GPL-3.0-only` / `GPL-3.0-or-later`
- **Copyright**: Copyright (c) Rinth, Inc. and contributors
- **Referenced Design Patterns (Clean-Room Implementation)**:
  - Task-local reentrant instance mutex design (`crates/core-types/src/mutex.rs`).
  - Stale-process PID + OS start-time reconciliation & playtime heartbeat (`crates/core-launcher/src/process_tracker.rs`).
  - `ClaimAccount` concurrent token-refresh lease guard (`crates/core-auth/src/{claim_lock.rs, microsoft/}`).
  - `.mrpack` (`modrinth.index.json`) specification support (`crates/core-modplatform/src/modpack/mrpack.rs`).

### 2. X Minecraft Launcher — XMCL (`Voxelum/x-minecraft-launcher`)
- **Repository**: https://github.com/Voxelum/x-minecraft-launcher
- **License**: `MIT`
- **Copyright**: Copyright (c) CI010 (Voxelum) and contributors
- **Attributed Scope**:
  - Forge / NeoForge `install_profile.json` schema sniffing, `DOWNLOAD_MOJMAPS` mirror interception, and processor output path substitution (`crates/core-installer/src/processors/{pipeline.rs, mojmaps.rs}`).
  - Target-JVM `zlib-ng` deflate compatibility probing & CRC32 verification fallback (`crates/core-installer/src/processors/batch_launcher.rs`).

### 3. Prism Launcher (`PrismLauncher/PrismLauncher`) — Architectural Reference (Clean-Room Rust)
- **Repository**: https://github.com/PrismLauncher/PrismLauncher
- **Upstream License**: `GPL-3.0-only` (with portions derived from MultiMC under `Apache-2.0`)
- **Copyright**: Copyright (c) Prism Launcher Contributors, MultiMC Contributors
- **Referenced Design Patterns (Clean-Room Implementation)**:
  - Immutable ordered component stack (`instance_components`, priority ordering, `assetIndex` lock to `net.minecraft`, LWJGL patch rewriting, and class-shadowing ordering in `crates/core-installer/src/{component.rs, synthesizer.rs, normalizer.rs}`).
  - Windows quote-aware argument tokenizer preserving literal backslashes (`crates/core-launcher/src/args.rs`).
  - Pre-1.6 Forge certificate bypass & `1.5.2` FML dependency manifest defense (`crates/core-installer/assets/builtin_patches.json`).
  - MultiMC / Prism (`mmc-pack.json` + `instance.cfg`) modpack format interoperability (`crates/core-modplatform/src/modpack/multimc.rs`).
  - 4-stage lifecycle hook environment variable conventions (`$INST_ID`, `$INST_NAME`, `$INST_DIR`, `$INST_MC_DIR`, `$INST_JAVA`, `$INST_EXIT_CODE`, `$INST_EXIT_REASON`) in `crates/core-launcher/src/hooks.rs`.

### 4. Hello Minecraft! Launcher — HMCL (`HMCL-dev/HMCL`)
- **Repository**: https://github.com/HMCL-dev/HMCL
- **License**: `GPL-3.0-or-later`
- **Copyright**: Copyright (c) huanghongxun and HMCL contributors
- **Attributed Scope**:
  - Domestic mirror rewrite rules & five non-rewrite 404 blacklists (BMCLAPI, MCIM, Tencent/Aliyun Maven, TUNA Adoptium, NeoForge ForgeCDN fallback) in `crates/core-net/src/mirror.rs`.
  - Pure-function 5-tuple library deduplication, cross-era Maven coordinate supersession rules, 4-generation `Forge + OptiFine + LiteLoader` coexistence state machine, and `BootstrapLauncher` dual-era `-DignoreList` sanitizer (`crates/core-installer/src/normalizer.rs`).
  - Audited Java 8 (`--release 8`) micro-bridges `MultiJarLauncher.java` (single-JVM isolated `URLClassLoader` processor runner) and `MorphTransformerDiscoveryService.java` (ModLauncher `ITransformerDiscoveryService` SPI bridge) under `crates/core-installer/java_bridges/`.
  - Headless `optifine.Patcher` dual-artifact materialization, `/META-INF/mods.toml` zero-recompression stripping, and legacy Forge `checksums.sha1` JAR integrity verifier (`crates/core-installer/src/loaders/{optifine.rs, forge_neoforge.rs}`).
  - 5-generation `options.txt` Simplified Chinese initialization and Windows dGPU binding (`crates/core-launcher/src/options_lang.rs`, `crates/core-java/src/gpu_windows.rs`).
  - Embedded bilingual Minecraft encyclopedia mapping datasets (`mod.csv` and `modpack.csv`, originally sourced from `mcmod.cn` — Copyright (C) 2026 The HMCL Authors & `mcmod.cn`, All Rights Reserved; distributed under `GPL-3.0-or-later`), stored Zstd-compressed in `crates/core-modplatform/assets/` and indexed by `crates/core-modplatform/src/mcmod_dict.rs`.
  - Five-format modpack manifest parsing conventions (`mcbbs.packmeta`, `mmc-pack.json`, `modpack.json`, `server-manifest.json`, `manifest.json`) in `crates/core-modplatform/src/modpack/`.

### 5. PCLHelp Community Knowledge Base (`Meloong-Git/PCLHelp`)
- **Repository**: https://github.com/Meloong-Git/PCLHelp
- **License**: `CC0-1.0` (Creative Commons Zero v1.0 Universal — Public Domain Dedication)
- **Attribution Note**: Crash troubleshooting knowledge and common player FAQ patterns synthesized into MorphCraft's `FixAction` diagnostic knowledge base.
- **Clean-Room Compliance Declaration**: No source code, VB.NET routines, or internal regex literals are copied or translated from `Meloong-Git/PCL` (governed by the custom PCL Limited Distribution License).

### 6. EasyTier (`EasyTier/EasyTier`)
- **Repository**: https://github.com/EasyTier/EasyTier
- **License**: `LGPL-3.0`
- **Copyright**: Copyright (c) EasyTier Contributors
- **Attributed Scope**: P2P virtual networking and NAT traversal backbone (`crates/core-p2p`).

---

## Core Rust & TypeScript Open-Source Dependencies

MorphCraft is built on permissive open-source libraries declared in [Cargo.toml](Cargo.toml) and [package.json](package.json), including:

- **Desktop & IPC**: Tauri v2 (`MIT OR Apache-2.0`), `specta` / `tauri-specta` (`MIT`), `serde` / `serde_json` (`MIT OR Apache-2.0`).
- **Async, Storage & Networking**: `tokio` (`MIT`), `sqlx` (`MIT OR Apache-2.0`), `reqwest` (`MIT OR Apache-2.0`), `rustls` (`Apache-2.0 OR ISC OR MIT`), `blake3` (`CC0-1.0 OR Apache-2.0`), `chacha20poly1305` (`Apache-2.0 OR MIT`), `flate2` / `zip` / `tar` / `zstd` (`MIT`/`Apache-2.0`/`BSD-3-Clause`).
- **Frontend**: React 19 (`MIT`), TanStack Query & TanStack Virtual (`MIT`), Zustand (`MIT`), Tailwind CSS (`MIT`), Lucide Icons (`ISC`).
- **Community Services**: [mclo.gs](https://mclo.gs) log-sharing API (used only upon explicit user confirmation after 5-layer local privacy redaction).
