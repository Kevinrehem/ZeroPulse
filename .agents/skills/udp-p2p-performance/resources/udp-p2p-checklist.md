# UDP & P2P Performance Audit Checklist

Use this reference during **Step 2 (Four-Pillar Technical Audit)** to systematically inspect UDP transport, P2P connectivity, real-time streaming behavior, and Rust/Tokio hot-path efficiency.

---

## Pillar 1: UDP Transport & Socket Tuning

| Check | Best Practice | What to Look For (Anti-Patterns) |
|---|---|---|
| **MTU / Fragmentation** | Keep datagrams <= **1200 bytes** (QUIC/WebRTC-safe baseline) or implement DPLPMTUD (RFC 8899). Fragmented UDP packets amplify loss (losing 1 fragment drops the whole datagram). | Sending payloads > 1472B (IPv4) / > 1452B (IPv6) without fragmentation checks or chunking. |
| **Kernel Socket Buffers** | Explicitly size `SO_RCVBUF` and `SO_SNDBUF` via `socket2` (e.g., 2 MB–8 MB for high-bitrate video/desktop streaming) and verify OS caps (`net.core.rmem_max` on Linux). | Relying on tiny OS defaults (often 64 KB–212 KB), causing silent kernel tail-drops during micro-bursts. |
| **Syscall Batching & GSO/GRO** | Batch sends/receives where supported (`sendmmsg`/`recvmmsg`, UDP GSO/GRO on Linux, or loop-draining `try_recv_from` until `WouldBlock` on Tokio). | One `tokio::net::UdpSocket::send_to().await` per small packet under high pps (>10k pps), saturating CPU in syscalls/wakers. |
| **Buffer Reuse / Zero-Copy** | Pre-allocate a ring/slab/pool of `BytesMut` or `[u8; MAX_PKT]` buffers. Reuse encryption/framing scratch buffers. | `vec![0u8; 1500]` or `Vec::with_capacity` allocated per packet on the hot path. |
| **Non-Blocking Error Handling** | Handle `WouldBlock`/`EAGAIN` cleanly; handle transient ICMP `ECONNRESET` / `WSAECONNRESET` (especially on Windows UDP sockets!) without tearing down the session. | Panicking or closing a P2P/server socket on Windows `WSAECONNRESET` (10054) from an unreachable peer. |

---

## Pillar 2: P2P & NAT Traversal

| Check | Best Practice | What to Look For (Anti-Patterns) |
|---|---|---|
| **ICE / Candidate Prioritization** | Gather host, server-reflexive (STUN), and relay (TURN) candidates; prioritize `host > srflx > relay` with connectivity checks (RFC 8445). | Hardcoding a single public IP or failing immediately without trying local LAN candidates first. |
| **UDP Hole Punching** | Send synchronized, paced punch probes from both peers; use short exponential backoff initially (e.g., 50ms → 100ms → 200ms) rather than flooding. | Single-shot hole punch (easily lost) or unthrottled tight loops that trigger ISP/NAT rate limits. |
| **Symmetric NAT Detection & Fallback** | Detect port-randomizing (symmetric) NATs early via STUN/signaling; fall back to TURN/relay within a bounded timeout (e.g., 1.5s–3s) or run parallel relay warmup. | Hanging indefinitely on hole punching between two symmetric NATs. |
| **NAT Binding Keepalives** | Send lightweight keepalives every **15–25 seconds** on idle paths to keep UDP NAT mappings alive (RFC 8085 recommends <= 2 min; cellular/CGNAT often drops at ~30s). | Long idle periods (>30s) with no traffic, causing silent NAT mapping expiration and sudden disconnect. |
| **Path Migration / Rebinding** | Support peer IP:port rebinding authenticated via session/AEAD identity (not raw source IP alone) when roaming Wi-Fi ↔ 5G. | Keying peer state strictly on `SocketAddr` without authenticated session IDs. |

---

## Pillar 3: Reliability, Congestion & Real-Time Streaming

| Check | Best Practice | What to Look For (Anti-Patterns) |
|---|---|---|
| **Packet Pacing** | Smoothly pace large video frames / keyframes across the frame interval (e.g., 16.6ms @ 60fps) instead of dumping all packets back-to-back. | Burst-sending 40+ MTU packets in <100µs on every I-frame, overflowing router/Wi-Fi queues. |
| **Congestion Control** | Adapt bitrate/FPS using delay-gradient + loss signals (GCC/BBR-like or AIMD); distinguish queuing delay from random wireless loss. | Fixed bitrate streaming or naive halving on a single lost packet. |
| **FEC vs. Selective ARQ (NACK)** | Use lightweight FEC for ultra-low-latency audio/control and bounded selective NACK/ARQ for video frames within a strict max-age budget. Drop stale frames instead of delaying new ones. | Unbounded TCP-like retransmissions for real-time media (causes multi-second head-of-line stalls). |
| **Adaptive Jitter Buffer** | Size playout/jitter buffer dynamically from recent inter-arrival jitter (e.g., EWMA + variance), keeping target delay minimal on clean LANs. | Fixed large jitter buffer (adds unnecessary latency) or zero jitter buffer (causes constant audio/video glitches). |
| **QoS / DSCP Marking** | Optionally mark interactive audio/video sockets (`IP_TOS` / DSCP EF or AF41) when permitted by OS, with graceful fallback if OS ignores/denies it. | Ignoring DSCP or failing socket creation if `set_tos` returns `EPERM`. |

---

## Pillar 4: Rust / Tokio Hot-Path Concurrency

| Check | Best Practice | What to Look For (Anti-Patterns) |
|---|---|---|
| **Bounded Channels & Drop Policy** | Use bounded channels (`tokio::sync::mpsc`, `crossbeam_channel`, or lock-free ring buffers) with explicit oldest-frame-drop / backpressure for real-time media. | `unbounded_channel()` on video/audio queues (causes unbounded memory growth and latency bloat under congestion). |
| **Lock Contention** | Keep `std::sync::Mutex` critical sections nanosecond-short and NEVER hold a lock across `.await`. Prefer sharded maps or actor-owned state for peer tables. | `tokio::sync::Mutex` around shared state on every incoming/outgoing packet. |
| **Task Isolation** | Separate network I/O tasks from CPU-heavy encoding/decoding and UI/render loops (`spawn_blocking` or dedicated OS threads for codec/capture). | Running OpenH264/Opus encode/decode directly on the Tokio I/O worker driving `UdpSocket`. |
| **Drain-Loop & Starvation** | In `tokio::select!`, drain ready packets in bounded batches (e.g., up to 32–64 packets per poll) so neither socket I/O nor timers/control messages starve. | Unbounded `while let Ok(...) = sock.try_recv()` that starves control/keepalive timers under flood. |
| **Crypto / Hot-Path Discipline** | Reuse `aead::Aad` and nonce counters; verify packet length/header before decrypting; keep anti-replay sliding windows O(1) bitmask. | Allocating new cipher instances or `Vec`s per packet, or decrypting unauthenticated garbage without cheap header/length bounds. |
