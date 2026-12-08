//! Prioritized channel multiplexer, congestion pacing, and `zeropulse_core::Transport`
//! implementation over direct P2P UDP or opaque Relay.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;
use zeropulse_core::{PlatformError, Transport};

use crate::relay_client::RelayClient;
use crate::DEFAULT_MAX_UDP_BYTES;

/// Traffic priority classes over the E2EE tunnel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelPriority {
    /// Highest priority: remote input, session control, keepalives.
    Control,
    /// Medium priority: reliable/ordered clipboard and file transfer chunks.
    Reliable,
    /// Real-time media: video/audio frames where stale frames are dropped under congestion.
    RealtimeMedia,
}

/// Bounded prioritized queue with drop-oldest policy for `RealtimeMedia` and pacing.
#[derive(Debug)]
pub struct PrioritizedMux {
    control_queue: VecDeque<Vec<u8>>,
    reliable_queue: VecDeque<Vec<u8>>,
    media_queue: VecDeque<Vec<u8>>,
    max_media_queue: usize,
    min_pacing_interval: Duration,
    last_send: Option<Instant>,
    dropped_media_frames: u64,
}

impl PrioritizedMux {
    /// Creates a new multiplexer with a bounded media queue and optional pacing interval.
    pub fn new(max_media_queue: usize, min_pacing_interval: Duration) -> Self {
        Self {
            control_queue: VecDeque::new(),
            reliable_queue: VecDeque::new(),
            media_queue: VecDeque::new(),
            max_media_queue: max_media_queue.max(1),
            min_pacing_interval,
            last_send: None,
            dropped_media_frames: 0,
        }
    }

    /// Enqueues a payload according to its priority class.
    ///
    /// When `RealtimeMedia` exceeds `max_media_queue`, the oldest buffered frame is dropped
    /// to preserve low latency.
    pub fn enqueue(&mut self, priority: ChannelPriority, payload: Vec<u8>) {
        match priority {
            ChannelPriority::Control => self.control_queue.push_back(payload),
            ChannelPriority::Reliable => self.reliable_queue.push_back(payload),
            ChannelPriority::RealtimeMedia => {
                if self.media_queue.len() >= self.max_media_queue {
                    self.media_queue.pop_front();
                    self.dropped_media_frames += 1;
                }
                self.media_queue.push_back(payload);
            }
        }
    }

    /// Dequeues the highest-priority payload. `Control` and `Reliable` bypass media pacing;
    /// `RealtimeMedia` respects `min_pacing_interval` at `now`.
    pub fn poll_next(&mut self, now: Instant) -> Option<(ChannelPriority, Vec<u8>)> {
        if let Some(pkt) = self.control_queue.pop_front() {
            return Some((ChannelPriority::Control, pkt));
        }
        if let Some(pkt) = self.reliable_queue.pop_front() {
            return Some((ChannelPriority::Reliable, pkt));
        }

        if let Some(last) = self.last_send {
            if now.duration_since(last) < self.min_pacing_interval {
                return None;
            }
        }

        let next = self
            .media_queue
            .pop_front()
            .map(|pkt| (ChannelPriority::RealtimeMedia, pkt));

        if next.is_some() {
            self.last_send = Some(now);
        }
        next
    }

    /// Returns the number of queued `RealtimeMedia` chunks currently buffered.
    pub fn media_queue_len(&self) -> usize {
        self.media_queue.len()
    }

    /// Returns the total number of stale `RealtimeMedia` frames dropped due to congestion.
    pub const fn dropped_media_frames(&self) -> u64 {
        self.dropped_media_frames
    }
}

/// Active underlying transport path.
pub enum TransportMode {
    DirectP2P {
        socket: Arc<UdpSocket>,
        peer_addr: SocketAddr,
    },
    Relay(RelayClient),
}

/// Synchronous `zeropulse_core::Transport` adapter backed by `tokio` UDP or Relay.
pub struct NetworkTransport {
    mode: TransportMode,
    runtime: tokio::runtime::Handle,
    recv_buf: Vec<u8>,
}

impl NetworkTransport {
    /// Creates a new `NetworkTransport` using the current `tokio` runtime handle.
    pub fn new(mode: TransportMode, runtime: tokio::runtime::Handle) -> Self {
        Self {
            mode,
            runtime,
            recv_buf: vec![0u8; DEFAULT_MAX_UDP_BYTES + 64],
        }
    }
}

