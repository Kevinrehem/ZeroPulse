//! Binary framing and typed protocol messages for ZeroPulse.
//!
//! Every incoming byte slice is validated against `HEADER_SIZE`, `MAGIC_BYTES`,
//! `PROTOCOL_VERSION`, and `MAX_FRAME_SIZE` before any payload buffer is allocated.

use thiserror::Error;

/// Magic bytes identifying a ZeroPulse binary frame (`"ZPLS"`).
pub const MAGIC_BYTES: [u8; 4] = *b"ZPLS";

/// Current binary protocol version.
pub const PROTOCOL_VERSION: u8 = 1;

/// Fixed binary header size in bytes:
/// 4 (magic) + 1 (version) + 1 (message type) + 4 (big-endian payload length).
pub const HEADER_SIZE: usize = 10;

/// Maximum allowed frame payload size (16 MiB) to prevent memory exhaustion.
pub const MAX_FRAME_SIZE: usize = 16 * 1024 * 1024;

/// Maximum allowed clipboard payload size (4 MiB) for text or RGBA image data.
pub const MAX_CLIPBOARD_BYTES: usize = 4 * 1024 * 1024;

/// Errors returned during frame decoding or message serialization.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ProtocolError {
    #[error("truncated frame header: got {actual} bytes, expected at least {expected}")]
    TruncatedHeader { actual: usize, expected: usize },

    #[error("invalid magic bytes: {0:?}")]
    InvalidMagic([u8; 4]),

    #[error("unsupported protocol version: {0}")]
    UnsupportedVersion(u8),

    #[error("unknown message type: 0x{0:02X}")]
    UnknownMessageType(u8),

    #[error("frame payload too large: {size} bytes (max {max})")]
    FrameTooLarge { size: usize, max: usize },

    #[error("incomplete frame payload: expected {expected} bytes, got {actual}")]
    IncompletePayload { expected: usize, actual: usize },

    #[error("invalid message payload: {0}")]
    InvalidPayload(&'static str),
}

/// Wire message type discriminant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum MessageType {
    HandshakeInit = 0x01,
    HandshakeResponse = 0x02,
    Control = 0x10,
    Input = 0x11,
    Clipboard = 0x12,
    FileTransfer = 0x13,
    ClipboardImage = 0x14,
    MediaVideo = 0x20,
    MediaAudio = 0x21,
    KeepAlive = 0x30,
}

impl TryFrom<u8> for MessageType {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0x01 => Ok(Self::HandshakeInit),
            0x02 => Ok(Self::HandshakeResponse),
            0x10 => Ok(Self::Control),
            0x11 => Ok(Self::Input),
            0x12 => Ok(Self::Clipboard),
            0x13 => Ok(Self::FileTransfer),
            0x14 => Ok(Self::ClipboardImage),
            0x20 => Ok(Self::MediaVideo),
            0x21 => Ok(Self::MediaAudio),
            0x30 => Ok(Self::KeepAlive),
            other => Err(ProtocolError::UnknownMessageType(other)),
        }
    }
}

/// Validated binary protocol frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub msg_type: MessageType,
    pub payload: Vec<u8>,
}

impl Frame {
    /// Creates a new frame after verifying the payload size limit.
    pub fn new(msg_type: MessageType, payload: Vec<u8>) -> Result<Self, ProtocolError> {
        if payload.len() > MAX_FRAME_SIZE {
            return Err(ProtocolError::FrameTooLarge {
                size: payload.len(),
                max: MAX_FRAME_SIZE,
            });
        }
        Ok(Self { msg_type, payload })
    }

