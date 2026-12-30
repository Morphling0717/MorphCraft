use std::collections::HashMap;
use std::path::Path;

use core_installer::version_json::LibraryDownloads;
use core_installer::{
    ArgumentEntry, BRIDGE_COORDINATE, ComponentPatch, DownloadArtifact, LibrarySpec,
    MAIN_BOOTSTRAPLAUNCHER, MAIN_LAUNCHWRAPPER, MAIN_MODLAUNCHER, RuntimeContext, TWEAKER_FML,
    TWEAKER_LITELOADER, TWEAKER_OPTIFINE, TWEAKER_OPTIFINE_FORGE, UID_FORGE, UID_LITELOADER,
    UID_LWJGL3, UID_MINECRAFT, UID_NEOFORGE, UID_OPTIFINE, VersionArguments,
    normalize_manifest_for_launch,
};
use core_java::JavaArch;

fn bare_lib(name: &str) -> LibrarySpec {
    LibrarySpec {
        name: name.to_string(),
        downloads: None,
        url: None,
        natives: None,
        extract: None,
        rules: None,
        checksums: None,
        clientreq: None,
    }
}

fn sha1_lib(name: &str, sha1: &str) -> LibrarySpec {
    LibrarySpec {
        name: name.to_string(),
        downloads: Some(LibraryDownloads {
            artifact: Some(DownloadArtifact {
                path: None,
                sha1: Some(sha1.to_string()),
                size: Some(1024),
                url: "https://example.com/lib.jar".to_string(),
            }),
            classifiers: None,
        }),
        url: None,
        natives: None,
        extract: None,
        rules: None,
        checksums: None,
        clientreq: None,
    }
}

fn mc_patch(ver: &str, libs: Vec<LibrarySpec>, legacy_args: Option<&str>) -> ComponentPatch {
    ComponentPatch {
        uid: UID_MINECRAFT.to_string(),
        name: "Minecraft".to_string(),
        version: ver.to_string(),
        priority_order: 0,
        main_class: Some("net.minecraft.client.main.Main".to_string()),
        minecraft_arguments: legacy_args.map(ToString::to_string),
        arguments: None,
        libraries: libs,
        remove_libraries: Vec::new(),
        force_override_libraries: false,
        jvm_args: Vec::new(),
        tweakers: Vec::new(),
        traits: Vec::new(),
        clear_logging: false,
        java_major: Some(8),
        asset_index: None,
        assets: Some(ver.to_string()),
        downloads: None,
        version_type: Some("release".to_string()),
        optifine_buildof: None,
        processor_outputs: Vec::new(),
    }
}

