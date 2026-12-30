mod common;

use std::time::{Duration, Instant};

use core_modplatform::{
    McmodDictionary, PlatformSource, build_curseforge_download_page_url,
    compatible_loaders_for_instance, decode_hmcl_csv_field, extract_ascii_query_tokens,
    filename_skeleton, sanitize_curseforge_external_url, sanitize_platform_filename_for_domain,
};
use core_net::{
    MirrorPreference, UpstreamPool, build_curseforge_api_candidates, is_safe_public_https_url,
    prepend_mcim_candidates_for_urls,
};
use core_storage::{ContentDomain, ingest_file_into_cas, sync_instance_content};

use common::{create_test_instance, setup_test_env, write_synthetic_shader_zip};

#[test]
fn mcmod_dictionary_translates_chinese_queries_and_cross_maps_modrinth_curseforge_slugs() {
    let t0 = Instant::now();
    let dict = McmodDictionary::global();
    let elapsed = t0.elapsed();

    assert!(
        dict.mod_entry_count() > 25_000,
        "expected >25k MCMOD mod entries, got {}",
        dict.mod_entry_count()
    );
    assert!(
        dict.modpack_entry_count() > 1_000,
        "expected >1k MCMOD modpack entries, got {}",
        dict.modpack_entry_count()
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "MCMOD dictionary init should be fast, took {elapsed:?}"
    );

    let tr_create = dict
        .translate_search_query("机械动力", false)
        .expect("translate 机械动力");
    assert_eq!(tr_create.english_query.to_ascii_lowercase(), "create");
    assert!(tr_create.modrinth_slugs.iter().any(|s| s == "create"));
    assert!(tr_create.curseforge_slugs.iter().any(|s| s == "create"));

    let tr_sodium = dict
        .translate_search_query("钠", false)
        .expect("translate 钠");
    assert_eq!(tr_sodium.english_query.to_ascii_lowercase(), "sodium");
    assert!(tr_sodium.modrinth_slugs.iter().any(|s| s == "sodium"));

    let tr_iris = dict
        .translate_search_query("光影 Iris", false)
        .expect("translate 光影 Iris");
    assert_eq!(tr_iris.english_query.to_ascii_lowercase(), "iris");
    assert!(tr_iris.modrinth_slugs.iter().any(|s| s == "iris"));

    let tr_chests = dict
        .translate_search_query("更多箱子", false)
        .expect("translate 更多箱子");
    assert!(tr_chests.modrinth_slugs.iter().any(|s| s == "iron-chests"));

    let tr_ic2 = dict.translate_search_query("IC2", false).expect("IC2");
    assert!(tr_ic2.english_query.contains("Industrial Craft 2"));

    let tr_gtnh = dict.translate_search_query("GTNH", true).expect("GTNH");
    assert!(tr_gtnh.english_query.contains("GT: New Horizons"));

    let paired = dict.paired_slug(false, PlatformSource::Modrinth, "iron-chests");
    assert_eq!(paired, Some("iron-chests"));

    assert_eq!(
        decode_hmcl_csv_field(r"Dungeons\c Dragons\\and\u0020Space"),
        "Dungeons, Dragons\\and Space"
    );
}

#[test]
fn curseforge_routing_isolates_api_key_sanitizes_linkout_and_validates_download_page_host() {
    let no_key =
        build_curseforge_api_candidates("/v1/mods/search", false, MirrorPreference::SmartDomestic);
    assert_eq!(no_key.len(), 1);
    assert_eq!(no_key[0].pool, UpstreamPool::Mcim);

    let with_key =
        build_curseforge_api_candidates("/v1/mods/search", true, MirrorPreference::SmartDomestic);
    assert_eq!(with_key.len(), 2);
    assert_eq!(with_key[0].pool, UpstreamPool::Mcim);
    assert_eq!(with_key[1].pool, UpstreamPool::Official);

    assert_eq!(
        sanitize_curseforge_external_url(
            "https://www.curseforge.com/linkout?remoteUrl=https%3A%2F%2Fexample.com%2Fdocs"
        )
        .as_deref(),
        Some("https://example.com/docs")
    );
    assert!(
        sanitize_curseforge_external_url(
            "https://www.curseforge.com/linkout?remoteUrl=javascript%3Aalert(1)"
        )
        .is_none()
    );

    let dl_page = build_curseforge_download_page_url(
        Some("https://www.curseforge.com/minecraft/mc-mods/create/?utm_source=test#top"),
        Some("create"),
        Some(6),
        123456,
    );
    assert_eq!(
        dl_page,
        "https://www.curseforge.com/minecraft/mc-mods/create/download/123456"
    );

    // Off-domain / spoofed website_url MUST fall back to canonical curseforge.com slug route
    let spoofed = build_curseforge_download_page_url(
        Some("https://evil.example.com/phish"),
        Some("create"),
        Some(6),
        123456,
    );
    assert_eq!(
        spoofed,
        "https://www.curseforge.com/minecraft/mc-mods/create/download/123456"
    );
}

