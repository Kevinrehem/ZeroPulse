//! Integration tests TP-01..TP-03 and TE-01..TE-03 for `zeropulse-server` & `zeropulse-net`.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;
use zeropulse_core::{
    DeviceIdentity, EphemeralHandshake, Frame, HandshakeMessage, HandshakeRole, InputEvent,
    MessageType, ProtocolMessage,
};
use zeropulse_net::{
    discover_reflexive_addr, hex_decode_16, punch_hole, RelayClient, RelayPacket, SignalingClient,
    SignalingMessage, NetError,
};
use zeropulse_server::{start_server, IpRateLimiter, ServerConfig};

fn test_config(rate_limit_per_sec: u32) -> ServerConfig {
    ServerConfig {
        signaling_bind: "127.0.0.1:0".parse().unwrap(),
        relay_bind: "127.0.0.1:0".parse().unwrap(),
        relay_port: 0,
        relay_secret: b"test-relay-secret-32-bytes-long!".to_vec(),
        tls_cert_path: None,
        tls_key_path: None,
        max_ws_msg_bytes: 65_536,
        max_udp_bytes: 1500,
        rate_limit_per_sec,
    }
}

// TP-01: Sinalização + descoberta STUN local
#[tokio::test]
async fn tp01_signaling_and_local_stun_discovery() {
    let srv = start_server(test_config(200)).await.expect("start server");
    let ws_url = format!("ws://{}", srv.signaling_addr);

    let mut host_sig = SignalingClient::connect(&ws_url, "host-peer-01".to_owned())
        .await
        .expect("host connect");
    let mut client_sig = SignalingClient::connect(&ws_url, "client-peer-01".to_owned())
        .await
        .expect("client connect");

    let udp = UdpSocket::bind("127.0.0.1:0").await.expect("bind udp");
    let reflexive = discover_reflexive_addr(&udp, srv.relay_addr, Duration::from_secs(2))
        .await
        .expect("stun discovery");
    assert_eq!(reflexive, udp.local_addr().unwrap());

    client_sig
        .send(&SignalingMessage::IceCandidate {
            from: "client-peer-01".to_owned(),
            to: "host-peer-01".to_owned(),
            candidate: reflexive,
        })
        .await
        .expect("send candidate");

    let received = host_sig.recv().await.expect("recv").expect("msg");
    assert_eq!(
        received,
        SignalingMessage::IceCandidate {
            from: "client-peer-01".to_owned(),
            to: "host-peer-01".to_owned(),
            candidate: reflexive,
        }
    );

    srv.shutdown();
}

