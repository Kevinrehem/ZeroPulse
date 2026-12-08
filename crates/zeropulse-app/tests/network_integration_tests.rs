use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;
use zeropulse_app::network::{NetCommand, NetEvent, NetworkWorker};
use zeropulse_app::session::{
    format_numeric_device_id, normalize_peer_id, AppConfig, SessionController,
};
use zeropulse_codec::{OpenH264Decoder, OpenH264Encoder};
use zeropulse_core::{
    CapturedFrame, ControlMessage, DeviceIdentity, EphemeralHandshake, Frame, HandshakeMessage,
    HandshakeRole, MessageType, ProtocolMessage, SessionMode, SessionState, Transport,
    VideoEncoder,
};
use zeropulse_net::{validate_peer_id, NetworkTransport, TransportMode};

#[test]
fn numeric_id_formatting_and_validation() {
    let id = DeviceIdentity::generate();
    let (wire, display) = format_numeric_device_id(&id.device_id());
    assert_eq!(wire.len(), 10);
    assert!(validate_peer_id(&wire));
    assert_eq!(normalize_peer_id(&display), wire);
    assert!(!validate_peer_id("12"));
    assert!(!validate_peer_id("bad peer!"));
}

#[test]
fn network_worker_validates_commands_and_urls() {
    let identity = Arc::new(DeviceIdentity::generate());
    let (wire_id, _) = format_numeric_device_id(&identity.device_id());
    let cfg = AppConfig {
        signaling_url: "http://invalid-scheme.local:8089".to_owned(),
        relay_addr: "127.0.0.1:3478".to_owned(),
        download_dir: std::env::temp_dir(),
        ..Default::default()
    };

    let worker = NetworkWorker::spawn(identity, wire_id, cfg).expect("spawn worker");
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut got_url_error = false;
    while Instant::now() < deadline {
        if let Some(NetEvent::Error(msg)) = worker.try_recv() {
            if msg.contains("ws://") {
                got_url_error = true;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(got_url_error, "expected invalid signaling URL error");

    worker.send(NetCommand::Disconnect);
    let mut ctrl = SessionController::new(SessionMode::AdHoc, 1);
    ctrl.begin_handshake().expect("handshake");
    ctrl.reset(SessionMode::AdHoc);
    assert_eq!(ctrl.state(), SessionState::Idle);
}

#[test]
fn direct_p2p_network_transport_e2ee_handshake() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    let (sock_a, addr_a, sock_b, addr_b): (Arc<UdpSocket>, SocketAddr, Arc<UdpSocket>, SocketAddr) =
        rt.block_on(async {
            let sa = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("bind a"));
            let sb = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("bind b"));
            let aa = sa.local_addr().expect("addr a");
            let ab = sb.local_addr().expect("addr b");
            (sa, aa, sb, ab)
        });

    let id_a = Arc::new(DeviceIdentity::generate());
    let id_b = Arc::new(DeviceIdentity::generate());
    let handle_a = rt.handle().clone();
    let handle_b = rt.handle().clone();

    let t_a = std::thread::spawn(move || {
        let mut transport = NetworkTransport::new(
            TransportMode::DirectP2P {
                socket: sock_a,
                peer_addr: addr_b,
            },
            handle_a,
        );
        let hs = EphemeralHandshake::new(&id_a);
        let frame = Frame::new(MessageType::HandshakeInit, hs.message().to_bytes().to_vec())
            .expect("frame")
            .encode()
            .expect("encode");
        transport.send_bytes(&frame).expect("send a");

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if let Some(raw) = transport.recv_bytes().expect("recv a") {
                let f = Frame::decode(&raw).expect("decode a");
                let peer_msg = HandshakeMessage::from_bytes(&f.payload).expect("msg a");
                let (_vk, mut cipher) = hs
                    .finish(&peer_msg, HandshakeRole::Initiator)
                    .expect("finish a");
                let ct = cipher.encrypt(b"aad", b"hello-zeropulse").expect("encrypt");
                return ct;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("initiator timed out");
    });

    let t_b = std::thread::spawn(move || {
        let mut transport = NetworkTransport::new(
            TransportMode::DirectP2P {
                socket: sock_b,
                peer_addr: addr_a,
            },
            handle_b,
        );
        let hs = EphemeralHandshake::new(&id_b);
        let frame = Frame::new(
            MessageType::HandshakeResponse,
            hs.message().to_bytes().to_vec(),
        )
        .expect("frame")
        .encode()
        .expect("encode");
        transport.send_bytes(&frame).expect("send b");

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if let Some(raw) = transport.recv_bytes().expect("recv b") {
                let f = Frame::decode(&raw).expect("decode b");
                let peer_msg = HandshakeMessage::from_bytes(&f.payload).expect("msg b");
                let (_vk, cipher) = hs
                    .finish(&peer_msg, HandshakeRole::Responder)
                    .expect("finish b");
                return cipher;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("responder timed out");
    });

    let ct = t_a.join().expect("join a");
    let mut cipher_b = t_b.join().expect("join b");
    let pt = cipher_b.decrypt(b"aad", &ct).expect("decrypt");
    assert_eq!(pt, b"hello-zeropulse");
}

#[test]
fn openh264_encode_decode_roundtrip() {
    let mut encoder = OpenH264Encoder::new(1_000_000).expect("encoder");
    let mut decoder = OpenH264Decoder::new().expect("decoder");

    let width = 64u32;
    let height = 64u32;
    let mut data = vec![0u8; (width * height * 4) as usize];
    for px in data.as_chunks_mut::<4>().0 {
        px[0] = 40;
        px[1] = 120;
        px[2] = 200;
        px[3] = 255;
    }

    let frame = CapturedFrame {
        width,
        height,
        stride: width * 4,
        timestamp_us: 1000,
        data,
    };
    let chunk = encoder.encode(&frame).expect("encode");
    assert!(!chunk.data.is_empty());

    let decoded = decoder
        .decode_packet(&chunk.data, chunk.timestamp_us)
        .expect("decode");
    let decoded_frame = decoded.expect("expected decoded frame");
    assert_eq!(decoded_frame.width, width);
    assert_eq!(decoded_frame.height, height);
}

#[test]
fn protocol_monitor_count_and_disconnect_frame_roundtrip() {
    let msg = ProtocolMessage::Control(ControlMessage::MonitorCount { count: 3 });
    let encoded = msg.to_frame().expect("to_frame").encode().expect("encode");
    let decoded = ProtocolMessage::from_frame(&Frame::decode(&encoded).expect("decode"))
        .expect("from_frame");
    assert!(matches!(
        decoded,
        ProtocolMessage::Control(ControlMessage::MonitorCount { count: 3 })
    ));

    let disc = ProtocolMessage::Control(ControlMessage::Disconnect { reason_code: 0 });
    let disc_bytes = disc.to_frame().expect("to_frame").encode().expect("encode");
    let disc_dec = ProtocolMessage::from_frame(&Frame::decode(&disc_bytes).expect("decode"))
        .expect("from_frame");
    assert!(matches!(
        disc_dec,
        ProtocolMessage::Control(ControlMessage::Disconnect { reason_code: 0 })
    ));
}
