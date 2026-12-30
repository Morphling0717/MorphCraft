mod common;

use std::fs;

use core_modplatform::{
    CurseForgeClient, MR_FABRIC_API_ID, MR_QFAPI_ID, ModrinthClient, PlatformSource,
    PlatformVersionDto, ResourceKind, compatible_loaders_for_instance, pick_best_version,
    resolve_resource_install_plan_with_clients,
};
use core_storage::import_local_paths_to_instance;
use core_types::SafeJsUint;

use common::{
    create_test_instance, setup_test_env, spawn_mock_http_server, write_synthetic_mod_jar_bytes,
};

#[tokio::test]
async fn dependency_resolver_breaks_cycles_caps_depth_20_and_enforces_four_dimensional_dedup() {
    let (dir, db, paths, net) = setup_test_env().await;
    let (inst, game_dir) = create_test_instance(&db, &paths, "inst_deps", "1.20.1", "fabric").await;

    let existing_jar = dir.path().join("ironchest-local.jar");
    fs::write(
        &existing_jar,
        write_synthetic_mod_jar_bytes("ironchest", "1.0.0", &["cloth-config2"], "local"),
    )
    .unwrap();
    import_local_paths_to_instance(
        &db,
        &paths,
        &inst,
        &game_dir,
        vec![existing_jar.display().to_string()],
        false,
        None,
    )
    .await
    .expect("import local jar");

    let (base_url, server_handle) = spawn_mock_http_server(|path| {
        let path_only = path.split('?').next().unwrap_or(path);
        if let Some(pid) = path_only
            .strip_prefix("/project/")
            .and_then(|rest| rest.strip_suffix("/version"))
        {
            let deps = match pid {
                "mod_b" => r#"[{"project_id":"mod_a","dependency_type":"required"}]"#.to_string(),
                p if p.starts_with("chain_") => {
                    let n: usize = p.strip_prefix("chain_").unwrap().parse().unwrap_or(99);
                    if n < 25 {
                        format!(
                            r#"[{{"project_id":"chain_{}","dependency_type":"required"}}]"#,
                            n + 1
                        )
                    } else {
                        "[]".to_string()
                    }
                }
                _ => "[]".to_string(),
            };
            let body = format!(
                r#"[{{"id":"ver_{pid}","project_id":"{pid}","name":"{pid} 1.0","version_number":"1.0.0","version_type":"release","date_published":"2026-01-01T00:00:00Z","downloads":100,"game_versions":["1.20.1"],"loaders":["fabric"],"files":[{{"filename":"{pid}-1.0.jar","url":"https://cdn.modrinth.com/data/{pid}/1.jar","size":1024,"primary":true,"hashes":{{}}}}],"dependencies":{deps}}}]"#
            );
            return (200, "application/json", body.into_bytes());
        }

        if let Some(pid) = path_only.strip_prefix("/project/") {
            let slug = match pid {
                "dep_ironchests" => "iron-chests",
                "dep_cloth" => "cloth-config2",
                other => other,
            };
            let body = format!(
                r#"{{"id":"{pid}","slug":"{slug}","title":"Project {pid}","description":"desc","project_type":"mod","downloads":50,"categories":["utility"],"loaders":["fabric"],"game_versions":["1.20.1"]}}"#
            );
            return (200, "application/json", body.into_bytes());
        }

        if path_only == "/version/ver_root" {
            let body = r#"{"id":"ver_root","project_id":"mod_a","name":"Root 1.0","version_number":"1.0.0","version_type":"release","date_published":"2026-01-01T00:00:00Z","downloads":500,"game_versions":["1.20.1"],"loaders":["fabric"],"files":[{"filename":"mod_a-1.0.jar","url":"https://cdn.modrinth.com/data/mod_a/1.jar","size":2048,"primary":true,"hashes":{}}],"dependencies":[{"project_id":"mod_b","dependency_type":"required"},{"project_id":"dep_ironchests","dependency_type":"required"},{"project_id":"dep_cloth","dependency_type":"required"},{"project_id":"chain_1","dependency_type":"required"}]}"#;
            return (200, "application/json", body.as_bytes().to_vec());
        }

        (404, "application/json", b"{}".to_vec())
    })
    .await;

    let mr = ModrinthClient::with_base_url(&net, &base_url);
    let cf = CurseForgeClient::new(&net, None);

    let graph = resolve_resource_install_plan_with_clients(
        &db,
        &mr,
        &cf,
        &inst.id,
        PlatformSource::Modrinth,
        ResourceKind::Mod,
        "mod_a",
        "ver_root",
        true,
    )
    .await
    .expect("resolve plan");

    server_handle.abort();

    assert_eq!(
        graph
            .plan
            .items
            .iter()
            .filter(|i| i.project_id == "mod_a")
            .count(),
        1
    );
    assert!(graph.plan.items.iter().any(|i| i.project_id == "mod_b"));
    assert!(!graph.plan.items.iter().any(|i| i.project_id == "chain_21"));
    assert!(graph.plan.warnings.iter().any(|w| w.contains("20 层")));

    let iron = graph
        .plan
        .items
        .iter()
        .find(|i| i.project_id == "dep_ironchests")
        .expect("dep_ironchests present");
    assert!(iron.already_installed);

    let cloth = graph
        .plan
        .items
        .iter()
        .find(|i| i.project_id == "dep_cloth")
        .expect("dep_cloth present");
    assert!(cloth.already_installed);
}