// TP-02: Conexão P2P direta loopback + troca de mensagens E2EE
#[tokio::test]
async fn tp02_direct_loopback_p2p_with_e2ee() {
    let sock_a = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let sock_b = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let addr_a = sock_a.local_addr().unwrap();
    let addr_b = sock_b.local_addr().unwrap();

    let sock_a_clone = Arc::clone(&sock_a);
    let sock_b_clone = Arc::clone(&sock_b);

    let cands_a = [addr_b];
    let cands_b = [addr_a];
    let (res_a, res_b) = tokio::join!(
        punch_hole(&sock_a_clone, &cands_a, Duration::from_secs(2)),
        punch_hole(&sock_b_clone, &cands_b, Duration::from_secs(2))
    );
    assert_eq!(res_a.expect("punch A"), addr_b);
    assert_eq!(res_b.expect("punch B"), addr_a);

    // E2EE handshake + AEAD message over direct P2P sockets
    let id_a = DeviceIdentity::generate();
    let id_b = DeviceIdentity::generate();
    let hs_a = EphemeralHandshake::new(&id_a);
    let hs_b = EphemeralHandshake::new(&id_b);

    let init_wire = Frame::new(MessageType::HandshakeInit, hs_a.message().to_bytes().to_vec())
        .unwrap()
        .encode()
        .unwrap();
    sock_a.send_to(&init_wire, addr_b).await.unwrap();

    let mut buf = [0u8; 1500];
    let n = loop {
        let (n, _) = sock_b.recv_from(&mut buf).await.unwrap();
        if !buf[..n].starts_with(b"ZSTN") {
            break n;
        }
    };
    let decoded_init = Frame::decode(&buf[..n]).unwrap();
    let msg_a = HandshakeMessage::from_bytes(&decoded_init.payload).unwrap();

    let resp_wire = Frame::new(
        MessageType::HandshakeResponse,
        hs_b.message().to_bytes().to_vec(),
    )
    .unwrap()
    .encode()
    .unwrap();
    sock_b.send_to(&resp_wire, addr_a).await.unwrap();

    let n2 = loop {
        let (n, _) = sock_a.recv_from(&mut buf).await.unwrap();
        if !buf[..n].starts_with(b"ZSTN") {
            break n;
        }
    };
    let decoded_resp = Frame::decode(&buf[..n2]).unwrap();
    let msg_b = HandshakeMessage::from_bytes(&decoded_resp.payload).unwrap();

    let (_, mut cipher_a) = hs_a.finish(&msg_b, HandshakeRole::Initiator).unwrap();
    let (_, mut cipher_b) = hs_b.finish(&msg_a, HandshakeRole::Responder).unwrap();

    let input_wire = ProtocolMessage::Input(InputEvent::MouseMove { x: 100, y: 200 })
        .to_frame()
        .unwrap()
        .encode()
        .unwrap();
    let encrypted = cipher_a.encrypt(b"p2p", &input_wire).unwrap();
    sock_a.send_to(&encrypted, addr_b).await.unwrap();

    let (n3, _) = sock_b.recv_from(&mut buf).await.unwrap();
    let decrypted = cipher_b.decrypt(b"p2p", &buf[..n3]).unwrap();
    let frame = Frame::decode(&decrypted).unwrap();
    assert_eq!(
        ProtocolMessage::from_frame(&frame).unwrap(),
        ProtocolMessage::Input(InputEvent::MouseMove { x: 100, y: 200 })
    );
}

// TP-03: Fallback automático para Relay quando P2P bloqueado
#[tokio::test]
async fn tp03_automatic_relay_fallback_with_opaque_e2ee() {
    let srv = start_server(test_config(200)).await.expect("start server");
    let ws_url = format!("ws://{}", srv.signaling_addr);

    let mut host_sig = SignalingClient::connect(&ws_url, "host-relay-01".to_owned())
        .await
        .unwrap();
    let mut client_sig = SignalingClient::connect(&ws_url, "client-relay-01".to_owned())
        .await
        .unwrap();

    // Simulate blocked P2P candidate (unreachable port) timing out
    let blocked_sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let unreachable: SocketAddr = "127.0.0.1:9".parse().unwrap();
    let punch_res = punch_hole(&blocked_sock, &[unreachable], Duration::from_millis(150)).await;
    assert!(matches!(punch_res, Err(NetError::HolePunchTimeout)));

    // Fallback: request Relay allocation tokens
    client_sig
        .send(&SignalingMessage::RelayTokenRequest {
            peer_id: "client-relay-01".to_owned(),
            target_peer_id: "host-relay-01".to_owned(),
        })
        .await
        .unwrap();

    let client_tok = match client_sig.recv().await.unwrap().unwrap() {
        SignalingMessage::RelayTokenResponse {
            allocation_id,
            hmac_tag,
            ..
        } => (
            hex_decode_16(&allocation_id).unwrap(),
            hex_decode_16(&hmac_tag).unwrap(),
        ),
        other => panic!("unexpected client msg: {other:?}"),
    };

    let host_tok = match host_sig.recv().await.unwrap().unwrap() {
        SignalingMessage::RelayTokenResponse {
            allocation_id,
            hmac_tag,
            ..
        } => (
            hex_decode_16(&allocation_id).unwrap(),
            hex_decode_16(&hmac_tag).unwrap(),
        ),
        other => panic!("unexpected host msg: {other:?}"),
    };

    let sock_c = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let sock_h = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());

    let relay_c = RelayClient::new(sock_c, srv.relay_addr, client_tok.0, client_tok.1);
    let relay_h = RelayClient::new(sock_h, srv.relay_addr, host_tok.0, host_tok.1);

    relay_c.register_allocation().await.unwrap();
    relay_h.register_allocation().await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;

    // E2EE payload sent through Relay
    let id_c = DeviceIdentity::generate();
    let id_h = DeviceIdentity::generate();
    let hs_c = EphemeralHandshake::new(&id_c);
    let hs_h = EphemeralHandshake::new(&id_h);
    let (_, mut cipher_c) = hs_c.finish(hs_h.message(), HandshakeRole::Initiator).unwrap();
    let (_, mut cipher_h) = hs_h.finish(hs_c.message(), HandshakeRole::Responder).unwrap();

    let secret_payload = cipher_c.encrypt(b"relay", b"opaque-e2ee-data").unwrap();
    relay_c.send_opaque(&secret_payload).await.unwrap();

    let forwarded = tokio::time::timeout(Duration::from_secs(2), relay_h.recv_opaque())
        .await
        .expect("relay recv timeout")
        .expect("relay recv");
    let plaintext = cipher_h.decrypt(b"relay", &forwarded).unwrap();
    assert_eq!(plaintext, b"opaque-e2ee-data");

    srv.shutdown();
}