    /// Encodes the frame into its wire representation.
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        if self.payload.len() > MAX_FRAME_SIZE {
            return Err(ProtocolError::FrameTooLarge {
                size: self.payload.len(),
                max: MAX_FRAME_SIZE,
            });
        }
        let payload_len = self.payload.len() as u32;
        let mut out = Vec::with_capacity(HEADER_SIZE + self.payload.len());
        out.extend_from_slice(&MAGIC_BYTES);
        out.push(PROTOCOL_VERSION);
        out.push(self.msg_type as u8);
        out.extend_from_slice(&payload_len.to_be_bytes());
        out.extend_from_slice(&self.payload);
        Ok(out)
    }

    /// Decodes a frame from a byte slice, validating all header invariants before allocating.
    pub fn decode(bytes: &[u8]) -> Result<Self, ProtocolError> {
        if bytes.len() < HEADER_SIZE {
            return Err(ProtocolError::TruncatedHeader {
                actual: bytes.len(),
                expected: HEADER_SIZE,
            });
        }

        let magic: [u8; 4] = [bytes[0], bytes[1], bytes[2], bytes[3]];
        if magic != MAGIC_BYTES {
            return Err(ProtocolError::InvalidMagic(magic));
        }

        let version = bytes[4];
        if version != PROTOCOL_VERSION {
            return Err(ProtocolError::UnsupportedVersion(version));
        }

        let msg_type = MessageType::try_from(bytes[5])?;
        let payload_len = u32::from_be_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]) as usize;

        if payload_len > MAX_FRAME_SIZE {
            return Err(ProtocolError::FrameTooLarge {
                size: payload_len,
                max: MAX_FRAME_SIZE,
            });
        }

        let available = bytes.len() - HEADER_SIZE;
        if available < payload_len {
            return Err(ProtocolError::IncompletePayload {
                expected: payload_len,
                actual: available,
            });
        }

        let payload = bytes[HEADER_SIZE..HEADER_SIZE + payload_len].to_vec();
        Ok(Self { msg_type, payload })
    }
}

/// Session control commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlMessage {
    Ping { timestamp_ms: u64 },
    Pong { timestamp_ms: u64 },
    PermissionUpdate { bitmask: u32 },
    Disconnect { reason_code: u16 },
    MonitorSwitch { monitor_index: u32 },
    MonitorCount { count: u32 },
    SendSas,
    ChunkNack { msg_id: u32, missing_indices: Vec<u16> },
    KeyframeRequest,
}

/// Remote input events (mouse and keyboard).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputEvent {
    MouseMove { x: i32, y: i32 },
    MouseButton { button: u8, pressed: bool },
    MouseWheel { delta_x: i16, delta_y: i16 },
    Key { scan_code: u32, pressed: bool },
}

/// Clipboard synchronization message (UTF-8 text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardMessage {
    pub utf8_text: String,
}

/// Clipboard synchronization message (RGBA8 image).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardImageMessage {
    pub width: u32,
    pub height: u32,
    pub rgba_bytes: Vec<u8>,
}

/// File transfer chunk message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileTransferMessage {
    pub transfer_id: u64,
    pub relative_path: String,
    pub offset: u64,
    pub data: Vec<u8>,
    pub is_last: bool,
}

/// Encoded video or audio media packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaPacket {
    pub sequence: u64,
    pub timestamp_us: u64,
    pub keyframe: bool,
    pub data: Vec<u8>,
}

/// High-level typed protocol messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolMessage {
    Control(ControlMessage),
    Input(InputEvent),
    Clipboard(ClipboardMessage),
    ClipboardImage(ClipboardImageMessage),
    FileTransfer(FileTransferMessage),
    MediaVideo(MediaPacket),
    MediaAudio(MediaPacket),
    KeepAlive,
}

impl ProtocolMessage {
    /// Serializes the typed message into a validated `Frame`.
    pub fn to_frame(&self) -> Result<Frame, ProtocolError> {
        match self {
            Self::Control(msg) => Frame::new(MessageType::Control, encode_control(msg)),
            Self::Input(ev) => Frame::new(MessageType::Input, encode_input(ev)),
            Self::Clipboard(cb) => {
                if cb.utf8_text.len() > MAX_CLIPBOARD_BYTES {
                    return Err(ProtocolError::FrameTooLarge {
                        size: cb.utf8_text.len(),
                        max: MAX_CLIPBOARD_BYTES,
                    });
                }
                Frame::new(MessageType::Clipboard, cb.utf8_text.as_bytes().to_vec())
            }
            Self::ClipboardImage(img) => {
                Frame::new(MessageType::ClipboardImage, encode_clipboard_image(img)?)
            }
            Self::FileTransfer(ft) => Frame::new(MessageType::FileTransfer, encode_file_transfer(ft)?),
            Self::MediaVideo(pkt) => Frame::new(MessageType::MediaVideo, encode_media(pkt)),
            Self::MediaAudio(pkt) => Frame::new(MessageType::MediaAudio, encode_media(pkt)),
            Self::KeepAlive => Frame::new(MessageType::KeepAlive, Vec::new()),
        }
    }