#[tokio::test]
async fn loader_compatibility_allows_neoforge_forge_only_on_1_20_1_and_swaps_quilt_fabric_api_with_fallback()
 {
    assert_eq!(
        compatible_loaders_for_instance("1.20.1", "neoforge"),
        vec!["neoforge", "forge"]
    );
    assert_eq!(
        compatible_loaders_for_instance("1.21.1", "neoforge"),
        vec!["neoforge"]
    );
    assert_eq!(
        compatible_loaders_for_instance("1.20.1", "quilt"),
        vec!["quilt", "fabric"]
    );

    let (_dir, db, paths, net) = setup_test_env().await;
    let (inst, _gdir) = create_test_instance(&db, &paths, "inst_quilt", "1.20.1", "quilt").await;

    let (base_url, server_handle) = spawn_mock_http_server(|path| {
        let path_only = path.split('?').next().unwrap_or(path);
        if path_only == format!("/project/{MR_QFAPI_ID}/version") {
            return (200, "application/json", b"[]".to_vec());
        }
        if path_only == format!("/project/{MR_FABRIC_API_ID}/version") {
            let body = format!(
                r#"[{{"id":"ver_fapi","project_id":"{MR_FABRIC_API_ID}","name":"Fabric API","version_number":"0.92.0","version_type":"release","date_published":"2026-01-01T00:00:00Z","downloads":999,"game_versions":["1.20.1"],"loaders":["fabric"],"files":[{{"filename":"fabric-api-0.92.0.jar","url":"https://cdn.modrinth.com/data/fapi/1.jar","size":100,"primary":true,"hashes":{{}}}}],"dependencies":[]}}]"#
            );
            return (200, "application/json", body.into_bytes());
        }
        if path_only == "/version/ver_quilt_root" {
            let body = format!(
                r#"{{"id":"ver_quilt_root","project_id":"qroot","name":"QRoot","version_number":"1.0","version_type":"release","date_published":"2026-01-01T00:00:00Z","downloads":10,"game_versions":["1.20.1"],"loaders":["fabric"],"files":[{{"filename":"qroot.jar","url":"https://cdn.modrinth.com/data/qroot/1.jar","size":100,"primary":true,"hashes":{{}}}}],"dependencies":[{{"project_id":"{MR_FABRIC_API_ID}","dependency_type":"required"}}]}}"#
            );
            return (200, "application/json", body.into_bytes());
        }
        if let Some(pid) = path_only.strip_prefix("/project/") {
            let body = format!(
                r#"{{"id":"{pid}","slug":"{pid}","title":"{pid}","description":"","project_type":"mod","downloads":10,"categories":[],"loaders":["fabric"],"game_versions":["1.20.1"]}}"#
            );
            return (200, "application/json", body.into_bytes());
        }
        (404, "application/json", b"{}".to_vec())
    })
    .await;

    let mr = ModrinthClient::with_base_url(&net, &base_url);
    let cf = CurseForgeClient::new(&net, None);
    let graph = resolve_resource_install_plan_with_clients(
        &db,
        &mr,
        &cf,
        &inst.id,
        PlatformSource::Modrinth,
        ResourceKind::Mod,
        "qroot",
        "ver_quilt_root",
        true,
    )
    .await
    .expect("quilt fallback");
    server_handle.abort();

    assert!(
        graph
            .plan
            .items
            .iter()
            .any(|i| i.project_id == MR_FABRIC_API_ID)
    );
    assert!(
        graph
            .plan
            .warnings
            .iter()
            .any(|w| w.contains("回退标准 Fabric API"))
    );
}