#[test]
fn core_net_ssrf_guard_blocks_loopback_private_ipv4_ipv6_and_prepends_mcim_mirrors() {
    assert!(is_safe_public_https_url(
        "https://cdn.modrinth.com/data/abc/mod.jar"
    ));
    assert!(!is_safe_public_https_url(
        "http://cdn.modrinth.com/data/abc/mod.jar"
    ));
    assert!(!is_safe_public_https_url(
        "file:///C:/Windows/System32/drivers/etc/hosts"
    ));
    assert!(!is_safe_public_https_url("https://localhost/mod.jar"));
    assert!(!is_safe_public_https_url("https://127.0.0.1/mod.jar"));
    assert!(!is_safe_public_https_url("https://10.0.0.5/mod.jar"));
    assert!(!is_safe_public_https_url("https://172.16.0.1/mod.jar"));
    assert!(!is_safe_public_https_url("https://192.168.1.1/mod.jar"));
    assert!(!is_safe_public_https_url("https://100.64.0.1/mod.jar"));
    assert!(!is_safe_public_https_url("https://[::1]/mod.jar"));
    assert!(!is_safe_public_https_url("https://[fc00::1]/mod.jar"));
    assert!(!is_safe_public_https_url(
        "https://user:pass@cdn.modrinth.com/mod.jar"
    ));

    let cands = prepend_mcim_candidates_for_urls(
        &[
            "https://cdn.modrinth.com/data/A/mod.jar".to_string(),
            "https://edge.forgecdn.net/files/1/2/mod.jar".to_string(),
        ],
        MirrorPreference::SmartDomestic,
    );
    assert_eq!(cands.len(), 4);
    assert_eq!(cands[0].pool, UpstreamPool::Mcim);
    assert_eq!(cands[1].pool, UpstreamPool::Mcim);
    assert_eq!(cands[2].pool, UpstreamPool::Official);
    assert_eq!(cands[3].pool, UpstreamPool::Official);
}

#[tokio::test]
async fn online_shaderpack_and_resourcepack_preserve_zip_extension_and_survive_sync() {
    assert_eq!(
        sanitize_platform_filename_for_domain(
            "ComplementaryReimagined_r5.3.zip",
            ContentDomain::ShaderPacks,
            false
        ),
        "ComplementaryReimagined_r5.3.zip"
    );
    assert_eq!(
        sanitize_platform_filename_for_domain(
            "Faithful_32x.ZIP",
            ContentDomain::ResourcePacks,
            false
        ),
        "Faithful_32x.zip"
    );
    assert_eq!(
        sanitize_platform_filename_for_domain("voxelmap.litemod", ContentDomain::Mods, true),
        "voxelmap.litemod"
    );

    let (dir, db, paths, _net) = setup_test_env().await;
    let (inst, game_dir) =
        create_test_instance(&db, &paths, "inst_zip_keep", "1.20.1", "fabric").await;

    let shader_src = dir.path().join("BSL_v8.zip");
    write_synthetic_shader_zip(&shader_src, "BSL");
    let (blob, _) = ingest_file_into_cas(
        &db,
        &paths,
        &shader_src,
        core_storage::ParsedBlobMetadata {
            resource_type: "shaderpack".to_string(),
            ..Default::default()
        },
        "modrinth",
    )
    .await
    .unwrap();

    let clean_name =
        sanitize_platform_filename_for_domain("BSL_v8.zip", ContentDomain::ShaderPacks, false);
    core_storage::apply_add_blob_with_state_now(
        &db,
        &paths,
        &inst.id,
        &game_dir,
        ContentDomain::ShaderPacks,
        &clean_name,
        &blob.sha256,
        false,
        "user",
        true,
        None,
    )
    .await
    .unwrap();

    let rep = sync_instance_content(&db, &paths, &inst.id, &game_dir, false)
        .await
        .unwrap();
    assert_eq!(
        rep.removed_records, 0,
        ".zip shader pack must NEVER be purged by sync"
    );
    assert!(game_dir.join("shaderpacks/BSL_v8.zip").is_file());
    assert!(
        db.get_instance_file(&inst.id, "shaderpacks/BSL_v8.zip")
            .await
            .unwrap()
            .is_some()
    );
}

#[test]
fn resourcepack_and_shaderpack_search_helpers_and_filename_skeleton_separation() {
    assert_eq!(
        extract_ascii_query_tokens("光影 Complementary").as_deref(),
        Some("Complementary")
    );
    assert_eq!(extract_ascii_query_tokens("光影"), None);
    assert_eq!(extract_ascii_query_tokens("BSL"), None);
    assert!(compatible_loaders_for_instance("1.20.1", "optifine").is_empty());
    assert!(compatible_loaders_for_instance("1.20.1", "vanilla").is_empty());

    assert_eq!(
        filename_skeleton("sodium-fabric-0.5.8+mc1.20.1.jar"),
        "sodium"
    );
    assert_eq!(
        filename_skeleton("sodium-neoforge-0.6.0.jar.disabled"),
        "sodium"
    );
    assert_eq!(
        filename_skeleton("iron-chests-1.20.1-14.4.4.jar"),
        "ironchests"
    );
    assert_eq!(
        filename_skeleton("create-fabric-sodium-fix-0.5.1.jar"),
        "createsodiumfix"
    );
    assert_eq!(filename_skeleton("create-1.20.1-0.5.1.j.jar"), "create");
    assert_ne!(
        filename_skeleton("create-fabric-sodium-fix-0.5.1.jar"),
        filename_skeleton("create-1.20.1-0.5.1.j.jar")
    );
    assert_eq!(
        filename_skeleton("ProjectRed-1.12.2-4.9.4-Base.jar"),
        "projectredbase"
    );
    assert_eq!(
        filename_skeleton("ProjectRed-1.12.2-4.9.4-Lighting.jar"),
        "projectredlighting"
    );
    assert_ne!(
        filename_skeleton("ProjectRed-1.12.2-4.9.4-Base.jar"),
        filename_skeleton("ProjectRed-1.12.2-4.9.4-Lighting.jar")
    );
    assert_eq!(
        filename_skeleton("Faithful 32x - 1.20.1.zip"),
        "faithful32x"
    );
    assert_eq!(
        filename_skeleton("Faithful 64x - 1.20.1.zip"),
        "faithful64x"
    );
    assert_ne!(
        filename_skeleton("Faithful 32x - 1.20.1.zip"),
        filename_skeleton("Faithful 64x - 1.20.1.zip")
    );
}