// TE-01: Flood de mensagens de sinalização / datagramas inválidos
#[tokio::test]
async fn te01_rate_limiter_rejects_flood_without_crash() {
    let mut rl = IpRateLimiter::new(5);
    let ip = "127.0.0.1".parse().unwrap();
    let t0 = Instant::now();

    for _ in 0..5 {
        assert!(rl.check_and_increment(ip, t0));
    }
    assert!(!rl.check_and_increment(ip, t0));
    assert!(rl.check_and_increment(ip, t0 + Duration::from_secs(2)));
}

// TE-02: Peer desconecta abruptamente durante negociação
#[tokio::test]
async fn te02_abrupt_disconnect_cleans_up_peer() {
    let srv = start_server(test_config(200)).await.expect("start server");
    let ws_url = format!("ws://{}", srv.signaling_addr);

    {
        let _temp_peer = SignalingClient::connect(&ws_url, "ephemeral-peer".to_owned())
            .await
            .unwrap();
        // Dropped abruptly without close frame
    }
    tokio::time::sleep(Duration::from_millis(50)).await;

    // Another peer querying the disconnected peer gets a clean Error, not a hang/crash
    let mut observer = SignalingClient::connect(&ws_url, "observer-peer".to_owned())
        .await
        .unwrap();
    observer
        .send(&SignalingMessage::Offer {
            from: "observer-peer".to_owned(),
            to: "ephemeral-peer".to_owned(),
            sdp: "v=0".to_owned(),
        })
        .await
        .unwrap();

    let resp = observer.recv().await.unwrap().unwrap();
    assert!(matches!(resp, SignalingMessage::Error { .. }));

    srv.shutdown();
}

// TE-03: Pacote Relay sem token de alocação válido
#[tokio::test]
async fn te03_invalid_relay_token_dropped_immediately() {
    let srv = start_server(test_config(200)).await.expect("start server");
    let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();

    let forged = RelayPacket {
        allocation_id: [0xAA; 16],
        hmac_tag: [0xBB; 16],
        payload: b"forged-payload".to_vec(),
    };
    sock.send_to(&forged.encode(), srv.relay_addr).await.unwrap();

    let mut buf = [0u8; 256];
    let res = tokio::time::timeout(Duration::from_millis(150), sock.recv_from(&mut buf)).await;
    assert!(res.is_err(), "forged relay packet must be silently dropped");

    srv.shutdown();
}