#[tokio::test]
async fn quilt_resolver_does_not_install_qfapi_when_fabric_api_already_installed() {
    let (dir, db, paths, net) = setup_test_env().await;
    let (inst, game_dir) =
        create_test_instance(&db, &paths, "inst_quilt_fapi", "1.20.1", "quilt").await;

    let fapi_jar = dir.path().join("fabric-api-0.92.0.jar");
    fs::write(
        &fapi_jar,
        write_synthetic_mod_jar_bytes("fabric-api", "0.92.0", &["fabric"], "fapi"),
    )
    .unwrap();
    import_local_paths_to_instance(
        &db,
        &paths,
        &inst,
        &game_dir,
        vec![fapi_jar.display().to_string()],
        false,
        None,
    )
    .await
    .unwrap();

    let (base_url, server_handle) = spawn_mock_http_server(|path| {
        let path_only = path.split('?').next().unwrap_or(path);
        if path_only == "/version/ver_root_q" {
            let body = format!(
                r#"{{"id":"ver_root_q","project_id":"qmod","name":"QMod","version_number":"1.0","version_type":"release","date_published":"2026-01-01T00:00:00Z","downloads":10,"game_versions":["1.20.1"],"loaders":["fabric"],"files":[{{"filename":"qmod.jar","url":"https://cdn.modrinth.com/data/qmod/1.jar","size":100,"primary":true,"hashes":{{}}}}],"dependencies":[{{"project_id":"{MR_FABRIC_API_ID}","dependency_type":"required"}}]}}"#
            );
            return (200, "application/json", body.into_bytes());
        }
        if path_only == format!("/project/{MR_FABRIC_API_ID}/version") {
            let body = format!(
                r#"[{{"id":"ver_fapi","project_id":"{MR_FABRIC_API_ID}","name":"Fabric API","version_number":"0.92.0","version_type":"release","date_published":"2026-01-01T00:00:00Z","downloads":999,"game_versions":["1.20.1"],"loaders":["fabric"],"files":[{{"filename":"fabric-api-0.92.0.jar","url":"https://cdn.modrinth.com/data/fapi/1.jar","size":100,"primary":true,"hashes":{{}}}}],"dependencies":[]}}]"#
            );
            return (200, "application/json", body.into_bytes());
        }
        if let Some(pid) = path_only.strip_prefix("/project/") {
            let slug = if pid == MR_FABRIC_API_ID {
                "fabric-api"
            } else {
                pid
            };
            let body = format!(
                r#"{{"id":"{pid}","slug":"{slug}","title":"{pid}","description":"","project_type":"mod","downloads":10,"categories":[],"loaders":["fabric"],"game_versions":["1.20.1"]}}"#
            );
            return (200, "application/json", body.into_bytes());
        }
        (404, "application/json", b"{}".to_vec())
    })
    .await;

    let mr = ModrinthClient::with_base_url(&net, &base_url);
    let cf = CurseForgeClient::new(&net, None);
    let graph = resolve_resource_install_plan_with_clients(
        &db,
        &mr,
        &cf,
        &inst.id,
        PlatformSource::Modrinth,
        ResourceKind::Mod,
        "qmod",
        "ver_root_q",
        true,
    )
    .await
    .unwrap();
    server_handle.abort();

    assert!(!graph.plan.items.iter().any(|i| i.project_id == MR_QFAPI_ID));
    let fapi_item = graph
        .plan
        .items
        .iter()
        .find(|i| i.project_id == MR_FABRIC_API_ID)
        .expect("fabric api dep item");
    assert!(fapi_item.already_installed);
}

#[test]
fn pick_best_version_prefers_primary_loader_and_release_channel_over_beta() {
    let v_forge_rel = PlatformVersionDto {
        platform: PlatformSource::Modrinth,
        project_id: "p".into(),
        version_id: "v1".into(),
        version_number: "1.0".into(),
        name: "Forge Release".into(),
        release_channel: "release".into(),
        published_at: "2026-12-01T00:00:00Z".into(),
        mc_versions: vec!["1.20.1".into()],
        loaders: vec!["forge".into()],
        files: vec![],
        dependencies: vec![],
        download_count: SafeJsUint::new_saturating(10),
    };
    let v_neo_beta = PlatformVersionDto {
        version_id: "v2".into(),
        release_channel: "beta".into(),
        loaders: vec!["neoforge".into()],
        published_at: "2026-12-10T00:00:00Z".into(),
        ..v_forge_rel.clone()
    };
    let v_neo_rel = PlatformVersionDto {
        version_id: "v3".into(),
        release_channel: "release".into(),
        loaders: vec!["neoforge".into()],
        published_at: "2026-12-05T00:00:00Z".into(),
        ..v_forge_rel.clone()
    };

    let picked = pick_best_version(
        vec![v_forge_rel, v_neo_beta, v_neo_rel],
        &["neoforge".into(), "forge".into()],
    )
    .expect("picked");
    assert_eq!(picked.version_id, "v3");
}