#[test]
fn enforces_iron_tweaker_order_and_optifine_installer_swap_for_1_12_2_composite() {
    let mc = mc_patch(
        "1.12.2",
        vec![
            bare_lib("oshi-project:oshi-core:1.1"),
            bare_lib("org.ow2.asm:asm:5.0.3"),
        ],
        Some("--username ${auth_player_name}"),
    );
    let optifine = ComponentPatch {
        uid: UID_OPTIFINE.to_string(),
        name: "OptiFine".to_string(),
        version: "1.12.2_HD_U_G5".to_string(),
        priority_order: 10_000,
        main_class: Some(MAIN_LAUNCHWRAPPER.to_string()),
        minecraft_arguments: None,
        arguments: None,
        libraries: vec![
            bare_lib("optifine:OptiFine:1.12.2_HD_U_G5"),
            bare_lib("optifine:launchwrapper-of:2.2"),
        ],
        remove_libraries: Vec::new(),
        force_override_libraries: false,
        jvm_args: Vec::new(),
        tweakers: vec![TWEAKER_OPTIFINE.to_string()],
        traits: Vec::new(),
        clear_logging: false,
        java_major: None,
        asset_index: None,
        assets: None,
        downloads: None,
        version_type: None,
        optifine_buildof: None,
        processor_outputs: Vec::new(),
    };
    let forge = ComponentPatch {
        uid: UID_FORGE.to_string(),
        name: "Forge".to_string(),
        version: "14.23.5.2860".to_string(),
        priority_order: 30_000,
        main_class: Some(MAIN_LAUNCHWRAPPER.to_string()),
        minecraft_arguments: Some(format!(
            "--username ${{auth_player_name}} --tweakClass {TWEAKER_FML}"
        )),
        arguments: None,
        libraries: vec![
            bare_lib("net.minecraftforge:forge:1.12.2-14.23.5.2860"),
            sha1_lib("org.ow2.asm:asm:5.2", "deadbeef"),
            bare_lib("com.github.oshi:oshi-core:6.4.0"),
        ],
        remove_libraries: Vec::new(),
        force_override_libraries: false,
        jvm_args: Vec::new(),
        tweakers: Vec::new(),
        traits: Vec::new(),
        clear_logging: false,
        java_major: None,
        asset_index: None,
        assets: Some("corrupted-s3-legacy".to_string()),
        downloads: None,
        version_type: None,
        optifine_buildof: None,
        processor_outputs: Vec::new(),
    };
    let liteloader = ComponentPatch {
        uid: UID_LITELOADER.to_string(),
        name: "LiteLoader".to_string(),
        version: "1.12.2-SNAPSHOT".to_string(),
        priority_order: 60_000,
        main_class: None,
        minecraft_arguments: None,
        arguments: None,
        libraries: vec![bare_lib("com.mumfrey:liteloader:1.12.2-SNAPSHOT")],
        remove_libraries: Vec::new(),
        force_override_libraries: false,
        jvm_args: Vec::new(),
        tweakers: vec![TWEAKER_LITELOADER.to_string()],
        traits: Vec::new(),
        clear_logging: true,
        java_major: None,
        asset_index: None,
        assets: None,
        downloads: None,
        version_type: None,
        optifine_buildof: None,
        processor_outputs: Vec::new(),
    };

    let norm = normalize_manifest_for_launch(
        &[liteloader, mc, forge, optifine],
        RuntimeContext::for_target_java(JavaArch::X86_64),
        8,
        "1.12.2.jar",
        Path::new("D:/MorphCraft/store/libraries"),
    )
    .unwrap();

    assert_eq!(norm.merged_version.assets.as_deref(), Some("1.12.2"));

    let args = norm.merged_version.minecraft_arguments.unwrap();
    let fml_pos = args.find(TWEAKER_FML).unwrap();
    let of_pos = args.find(TWEAKER_OPTIFINE_FORGE).unwrap();
    let ll_pos = args.find(TWEAKER_LITELOADER).unwrap();
    assert!(fml_pos < of_pos && of_pos < ll_pos);
    assert!(!args.contains(&format!("--tweakClass {TWEAKER_OPTIFINE} ")));

    assert!(
        !norm
            .active_libraries
            .iter()
            .any(|l| l.name.contains("launchwrapper-of"))
    );
    assert_eq!(
        norm.active_libraries.last().unwrap().name,
        "optifine:OptiFine:1.12.2_HD_U_G5:installer"
    );

    assert!(
        norm.active_libraries
            .iter()
            .any(|l| l.name == "org.ow2.asm:asm:5.2")
    );
    assert!(
        !norm
            .active_libraries
            .iter()
            .any(|l| l.name == "org.ow2.asm:asm:5.0.3")
    );
    assert!(
        !norm
            .active_libraries
            .iter()
            .any(|l| l.name.starts_with("oshi-project:oshi-core"))
    );
    assert!(
        norm.extra_jvm_args
            .iter()
            .any(|a| a == "-Dlog4j2.formatMsgNoLookups=true")
    );
}

