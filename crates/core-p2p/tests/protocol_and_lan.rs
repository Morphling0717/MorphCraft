use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use core_launcher::{RedactionContext, redact_log_five_layers};
use core_p2p::{
    EasyTierRoleConfig, HostMcGate, KIND_PING, PeerConnectionKind, PlayerPingPayload,
    STATUS_BAD_REQUEST, ScaffoldingClient, ScaffoldingPlayerProfile, ScaffoldingServer,
    ScaffoldingServerState, build_easytier_toml, filter_detected_lan_beacon,
    find_scaffolding_host_peer, format_lan_beacon, generate_room_code,
    nodes::is_safe_remote_community_node_url, parse_easytier_peers_output, parse_lan_beacon,
    parse_room_code,
};
use dashmap::DashSet;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[test]
fn room_code_mod7_hmcl_vector_and_log_redaction() {
    let parsed = parse_room_code("U/YNZE-U61D-2206-HXRG").expect("HMCL vector must validate");
    assert_eq!(parsed.canonical, "U/YNZE-U61D-2206-HXRG");
    assert_eq!(parsed.network_name, "scaffolding-mc-YNZE-U61D");
    assert_eq!(parsed.network_secret, "2206-HXRG");

    let from_chat = parse_room_code("快进房联机：u/ynze－u61d—2206–hxrg 密码就这个！")
        .expect("tolerant chat extraction");
    assert_eq!(from_chat, parsed);

    assert!(parse_room_code("U/YNZE-U61D-2206-HXRK").is_err());
    assert!(parse_room_code("U/XNZE-U61D-2206-HXRG").is_err());
    assert!(parse_room_code("U/INZE-U61D-2206-HXRG").is_err());
    assert!(parse_room_code("U/ONZE-U61D-2206-HXRG").is_err());
    assert!(parse_room_code("X/YNZE-U61D-2206-HXRG").is_err());

    for _ in 0..100 {
        let generated = generate_room_code();
        assert_eq!(generated.canonical.len(), 21);
        assert!(generated.canonical.starts_with("U/"));
        assert!(!generated.canonical.contains('I'));
        assert!(!generated.canonical.contains('O'));
        let reparsed = parse_room_code(&generated.canonical).expect("generated code must verify");
        assert_eq!(reparsed, generated);
    }

    let res = redact_log_five_layers(
        "Joined room U/YNZE-U61D-2206-HXRG with --network-secret 2206-HXRG and network_secret = \"ABCD-1234\"",
        &RedactionContext::default(),
    );
    let scrubbed = res.sanitized_text;
    assert!(!scrubbed.contains("YNZE-U61D-2206-HXRG"));
    assert!(!scrubbed.contains("2206-HXRG"));
    assert!(!scrubbed.contains("ABCD-1234"));
    assert!(scrubbed.contains("<REDACTED_ROOM_CODE>"));
    assert!(scrubbed.contains("<REDACTED_TOKEN>"));
}