    /// Deserializes a `Frame` into a strongly-typed `ProtocolMessage`.
    pub fn from_frame(frame: &Frame) -> Result<Self, ProtocolError> {
        match frame.msg_type {
            MessageType::Control => Ok(Self::Control(decode_control(&frame.payload)?)),
            MessageType::Input => Ok(Self::Input(decode_input(&frame.payload)?)),
            MessageType::Clipboard => {
                if frame.payload.len() > MAX_CLIPBOARD_BYTES {
                    return Err(ProtocolError::FrameTooLarge {
                        size: frame.payload.len(),
                        max: MAX_CLIPBOARD_BYTES,
                    });
                }
                let text = std::str::from_utf8(&frame.payload)
                    .map_err(|_| ProtocolError::InvalidPayload("clipboard payload is not valid UTF-8"))?;
                Ok(Self::Clipboard(ClipboardMessage {
                    utf8_text: text.to_owned(),
                }))
            }
            MessageType::ClipboardImage => {
                Ok(Self::ClipboardImage(decode_clipboard_image(&frame.payload)?))
            }
            MessageType::FileTransfer => Ok(Self::FileTransfer(decode_file_transfer(&frame.payload)?)),
            MessageType::MediaVideo => Ok(Self::MediaVideo(decode_media(&frame.payload)?)),
            MessageType::MediaAudio => Ok(Self::MediaAudio(decode_media(&frame.payload)?)),
            MessageType::KeepAlive => {
                if !frame.payload.is_empty() {
                    return Err(ProtocolError::InvalidPayload("keepalive must have empty payload"));
                }
                Ok(Self::KeepAlive)
            }
            MessageType::HandshakeInit | MessageType::HandshakeResponse => {
                Err(ProtocolError::InvalidPayload("handshake frames are handled by crypto layer"))
            }
        }
    }
}

fn encode_control(msg: &ControlMessage) -> Vec<u8> {
    let mut buf = Vec::with_capacity(9);
    match msg {
        ControlMessage::Ping { timestamp_ms } => {
            buf.push(0x01);
            buf.extend_from_slice(&timestamp_ms.to_be_bytes());
        }
        ControlMessage::Pong { timestamp_ms } => {
            buf.push(0x02);
            buf.extend_from_slice(&timestamp_ms.to_be_bytes());
        }
        ControlMessage::PermissionUpdate { bitmask } => {
            buf.push(0x03);
            buf.extend_from_slice(&bitmask.to_be_bytes());
        }
        ControlMessage::Disconnect { reason_code } => {
            buf.push(0x04);
            buf.extend_from_slice(&reason_code.to_be_bytes());
        }
        ControlMessage::MonitorSwitch { monitor_index } => {
            buf.push(0x05);
            buf.extend_from_slice(&monitor_index.to_be_bytes());
        }
        ControlMessage::MonitorCount { count } => {
            buf.push(0x06);
            buf.extend_from_slice(&count.to_be_bytes());
        }
        ControlMessage::SendSas => {
            buf.push(0x07);
        }
        ControlMessage::ChunkNack {
            msg_id,
            missing_indices,
        } => {
            buf.push(0x08);
            buf.extend_from_slice(&msg_id.to_be_bytes());
            let count = missing_indices.len().min(64) as u8;
            buf.push(count);
            for &idx in missing_indices.iter().take(64) {
                buf.extend_from_slice(&idx.to_be_bytes());
            }
        }
        ControlMessage::KeyframeRequest => {
            buf.push(0x09);
        }
    }
    buf
}

