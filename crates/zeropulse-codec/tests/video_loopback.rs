use zeropulse_codec::{
    NegotiatedVideoEncoder, OpenH264Decoder, VideoEncoderConfig,
};
use zeropulse_core::{CapturedFrame, VideoEncoder};

#[test]
fn tp01_synthetic_h264_loopback_encode_decode() {
    let mut encoder = NegotiatedVideoEncoder::new(VideoEncoderConfig::default())
        .expect("encoder should initialize (HW or CPU fallback)");
    let mut decoder = OpenH264Decoder::new().expect("decoder should initialize");

    let width = 128u32;
    let height = 128u32;
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            bgra.push(((x * 2) % 256) as u8); // B
            bgra.push(((y * 2) % 256) as u8); // G
            bgra.push(64);                    // R
            bgra.push(255);                   // A
        }
    }

    let frame = CapturedFrame {
        width,
        height,
        stride: width * 4,
        timestamp_us: 16_666,
        data: bgra,
    };

    encoder.force_keyframe();
    let chunk = encoder.encode(&frame).expect("encode should succeed");
    assert!(chunk.keyframe);
    assert!(!chunk.data.is_empty());

    let decoded = decoder
        .decode_packet(&chunk.data, chunk.timestamp_us)
        .expect("decode should succeed")
        .expect("keyframe should produce a decoded frame");

    assert_eq!(decoded.width, width);
    assert_eq!(decoded.height, height);
    assert_eq!(decoded.data.len(), (width * height * 4) as usize);
}