#[tokio::test]
async fn scaffolding_dual_mode_negotiation_dynamic_mc_gate_anti_spoof_and_oversized_frame_guard() {
    let gate = HostMcGate::start().await.expect("start gate");
    let host_prof = ScaffoldingPlayerProfile {
        name: "SteveHost".to_string(),
        machine_id: "host-machine-1".to_string(),
        vendor: "MorphCraft 0.1.0".to_string(),
        kind: "HOST".to_string(),
        easytier_id: Some("1001".to_string()),
    };
    let state = Arc::new(
        ScaffoldingServerState::new(host_prof, gate.gate_port())
            .with_grace_period(Duration::from_millis(120)),
    );
    let server = ScaffoldingServer::start(state.clone())
        .await
        .expect("start scaffolding server");

    let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, server.port()))
        .await
        .unwrap();
    let mut client = ScaffoldingClient::new(stream);
    assert_eq!(client.ping(b"hello-mc").await.unwrap(), b"hello-mc");
    assert!(client.negotiate_protocols().await.unwrap().is_empty());
    assert_eq!(client.get_server_port().await.unwrap(), None);

    // Spoofing Host's own machine_id MUST be ignored
    client
        .send_player_ping(&PlayerPingPayload {
            name: "FakeHostSpoofer".to_string(),
            machine_id: "host-machine-1".to_string(),
            easytier_id: Some("9999".to_string()),
            vendor: "Evil".to_string(),
        })
        .await
        .unwrap();
    assert_eq!(client.get_player_profiles().await.unwrap().len(), 1);

    client
        .send_player_ping(&PlayerPingPayload {
            name: "AlexGuest".to_string(),
            machine_id: "guest-1".to_string(),
            easytier_id: Some("2002".to_string()),
            vendor: "HMCL 3.6".to_string(),
        })
        .await
        .unwrap();
    let profiles = client.get_player_profiles().await.unwrap();
    assert_eq!(profiles.len(), 2);
    assert!(
        profiles
            .iter()
            .any(|p| p.name == "AlexGuest" && p.kind == "GUEST")
    );

    tokio::time::sleep(Duration::from_millis(180)).await;
    let pruned = client.get_player_profiles().await.unwrap();
    assert_eq!(pruned.len(), 1);

    let world_a = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let world_a_port = world_a.local_addr().unwrap().port();
    tokio::spawn(async move {
        if let Ok((mut s, _)) = world_a.accept().await {
            let mut buf = [0u8; 32];
            if let Ok(n) = s.read(&mut buf).await {
                let mut reply = b"WORLD_A:".to_vec();
                reply.extend_from_slice(&buf[..n]);
                let _ = s.write_all(&reply).await;
            }
        }
    });
    gate.set_target_mc_port(Some(world_a_port));
    state.set_mc_lan_active_port(Some(world_a_port));

    let advertised = client.get_server_port().await.unwrap();
    assert_eq!(advertised, Some(gate.gate_port()));

    let mut mc_conn = TcpStream::connect((Ipv4Addr::LOCALHOST, gate.gate_port()))
        .await
        .unwrap();
    mc_conn.write_all(b"ping1").await.unwrap();
    let mut reply = vec![0u8; 13];
    mc_conn.read_exact(&mut reply).await.unwrap();
    assert_eq!(&reply, b"WORLD_A:ping1");

    let world_b = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let world_b_port = world_b.local_addr().unwrap().port();
    tokio::spawn(async move {
        if let Ok((mut s, _)) = world_b.accept().await {
            let mut buf = [0u8; 32];
            if let Ok(n) = s.read(&mut buf).await {
                let mut reply = b"WORLD_B:".to_vec();
                reply.extend_from_slice(&buf[..n]);
                let _ = s.write_all(&reply).await;
            }
        }
    });
    gate.set_target_mc_port(Some(world_b_port));
    state.set_mc_lan_active_port(Some(world_b_port));

    let mut mc_conn_b = TcpStream::connect((Ipv4Addr::LOCALHOST, gate.gate_port()))
        .await
        .unwrap();
    mc_conn_b.write_all(b"ping2").await.unwrap();
    let mut reply_b = vec![0u8; 13];
    mc_conn_b.read_exact(&mut reply_b).await.unwrap();
    assert_eq!(&reply_b, b"WORLD_B:ping2");

    let mut raw_stream = TcpStream::connect((Ipv4Addr::LOCALHOST, server.port()))
        .await
        .unwrap();
    let kind_bytes = KIND_PING.as_bytes();
    let mut malicious_hdr = Vec::new();
    malicious_hdr.push(kind_bytes.len() as u8);
    malicious_hdr.extend_from_slice(kind_bytes);
    malicious_hdr.extend_from_slice(&(128 * 1024u32).to_be_bytes());
    raw_stream.write_all(&malicious_hdr).await.unwrap();
    let mut resp_hdr = [0u8; 5];
    raw_stream.read_exact(&mut resp_hdr).await.unwrap();
    assert_eq!(resp_hdr[0], STATUS_BAD_REQUEST);
}