fn decode_control(bytes: &[u8]) -> Result<ControlMessage, ProtocolError> {
    let Some((&tag, rest)) = bytes.split_first() else {
        return Err(ProtocolError::InvalidPayload("empty control payload"));
    };
    match tag {
        0x01 if rest.len() == 8 => Ok(ControlMessage::Ping {
            timestamp_ms: u64::from_be_bytes(rest.try_into().unwrap()),
        }),
        0x02 if rest.len() == 8 => Ok(ControlMessage::Pong {
            timestamp_ms: u64::from_be_bytes(rest.try_into().unwrap()),
        }),
        0x03 if rest.len() == 4 => Ok(ControlMessage::PermissionUpdate {
            bitmask: u32::from_be_bytes(rest.try_into().unwrap()),
        }),
        0x04 if rest.len() == 2 => Ok(ControlMessage::Disconnect {
            reason_code: u16::from_be_bytes(rest.try_into().unwrap()),
        }),
        0x05 if rest.len() == 4 => Ok(ControlMessage::MonitorSwitch {
            monitor_index: u32::from_be_bytes(rest.try_into().unwrap()),
        }),
        0x06 if rest.len() == 4 => Ok(ControlMessage::MonitorCount {
            count: u32::from_be_bytes(rest.try_into().unwrap()),
        }),
        0x07 if rest.is_empty() => Ok(ControlMessage::SendSas),
        0x08 if rest.len() >= 5 => {
            let msg_id = u32::from_be_bytes(rest[0..4].try_into().unwrap());
            let count = rest[4] as usize;
            if count > 64 || rest.len() != 5 + count * 2 {
                return Err(ProtocolError::InvalidPayload("invalid chunk nack length"));
            }
            let mut missing_indices = Vec::with_capacity(count);
            for i in 0..count {
                let off = 5 + i * 2;
                missing_indices.push(u16::from_be_bytes([rest[off], rest[off + 1]]));
            }
            Ok(ControlMessage::ChunkNack {
                msg_id,
                missing_indices,
            })
        }
        0x09 if rest.is_empty() => Ok(ControlMessage::KeyframeRequest),
        _ => Err(ProtocolError::InvalidPayload("invalid control message tag or length")),
    }
}