impl Transport for NetworkTransport {
    fn send_bytes(&mut self, data: &[u8]) -> Result<(), PlatformError> {
        match &self.mode {
            TransportMode::DirectP2P { socket, peer_addr } => {
                match socket.try_send_to(data, *peer_addr) {
                    Ok(_) => Ok(()),
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => self
                        .runtime
                        .block_on(socket.send_to(data, *peer_addr))
                        .map(|_| ())
                        .map_err(|e| PlatformError::TransportFailure(e.to_string())),
                    Err(e) => Err(PlatformError::TransportFailure(e.to_string())),
                }
            }
            TransportMode::Relay(client) => match client.try_send_opaque(data) {
                Ok(true) => Ok(()),
                Ok(false) => self
                    .runtime
                    .block_on(client.send_opaque(data))
                    .map_err(|e| PlatformError::TransportFailure(e.to_string())),
                Err(e) => Err(PlatformError::TransportFailure(e.to_string())),
            },
        }
    }

    fn recv_bytes(&mut self) -> Result<Option<Vec<u8>>, PlatformError> {
        match &self.mode {
            TransportMode::DirectP2P { socket, peer_addr } => {
                match socket.try_recv_from(&mut self.recv_buf) {
                    Ok((len, from)) if from == *peer_addr => Ok(Some(self.recv_buf[..len].to_vec())),
                    Ok(_) => Ok(None),
                    Err(ref e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            || e.kind() == std::io::ErrorKind::ConnectionReset =>
                    {
                        Ok(None)
                    }
                    Err(e) => Err(PlatformError::TransportFailure(e.to_string())),
                }
            }
            TransportMode::Relay(client) => client
                .try_recv_opaque(&mut self.recv_buf)
                .map_err(|e| PlatformError::TransportFailure(e.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // TP-04: Priorização de canais, descarte de frames de vídeo antigos e pacing em transport.rs
    #[test]
    fn tp04_channel_prioritization_old_frame_drop_and_pacing() {
        let mut mux = PrioritizedMux::new(2, Duration::from_millis(10));
        let t0 = Instant::now();

        // Fill media queue beyond capacity (2): frame-1 should be dropped
        mux.enqueue(ChannelPriority::RealtimeMedia, b"frame-1".to_vec());
        mux.enqueue(ChannelPriority::RealtimeMedia, b"frame-2".to_vec());
        mux.enqueue(ChannelPriority::RealtimeMedia, b"frame-3".to_vec());
        assert_eq!(mux.dropped_media_frames(), 1);

        // Enqueue reliable & control packets after media
        mux.enqueue(ChannelPriority::Reliable, b"file-chunk-1".to_vec());
        mux.enqueue(ChannelPriority::Control, b"input-key".to_vec());

        // Control & Reliable must dequeue immediately without being blocked by media pacing
        assert_eq!(
            mux.poll_next(t0),
            Some((ChannelPriority::Control, b"input-key".to_vec()))
        );
        assert_eq!(
            mux.poll_next(t0),
            Some((ChannelPriority::Reliable, b"file-chunk-1".to_vec()))
        );

        // First RealtimeMedia frame dequeues at t0; next is paced by 10ms
        assert_eq!(
            mux.poll_next(t0),
            Some((ChannelPriority::RealtimeMedia, b"frame-2".to_vec()))
        );
        assert_eq!(mux.poll_next(t0 + Duration::from_millis(5)), None);
        assert_eq!(
            mux.poll_next(t0 + Duration::from_millis(10)),
            Some((ChannelPriority::RealtimeMedia, b"frame-3".to_vec()))
        );
        assert_eq!(mux.poll_next(t0 + Duration::from_millis(20)), None);
    }

    #[test]
    fn relay_and_p2p_recv_bytes_are_non_blocking_when_empty() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let sock = rt.block_on(async { Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap()) });
        let addr = sock.local_addr().unwrap();

        let relay = RelayClient::new(Arc::clone(&sock), addr, [1u8; 16], [2u8; 16]);
        let mut relay_transport = NetworkTransport::new(TransportMode::Relay(relay), rt.handle().clone());

        let start = Instant::now();
        for _ in 0..100 {
            assert_eq!(relay_transport.recv_bytes().unwrap(), None);
        }
        // Previously 100 empty polls blocked >=100ms due to 1ms timeout; non-blocking must finish in <20ms.
        assert!(
            start.elapsed() < Duration::from_millis(20),
            "Relay recv_bytes blocked for {:?}",
            start.elapsed()
        );

        let mut p2p_transport = NetworkTransport::new(
            TransportMode::DirectP2P {
                socket: sock,
                peer_addr: addr,
            },
            rt.handle().clone(),
        );
        assert_eq!(p2p_transport.recv_bytes().unwrap(), None);
    }
}