#[test]
fn lan_beacon_tag_sanitization_remote_node_filter_and_easytier_peer_parser() {
    let w1 = parse_lan_beacon("[MOTD][/MOTD][AD]25565[/AD]").expect("empty motd");
    assert_eq!(w1.motd, "");
    assert_eq!(w1.port, 25565);

    let w2 =
        parse_lan_beacon("[MOTD]史蒂夫的\n冒险世界[/MOTD][AD]51234[/AD]").expect("cjk multiline");
    assert_eq!(w2.motd, "史蒂夫的\n冒险世界");
    assert_eq!(w2.port, 51234);

    assert!(parse_lan_beacon("[MOTD]bad[/MOTD][AD]0[/AD]").is_none());
    assert!(parse_lan_beacon("[MOTD]bad[/MOTD][AD]99999[/AD]").is_none());

    // Spoofed `[/MOTD][AD]1337[/AD]` inside host display name MUST NOT hijack local_port!
    let injected = format_lan_beacon("Evil[/MOTD][AD]1337[/AD]", 51234);
    let parsed_inj = parse_lan_beacon(&injected).expect("sanitized beacon must parse");
    assert_eq!(parsed_inj.port, 51234);

    // Remote community node URL filter rejects loopback / link-local / private literals
    assert!(is_safe_remote_community_node_url(
        "tcp://public.easytier.top:11010"
    ));
    assert!(!is_safe_remote_community_node_url("tcp://127.0.0.1:11010"));
    assert!(!is_safe_remote_community_node_url("tcp://localhost:11010"));
    assert!(!is_safe_remote_community_node_url(
        "tcp://169.254.169.254:80"
    ));
    assert!(!is_safe_remote_community_node_url("tcp://[::1]:11010"));

    let active_proxies = DashSet::new();
    active_proxies.insert(51234);
    let self_packet = format_lan_beacon("MorphCraft · Host", 51234);
    assert!(filter_detected_lan_beacon(&self_packet, &active_proxies).is_none());
    let real_lan = format_lan_beacon("Real Host World", 54321);
    assert_eq!(
        filter_detected_lan_beacon(&real_lan, &active_proxies)
            .unwrap()
            .port,
        54321
    );

    let code = parse_room_code("U/YNZE-U61D-2206-HXRG").unwrap();
    let host_toml = build_easytier_toml(
        &code,
        &EasyTierRoleConfig::Host {
            scaffolding_port: 49101,
            mc_gate_port: 49102,
        },
        15888,
        &["tcp://public.easytier.cn:11010".to_string()],
    )
    .unwrap();
    let parsed_host: toml::Value = toml::from_str(&host_toml).unwrap();
    assert_eq!(
        parsed_host["hostname"].as_str(),
        Some("scaffolding-mc-server-49101")
    );
    assert_eq!(parsed_host["flags"]["no_tun"].as_bool(), Some(true));
    assert_eq!(parsed_host["flags"]["use_smoltcp"].as_bool(), Some(true));
    assert_eq!(parsed_host["tcp_whitelist"].as_array().unwrap().len(), 2);
    assert!(parsed_host["udp_whitelist"].as_array().unwrap().is_empty());

    let guest_toml = build_easytier_toml(
        &code,
        &EasyTierRoleConfig::Guest { socks5_port: 49200 },
        15889,
        &[],
    )
    .unwrap();
    let parsed_guest: toml::Value = toml::from_str(&guest_toml).unwrap();
    assert_eq!(parsed_guest["dhcp"].as_bool(), Some(true));
    assert_eq!(
        parsed_guest["socks5_proxy"].as_str(),
        Some("socks5://127.0.0.1:49200")
    );
    assert!(parsed_guest["tcp_whitelist"].as_array().unwrap().is_empty());

    let json_peers = r#"[
      {"cidr":"10.144.144.2/24","ipv4":"10.144.144.2","hostname":"morphcraft-guest-1","cost":"Local","lat_ms":"-","loss_rate":"-","tunnel_proto":"-","nat_type":"PortRestricted","id":"2002","version":"2.7.2"},
      {"cidr":"10.144.144.1/24","ipv4":"10.144.144.1","hostname":"scaffolding-mc-server-49101","cost":"p2p","lat_ms":"14.60","loss_rate":"0.0%","tunnel_proto":"udp","nat_type":"FullCone","id":"1001","version":"2.7.2"}
    ]"#;
    let peers = parse_easytier_peers_output(json_peers).unwrap();
    assert_eq!(peers.len(), 2);
    let host_ep = find_scaffolding_host_peer(&peers).expect("must find scaffolding host");
    assert_eq!(host_ep.host_ipv4, "10.144.144.1");
    assert_eq!(host_ep.scaffolding_port, 49101);
    assert_eq!(host_ep.connection_kind, PeerConnectionKind::Direct);
    assert_eq!(host_ep.rtt_ms, Some(15));
}