#[test]
fn injects_transformer_bridge_on_modlauncher_and_sanitizes_bootstraplauncher_ignorelist() {
    let mc16 = mc_patch("1.16.5", vec![], None);
    let forge16 = ComponentPatch {
        uid: UID_FORGE.to_string(),
        name: "Forge".to_string(),
        version: "36.2.39".to_string(),
        priority_order: 30_000,
        main_class: Some(MAIN_MODLAUNCHER.to_string()),
        minecraft_arguments: None,
        arguments: None,
        libraries: vec![bare_lib("cpw.mods:modlauncher:8.1.3")],
        remove_libraries: Vec::new(),
        force_override_libraries: false,
        jvm_args: Vec::new(),
        tweakers: Vec::new(),
        traits: Vec::new(),
        clear_logging: false,
        java_major: Some(8),
        asset_index: None,
        assets: None,
        downloads: None,
        version_type: None,
        optifine_buildof: None,
        processor_outputs: Vec::new(),
    };
    let of16 = ComponentPatch {
        uid: UID_OPTIFINE.to_string(),
        name: "OptiFine".to_string(),
        version: "1.16.5_HD_U_G8".to_string(),
        priority_order: 10_000,
        main_class: Some(MAIN_LAUNCHWRAPPER.to_string()),
        minecraft_arguments: None,
        arguments: None,
        libraries: vec![bare_lib("optifine:OptiFine:1.16.5_HD_U_G8")],
        remove_libraries: Vec::new(),
        force_override_libraries: false,
        jvm_args: Vec::new(),
        tweakers: vec![TWEAKER_OPTIFINE.to_string()],
        traits: Vec::new(),
        clear_logging: false,
        java_major: None,
        asset_index: None,
        assets: None,
        downloads: None,
        version_type: None,
        optifine_buildof: None,
        processor_outputs: Vec::new(),
    };

    let norm16 = normalize_manifest_for_launch(
        &[mc16, of16, forge16],
        RuntimeContext::for_target_java(JavaArch::X86_64),
        8,
        "1.16.5.jar",
        Path::new("D:/MorphCraft/store/libraries"),
    )
    .unwrap();
    assert!(norm16.requires_transformer_discovery_bridge);
    assert!(
        norm16
            .active_libraries
            .iter()
            .any(|l| l.name == BRIDGE_COORDINATE)
    );
    assert!(
        norm16
            .extra_jvm_args
            .iter()
            .any(|a| a.starts_with("-Dmorphcraft.transformer.candidates="))
    );

    let mc17 = mc_patch("1.17.1", vec![bare_lib("org.ow2.asm:asm:9.1")], None);
    let forge17 = ComponentPatch {
        uid: UID_FORGE.to_string(),
        name: "Forge".to_string(),
        version: "37.1.1".to_string(),
        priority_order: 30_000,
        main_class: Some(MAIN_BOOTSTRAPLAUNCHER.to_string()),
        minecraft_arguments: None,
        arguments: Some(VersionArguments {
            game: Vec::new(),
            jvm: vec![
                ArgumentEntry::Simple("-DignoreList=bootstraplauncher,asm,client-extra".into()),
                ArgumentEntry::Simple("-p".into()),
                ArgumentEntry::Simple(
                    "${library_directory}/org/ow2/asm/asm/9.1/asm-9.1.jar".into(),
                ),
            ],
        }),
        libraries: vec![
            bare_lib("cpw.mods:bootstraplauncher:0.1.15"),
            bare_lib("org.ow2.asm:asm:9.7"),
            bare_lib("com.google.guava:guava:31.1-jre"),
        ],
        remove_libraries: Vec::new(),
        force_override_libraries: false,
        jvm_args: Vec::new(),
        tweakers: Vec::new(),
        traits: Vec::new(),
        clear_logging: false,
        java_major: Some(17),
        asset_index: None,
        assets: None,
        downloads: None,
        version_type: None,
        optifine_buildof: None,
        processor_outputs: Vec::new(),
    };

    let norm17 = normalize_manifest_for_launch(
        &[mc17, forge17],
        RuntimeContext::for_target_java(JavaArch::X86_64),
        17,
        "1.17.1.jar",
        Path::new("C:/Users/asm/MorphCraft/libraries"),
    )
    .unwrap();

    let jvm = &norm17.merged_version.arguments.unwrap().jvm;
    let ignore_arg = jvm
        .iter()
        .find_map(|e| match e {
            ArgumentEntry::Simple(s) if s.starts_with("-DignoreList=") => Some(s.as_str()),
            _ => None,
        })
        .unwrap();
    assert!(!ignore_arg.contains(",asm,"));
    assert!(ignore_arg.contains("asm-9.7.jar"));
    assert!(!ignore_arg.contains("guava"));
    assert!(ignore_arg.ends_with("1.17.1.jar"));

    let mod_path = jvm.iter().find_map(|e| match e {
        ArgumentEntry::Simple(s)
            if s.contains("asm-9.7.jar") && s.starts_with("${library_directory}") =>
        {
            Some(s.as_str())
        }
        _ => None,
    });
    assert!(mod_path.is_some());
}

