//! Integration test TP-01: full E2EE handshake, binary framing, AEAD round-trip,
//! Host permission enforcement, and anti-replay protection.

use zeropulse_core::{
    CryptoError, DeviceIdentity, EphemeralHandshake, Frame, HandshakeMessage, HandshakeRole,
    InputEvent, MessageType, Permission, PermissionError, ProtocolMessage, SessionMode,
    SessionPermissions, SessionStateMachine,
};

#[test]
fn tp01_full_e2ee_handshake_and_session_flow() {
    // 1. Persistent Ed25519 identities for Host and Client
    let host_identity = DeviceIdentity::generate();
    let client_identity = DeviceIdentity::generate();
    assert_ne!(host_identity.device_id(), client_identity.device_id());

    // 2. Ephemeral X25519 handshake framed over the wire
    let client_hs = EphemeralHandshake::new(&client_identity);
    let host_hs = EphemeralHandshake::new(&host_identity);

    let client_init_frame = Frame::new(
        MessageType::HandshakeInit,
        client_hs.message().to_bytes().to_vec(),
    )
    .expect("handshake init frame");
    let client_init_wire = client_init_frame.encode().expect("encode init");

    let host_resp_frame = Frame::new(
        MessageType::HandshakeResponse,
        host_hs.message().to_bytes().to_vec(),
    )
    .expect("handshake resp frame");
    let host_resp_wire = host_resp_frame.encode().expect("encode resp");

    // Host decodes Client's HandshakeInit and finishes handshake
    let decoded_init = Frame::decode(&client_init_wire).expect("decode init");
    let peer_client_msg =
        HandshakeMessage::from_bytes(&decoded_init.payload).expect("parse init");
    let (verified_client_vk, mut host_cipher) = host_hs
        .finish(&peer_client_msg, HandshakeRole::Responder)
        .expect("host finish");
    assert_eq!(verified_client_vk, client_identity.verifying_key());

    // Client decodes Host's HandshakeResponse and finishes handshake
    let decoded_resp = Frame::decode(&host_resp_wire).expect("decode resp");
    let peer_host_msg =
        HandshakeMessage::from_bytes(&decoded_resp.payload).expect("parse resp");
    let (verified_host_vk, mut client_cipher) = client_hs
        .finish(&peer_host_msg, HandshakeRole::Initiator)
        .expect("client finish");
    assert_eq!(verified_host_vk, host_identity.verifying_key());

    // 3. Host activates session with VIEW_SCREEN + CONTROL_INPUT
    let mut host_session = SessionStateMachine::new(SessionMode::AdHoc);
    host_session.begin_handshake().expect("begin");
    let mut perms = SessionPermissions::empty();
    perms.grant(Permission::ViewScreen);
    perms.grant(Permission::ControlInput);
    host_session.activate(perms).expect("activate");

    // 4. Client encrypts an InputEvent frame and Host decrypts + authorizes it
    let input_msg = ProtocolMessage::Input(InputEvent::MouseMove { x: 640, y: 480 });
    let input_wire = input_msg
        .to_frame()
        .expect("to_frame")
        .encode()
        .expect("encode");

    let aad = b"session-1";
    let encrypted_pkt = client_cipher.encrypt(aad, &input_wire).expect("encrypt");
    let decrypted_wire = host_cipher.decrypt(aad, &encrypted_pkt).expect("decrypt");
    let decoded_frame = Frame::decode(&decrypted_wire).expect("decode frame");
    let decoded_msg = ProtocolMessage::from_frame(&decoded_frame).expect("from_frame");

    assert_eq!(decoded_msg, input_msg);
    assert_eq!(host_session.authorize_message(&decoded_msg), Ok(()));

    // 5. Replay of the same encrypted packet must be rejected
    assert_eq!(
        host_cipher.decrypt(aad, &encrypted_pkt),
        Err(CryptoError::ReplayDetected(0))
    );

    // 6. Revoking CONTROL_INPUT blocks subsequent input commands
    perms.revoke(Permission::ControlInput);
    host_session
        .update_permissions(perms)
        .expect("update perms");
    assert_eq!(
        host_session.authorize_message(&decoded_msg),
        Err(PermissionError::PermissionDenied(Permission::ControlInput))
    );
}