fn encode_clipboard_image(img: &ClipboardImageMessage) -> Result<Vec<u8>, ProtocolError> {
    if img.rgba_bytes.len() > MAX_CLIPBOARD_BYTES {
        return Err(ProtocolError::FrameTooLarge {
            size: img.rgba_bytes.len(),
            max: MAX_CLIPBOARD_BYTES,
        });
    }
    let expected = (img.width as usize)
        .checked_mul(img.height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or(ProtocolError::InvalidPayload("clipboard image dimensions overflow"))?;
    if img.rgba_bytes.len() != expected {
        return Err(ProtocolError::InvalidPayload("clipboard image byte length mismatch"));
    }
    let mut buf = Vec::with_capacity(8 + img.rgba_bytes.len());
    buf.extend_from_slice(&img.width.to_be_bytes());
    buf.extend_from_slice(&img.height.to_be_bytes());
    buf.extend_from_slice(&img.rgba_bytes);
    Ok(buf)
}

fn decode_clipboard_image(bytes: &[u8]) -> Result<ClipboardImageMessage, ProtocolError> {
    if bytes.len() < 8 {
        return Err(ProtocolError::InvalidPayload("clipboard image header too short"));
    }
    let width = u32::from_be_bytes(bytes[0..4].try_into().unwrap());
    let height = u32::from_be_bytes(bytes[4..8].try_into().unwrap());
    let rgba = &bytes[8..];
    if rgba.len() > MAX_CLIPBOARD_BYTES {
        return Err(ProtocolError::FrameTooLarge {
            size: rgba.len(),
            max: MAX_CLIPBOARD_BYTES,
        });
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or(ProtocolError::InvalidPayload("clipboard image dimensions overflow"))?;
    if rgba.len() != expected {
        return Err(ProtocolError::InvalidPayload("clipboard image byte length mismatch"));
    }
    Ok(ClipboardImageMessage {
        width,
        height,
        rgba_bytes: rgba.to_vec(),
    })
}

fn encode_input(ev: &InputEvent) -> Vec<u8> {
    let mut buf = Vec::with_capacity(9);
    match ev {
        InputEvent::MouseMove { x, y } => {
            buf.push(0x01);
            buf.extend_from_slice(&x.to_be_bytes());
            buf.extend_from_slice(&y.to_be_bytes());
        }
        InputEvent::MouseButton { button, pressed } => {
            buf.push(0x02);
            buf.push(*button);
            buf.push(u8::from(*pressed));
        }
        InputEvent::MouseWheel { delta_x, delta_y } => {
            buf.push(0x03);
            buf.extend_from_slice(&delta_x.to_be_bytes());
            buf.extend_from_slice(&delta_y.to_be_bytes());
        }
        InputEvent::Key { scan_code, pressed } => {
            buf.push(0x04);
            buf.extend_from_slice(&scan_code.to_be_bytes());
            buf.push(u8::from(*pressed));
        }
    }
    buf
}

fn decode_input(bytes: &[u8]) -> Result<InputEvent, ProtocolError> {
    let Some((&tag, rest)) = bytes.split_first() else {
        return Err(ProtocolError::InvalidPayload("empty input payload"));
    };
    match tag {
        0x01 if rest.len() == 8 => Ok(InputEvent::MouseMove {
            x: i32::from_be_bytes(rest[0..4].try_into().unwrap()),
            y: i32::from_be_bytes(rest[4..8].try_into().unwrap()),
        }),
        0x02 if rest.len() == 2 => Ok(InputEvent::MouseButton {
            button: rest[0],
            pressed: rest[1] != 0,
        }),
        0x03 if rest.len() == 4 => Ok(InputEvent::MouseWheel {
            delta_x: i16::from_be_bytes(rest[0..2].try_into().unwrap()),
            delta_y: i16::from_be_bytes(rest[2..4].try_into().unwrap()),
        }),
        0x04 if rest.len() == 5 => Ok(InputEvent::Key {
            scan_code: u32::from_be_bytes(rest[0..4].try_into().unwrap()),
            pressed: rest[4] != 0,
        }),
        _ => Err(ProtocolError::InvalidPayload("invalid input event tag or length")),
    }
}

fn encode_file_transfer(ft: &FileTransferMessage) -> Result<Vec<u8>, ProtocolError> {
    let path_bytes = ft.relative_path.as_bytes();
    let path_len = u16::try_from(path_bytes.len())
        .map_err(|_| ProtocolError::InvalidPayload("relative_path exceeds u16::MAX bytes"))?;
    let mut buf = Vec::with_capacity(8 + 2 + path_bytes.len() + 8 + 1 + ft.data.len());
    buf.extend_from_slice(&ft.transfer_id.to_be_bytes());
    buf.extend_from_slice(&path_len.to_be_bytes());
    buf.extend_from_slice(path_bytes);
    buf.extend_from_slice(&ft.offset.to_be_bytes());
    buf.push(u8::from(ft.is_last));
    buf.extend_from_slice(&ft.data);
    Ok(buf)
}

fn decode_file_transfer(bytes: &[u8]) -> Result<FileTransferMessage, ProtocolError> {
    if bytes.len() < 19 {
        return Err(ProtocolError::InvalidPayload("truncated file transfer header"));
    }
    let transfer_id = u64::from_be_bytes(bytes[0..8].try_into().unwrap());
    let path_len = u16::from_be_bytes(bytes[8..10].try_into().unwrap()) as usize;
    let rest = &bytes[10..];
    if rest.len() < path_len + 9 {
        return Err(ProtocolError::InvalidPayload("truncated file transfer metadata"));
    }
    let relative_path = std::str::from_utf8(&rest[..path_len])
        .map_err(|_| ProtocolError::InvalidPayload("file transfer path is not valid UTF-8"))?
        .to_owned();
    let meta = &rest[path_len..];
    let offset = u64::from_be_bytes(meta[0..8].try_into().unwrap());
    let is_last = meta[8] != 0;
    let data = meta[9..].to_vec();
    Ok(FileTransferMessage {
        transfer_id,
        relative_path,
        offset,
        data,
        is_last,
    })
}

fn encode_media(pkt: &MediaPacket) -> Vec<u8> {
    let mut buf = Vec::with_capacity(17 + pkt.data.len());
    buf.extend_from_slice(&pkt.sequence.to_be_bytes());
    buf.extend_from_slice(&pkt.timestamp_us.to_be_bytes());
    buf.push(u8::from(pkt.keyframe));
    buf.extend_from_slice(&pkt.data);
    buf
}

fn decode_media(bytes: &[u8]) -> Result<MediaPacket, ProtocolError> {
    if bytes.len() < 17 {
        return Err(ProtocolError::InvalidPayload("truncated media packet header"));
    }
    Ok(MediaPacket {
        sequence: u64::from_be_bytes(bytes[0..8].try_into().unwrap()),
        timestamp_us: u64::from_be_bytes(bytes[8..16].try_into().unwrap()),
        keyframe: bytes[16] != 0,
        data: bytes[17..].to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // TP-02: Encode/decode de mensagens válidas de protocolo
    #[test]
    fn tp02_valid_protocol_messages_round_trip() {
        let messages = vec![
            ProtocolMessage::Control(ControlMessage::Ping { timestamp_ms: 42_000 }),
            ProtocolMessage::Control(ControlMessage::PermissionUpdate { bitmask: 0b10101 }),
            ProtocolMessage::Control(ControlMessage::ChunkNack {
                msg_id: 123,
                missing_indices: vec![1, 4, 7],
            }),
            ProtocolMessage::Control(ControlMessage::KeyframeRequest),
            ProtocolMessage::Input(InputEvent::MouseMove { x: 1920, y: 1080 }),
            ProtocolMessage::Input(InputEvent::Key {
                scan_code: 0x1E,
                pressed: true,
            }),
            ProtocolMessage::Clipboard(ClipboardMessage {
                utf8_text: "ZeroPulse E2EE".to_owned(),
            }),
            ProtocolMessage::FileTransfer(FileTransferMessage {
                transfer_id: 99,
                relative_path: "docs/readme.txt".to_owned(),
                offset: 0,
                data: b"hello".to_vec(),
                is_last: true,
            }),
            ProtocolMessage::MediaVideo(MediaPacket {
                sequence: 7,
                timestamp_us: 16_666,
                keyframe: true,
                data: vec![0xAA, 0xBB, 0xCC],
            }),
            ProtocolMessage::KeepAlive,
        ];

        for msg in messages {
            let frame = msg.to_frame().expect("to_frame should succeed");
            let wire = frame.encode().expect("encode should succeed");
            let decoded_frame = Frame::decode(&wire).expect("decode should succeed");
            let decoded_msg = ProtocolMessage::from_frame(&decoded_frame).expect("from_frame should succeed");
            assert_eq!(msg, decoded_msg);
        }
    }

    // TE-01: Pacote truncado, magic inválido ou tamanho > MAX_FRAME_SIZE
    #[test]
    fn te01_malformed_frames_rejected_without_panic() {
        // Truncated header
        assert_eq!(
            Frame::decode(b"ZPL"),
            Err(ProtocolError::TruncatedHeader {
                actual: 3,
                expected: HEADER_SIZE
            })
        );

        // Invalid magic
        let mut bad_magic = [0u8; HEADER_SIZE];
        bad_magic[0..4].copy_from_slice(b"NOPE");
        assert_eq!(
            Frame::decode(&bad_magic),
            Err(ProtocolError::InvalidMagic(*b"NOPE"))
        );

        // Unsupported version
        let mut bad_ver = [0u8; HEADER_SIZE];
        bad_ver[0..4].copy_from_slice(&MAGIC_BYTES);
        bad_ver[4] = 99;
        assert_eq!(
            Frame::decode(&bad_ver),
            Err(ProtocolError::UnsupportedVersion(99))
        );

        // Unknown message type
        let mut bad_type = [0u8; HEADER_SIZE];
        bad_type[0..4].copy_from_slice(&MAGIC_BYTES);
        bad_type[4] = PROTOCOL_VERSION;
        bad_type[5] = 0xFE;
        assert_eq!(
            Frame::decode(&bad_type),
            Err(ProtocolError::UnknownMessageType(0xFE))
        );

        // Oversized payload_len > MAX_FRAME_SIZE (no allocation attempted)
        let mut oversized = [0u8; HEADER_SIZE];
        oversized[0..4].copy_from_slice(&MAGIC_BYTES);
        oversized[4] = PROTOCOL_VERSION;
        oversized[5] = MessageType::KeepAlive as u8;
        let huge_len = (MAX_FRAME_SIZE as u32) + 1;
        oversized[6..10].copy_from_slice(&huge_len.to_be_bytes());
        assert_eq!(
            Frame::decode(&oversized),
            Err(ProtocolError::FrameTooLarge {
                size: huge_len as usize,
                max: MAX_FRAME_SIZE,
            })
        );
    }
}