#[test]
fn custom_lwjgl_force_override_downgrades_higher_priority_neoforge_lwjgl() {
    let mc = mc_patch("1.21.1", vec![], None);
    let neoforge = ComponentPatch {
        uid: UID_NEOFORGE.to_string(),
        name: "NeoForge".to_string(),
        version: "21.1.77".to_string(),
        priority_order: 30_000,
        main_class: Some(MAIN_BOOTSTRAPLAUNCHER.to_string()),
        minecraft_arguments: None,
        arguments: None,
        libraries: vec![
            bare_lib("org.lwjgl:lwjgl:3.3.3"),
            bare_lib("org.lwjgl:lwjgl:3.3.3:natives-windows"),
        ],
        remove_libraries: Vec::new(),
        force_override_libraries: false,
        jvm_args: Vec::new(),
        tweakers: Vec::new(),
        traits: Vec::new(),
        clear_logging: false,
        java_major: Some(21),
        asset_index: None,
        assets: None,
        downloads: None,
        version_type: None,
        optifine_buildof: None,
        processor_outputs: Vec::new(),
    };
    let custom_lwjgl = ComponentPatch {
        uid: UID_LWJGL3.to_string(),
        name: "LWJGL 3".to_string(),
        version: "3.3.2".to_string(),
        priority_order: -20,
        main_class: None,
        minecraft_arguments: None,
        arguments: None,
        libraries: vec![
            bare_lib("org.lwjgl:lwjgl:3.3.2"),
            bare_lib("org.lwjgl:lwjgl:3.3.2:natives-windows"),
        ],
        remove_libraries: Vec::new(),
        force_override_libraries: true,
        jvm_args: Vec::new(),
        tweakers: Vec::new(),
        traits: Vec::new(),
        clear_logging: false,
        java_major: None,
        asset_index: None,
        assets: None,
        downloads: None,
        version_type: None,
        optifine_buildof: None,
        processor_outputs: Vec::new(),
    };

    let norm = normalize_manifest_for_launch(
        &[mc, neoforge, custom_lwjgl],
        RuntimeContext::for_target_java(JavaArch::X86_64),
        21,
        "1.21.1.jar",
        Path::new("D:/MorphCraft/store/libraries"),
    )
    .unwrap();

    assert!(
        norm.active_libraries
            .iter()
            .any(|l| l.name == "org.lwjgl:lwjgl:3.3.2")
    );
    assert!(
        !norm
            .active_libraries
            .iter()
            .any(|l| l.name == "org.lwjgl:lwjgl:3.3.3")
    );
}

#[test]
fn legacy_native_only_library_without_downloads_block_is_excluded_from_classpath() {
    let mut legacy_native = bare_lib("org.lwjgl.lwjgl:lwjgl-platform:2.9.1");
    let mut natives_map = HashMap::new();
    natives_map.insert("windows".to_string(), "natives-windows".to_string());
    legacy_native.natives = Some(natives_map);

    let mc = mc_patch(
        "1.7.10",
        vec![bare_lib("org.lwjgl.lwjgl:lwjgl:2.9.1"), legacy_native],
        Some("--username ${auth_player_name}"),
    );

    let norm = normalize_manifest_for_launch(
        &[mc],
        RuntimeContext::for_target_java(JavaArch::X86_64),
        8,
        "1.7.10.jar",
        Path::new("D:/MorphCraft/store/libraries"),
    )
    .unwrap();

    assert!(
        norm.active_libraries
            .iter()
            .any(|l| l.name == "org.lwjgl.lwjgl:lwjgl:2.9.1")
    );
    assert!(
        !norm
            .active_libraries
            .iter()
            .any(|l| l.name == "org.lwjgl.lwjgl:lwjgl-platform:2.9.1"),
        "native-only library without primary artifact must NOT leak onto -cp"
    );
}
