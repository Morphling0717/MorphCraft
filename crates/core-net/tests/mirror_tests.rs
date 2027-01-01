use std::net::IpAddr;

use core_net::{
    MirrorPreference, NetClient, TENCENT_MAVEN_MIRROR, UpstreamPool, bmclapi_optifine_mc_version,
    build_candidate_urls, is_dns_resolved_ip_safe, is_lan_permitted_dns_ip_safe,
    is_safe_redirect_hop,
};
use core_types::NetworkProxyConfig;
use url::Url;

#[test]
fn enforces_all_five_non_rewrite_blacklists_and_mojang_rewrites() {
    let c = build_candidate_urls(
        "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json",
        MirrorPreference::SmartDomestic,
    );
    assert_eq!(c.len(), 2);
    assert_eq!(c[0].pool, UpstreamPool::Bmclapi);
    assert_eq!(
        c[0].url,
        "https://bmclapi2.bangbang93.com/mc/game/version_manifest_v2.json"
    );

    let a = build_candidate_urls(
        "https://resources.download.minecraft.net/ab/abcdef",
        MirrorPreference::SmartDomestic,
    );
    assert_eq!(a[0].url, "https://bmclapi2.bangbang93.com/assets/ab/abcdef");

    let nf_rel = build_candidate_urls(
        "https://maven.neoforged.net/releases/net/neoforged/neoforge/21.1.1/neoforge-21.1.1-installer.jar",
        MirrorPreference::SmartDomestic,
    );
    assert_eq!(
        nf_rel[0].url,
        "https://bmclapi2.bangbang93.com/maven/net/neoforged/neoforge/21.1.1/neoforge-21.1.1-installer.jar"
    );
    let nf_snap = build_candidate_urls(
        "https://maven.neoforged.net/snapshots/net/neoforged/test.jar",
        MirrorPreference::SmartDomestic,
    );
    assert_eq!(nf_snap.len(), 1);
    assert_eq!(nf_snap[0].pool, UpstreamPool::Official);

    let quilt = build_candidate_urls(
        "https://maven.quiltmc.org/repository/release/org/quiltmc/quilt-loader/0.26.0/quilt-loader-0.26.0.jar",
        MirrorPreference::SmartDomestic,
    );
    assert_eq!(quilt.len(), 1);
    assert_eq!(quilt[0].pool, UpstreamPool::Official);

    let lf = build_candidate_urls(
        "https://meta.legacyfabric.net/v2/versions/loader",
        MirrorPreference::SmartDomestic,
    );
    assert_eq!(lf.len(), 1);

    let mc = build_candidate_urls(
        "https://repo1.maven.org/maven2/org/ow2/asm/asm/9.7/asm-9.7.jar",
        MirrorPreference::SmartDomestic,
    );
    assert_eq!(mc[0].pool, UpstreamPool::MavenMirror);
    assert!(mc[0].url.starts_with(TENCENT_MAVEN_MIRROR));

    let mr_api = build_candidate_urls(
        "https://api.modrinth.com/v2/search?query=sodium",
        MirrorPreference::SmartDomestic,
    );
    assert_eq!(
        mr_api[0].url,
        "https://mod.mcimirror.top/modrinth/v2/search?query=sodium"
    );
    let mr_cdn = build_candidate_urls(
        "https://cdn.modrinth.com/data/AANobbMI/versions/1/sodium.jar",
        MirrorPreference::SmartDomestic,
    );
    assert_eq!(
        mr_cdn[0].url,
        "https://mod.mcimirror.top/data/AANobbMI/versions/1/sodium.jar"
    );

    let adopt = build_candidate_urls(
        "https://github.com/adoptium/temurin8-binaries/releases/download/jdk8u432-b06/OpenJDK8U-jre_x64_windows_hotspot_8u432b06.zip",
        MirrorPreference::SmartDomestic,
    );
    assert_eq!(adopt.len(), 2);
    assert_eq!(
        adopt[0].url,
        "https://mirrors.tuna.tsinghua.edu.cn/Adoptium/8/jre/x64/windows/OpenJDK8U-jre_x64_windows_hotspot_8u432b06.zip"
    );
    assert_eq!(bmclapi_optifine_mc_version("1.8"), "1.8.0");
    assert_eq!(bmclapi_optifine_mc_version("1.9"), "1.9.0");
}

#[test]
fn recognizes_pre_rewritten_bmclapi_urls_and_recovers_official_fallback() {
    let pre_rewritten = "https://bmclapi2.bangbang93.com/v1/packages/abc123/1.21.4.json";
    let smart = build_candidate_urls(pre_rewritten, MirrorPreference::SmartDomestic);
    assert_eq!(smart.len(), 2);
    assert_eq!(smart[0].pool, UpstreamPool::Bmclapi);
    assert_eq!(smart[0].url, pre_rewritten);
    assert_eq!(smart[1].pool, UpstreamPool::Official);
    assert_eq!(
        smart[1].url,
        "https://piston-meta.mojang.com/v1/packages/abc123/1.21.4.json"
    );

    let off_only = build_candidate_urls(pre_rewritten, MirrorPreference::OfficialOnly);
    assert_eq!(off_only.len(), 1);
    assert_eq!(off_only[0].pool, UpstreamPool::Official);
    assert_eq!(
        off_only[0].url,
        "https://piston-meta.mojang.com/v1/packages/abc123/1.21.4.json"
    );

    let off_first = build_candidate_urls(
        "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json",
        MirrorPreference::OfficialFirst,
    );
    assert_eq!(off_first.len(), 2);
    assert_eq!(off_first[0].pool, UpstreamPool::Official);
    assert_eq!(off_first[1].pool, UpstreamPool::Bmclapi);

    let net = NetClient::new(
        &NetworkProxyConfig::default(),
        MirrorPreference::SmartDomestic,
        8,
    )
    .expect("net");
    let net_clone = net.clone();
    assert_eq!(net.mirror_preference(), MirrorPreference::SmartDomestic);
    net.set_mirror_preference(MirrorPreference::OfficialFirst);
    assert_eq!(
        net_clone.mirror_preference(),
        MirrorPreference::OfficialFirst
    );
    net_clone.set_mirror_preference(MirrorPreference::OfficialOnly);
    assert_eq!(net.mirror_preference(), MirrorPreference::OfficialOnly);
}

#[test]
fn redirect_hop_and_public_vs_lan_dns_guards_defend_against_rfc1918_rebinding() {
    let lan = Url::parse("http://192.168.1.50/api").unwrap();
    let loopback = Url::parse("http://127.0.0.1:8080/secret").unwrap();
    let localhost = Url::parse("http://localhost:8080/secret").unwrap();
    let lan_same = Url::parse("http://192.168.1.50/v2/api").unwrap();
    let local_src = Url::parse("http://127.0.0.1:8080/a").unwrap();

    assert!(!is_safe_redirect_hop(&lan, &loopback));
    assert!(!is_safe_redirect_hop(&lan, &localhost));
    assert!(is_safe_redirect_hop(&lan, &lan_same));
    assert!(is_safe_redirect_hop(&local_src, &loopback));

    // Public download DNS resolver MUST block RFC1918 / CGNAT / ULA rebinding while allowing Clash Fake-IP
    assert!(!is_dns_resolved_ip_safe(
        "192.168.1.1".parse::<IpAddr>().unwrap()
    ));
    assert!(!is_dns_resolved_ip_safe(
        "10.0.0.8".parse::<IpAddr>().unwrap()
    ));
    assert!(!is_dns_resolved_ip_safe(
        "100.64.1.9".parse::<IpAddr>().unwrap()
    ));
    assert!(!is_dns_resolved_ip_safe(
        "fd12:3456::1".parse::<IpAddr>().unwrap()
    ));
    assert!(is_dns_resolved_ip_safe(
        "198.18.0.10".parse::<IpAddr>().unwrap()
    ));

    // LAN-permitted Yggdrasil DNS resolver allows campus/NAS RFC1918 while still blocking loopback & IMDS
    assert!(is_lan_permitted_dns_ip_safe(
        "192.168.1.50".parse::<IpAddr>().unwrap()
    ));
    assert!(!is_lan_permitted_dns_ip_safe(
        "127.0.0.1".parse::<IpAddr>().unwrap()
    ));
    assert!(!is_lan_permitted_dns_ip_safe(
        "169.254.169.254".parse::<IpAddr>().unwrap()
    ));
}
