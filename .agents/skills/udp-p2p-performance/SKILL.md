---
name: udp-p2p-performance
description: >-
  Validates, audits, and optimizes UDP network usage, P2P connectivity, and
  real-time transport performance using networking best practices and Rust/Tokio
  hot-path patterns. Activate when the user asks to "audit UDP performance",
  "optimize P2P connections", "reduce packet loss or jitter", "tune socket
  buffers or MTU", "check NAT traversal / hole punching", or in Portuguese
  "otimizar rede UDP", "validar performance P2P", "reduzir latência/jitter",
  or "auditar transporte de rede".
---

# udp-p2p-performance

## Purpose
Provide a structured, evidence-driven workflow to audit, optimize, and validate UDP transport and P2P connectivity in real-time applications—combining universal networking principles (RFC 8085 UDP Usage Guidelines, RFC 8445 ICE) with Rust/Tokio hot-path engineering practices (such as ZeroPulse's `zeropulse-net` and `zeropulse-server` crates).

## Prerequisites
- Target crate(s), module(s), or network path identified by the user (or discoverable in the workspace).
- Baseline build/test toolchain available (e.g., `cargo test`, `cargo bench`).
- If `openspec/` exists in the workspace and structural API/model changes are needed, follow SDD governance before editing production code.

## Step 1 — Scope & Baseline Measurement
1. Identify the target networking components (sockets, packet framing, P2P/ICE signaling, congestion control, jitter buffer, relay fallback).
   - For broad codebase mapping, delegate discovery to `sdd-code-explorer` or `research` instead of scanning dozens of files manually.
2. Check for existing tests, benchmarks, or telemetry counters (RTT, jitter, packet loss, retransmissions, syscall rate, CPU/allocations).
3. Run existing unit/integration tests and any baseline benchmarks to establish a "before" snapshot. Record exact observed numbers; never estimate or extrapolate unmeasured metrics.

### Validation
- Target files and hot-path data flow (capture/encode → packetize → socket send; socket recv → depacketize → jitter buffer → decode) are mapped.
- Baseline test/benchmark command output is captured (or absence of benchmarks is explicitly noted).

## Step 2 — Four-Pillar Technical Audit
Inspect the mapped hot path and P2P control plane against [udp-p2p-checklist.md](./resources/udp-p2p-checklist.md) across all four pillars:
1. **UDP Transport & Socket Tuning**: MTU/PMTU safety (avoiding IP fragmentation), `SO_RCVBUF`/`SO_SNDBUF` sizing, packet batching (`sendmmsg`/`recvmmsg`, GSO/GRO, `socket2`), buffer reuse/zero-copy, non-blocking error handling.
2. **P2P & NAT Traversal**: STUN/TURN/ICE candidate gathering & prioritization, UDP hole-punching pacing, symmetric NAT handling, NAT binding keepalives, fast relay fallback without media stalls.
3. **Reliability, Congestion & Real-Time Streaming**: Packet pacing (anti-microburst), congestion/rate adaptation, FEC vs. bounded NACK/ARQ, adaptive jitter buffer, head-of-line avoidance, DSCP/QoS.
4. **Rust/Tokio Hot-Path Concurrency**: Zero per-packet heap allocations, lock-free/bounded channels with explicit backpressure/drop policies, no `Mutex` across `.await` or contended locks in packet loops, syscall minimization, task isolation (network I/O vs. codec/UI).

Classify each finding by severity (`Critical`, `High`, `Medium`, `Low`) with exact file/symbol references and expected impact (latency p99, jitter, packet loss, CPU/syscall overhead).

### Validation
- Every finding cites an observed file path and symbol/configuration line.
- Findings are prioritized by user-visible impact (tail latency, loss recovery, P2P connect success rate, CPU).

## Step 3 — Present Guided Optimization Plan (Approval Gate)
1. Summarize findings and propose a concrete, phased optimization plan using [report-template.md](./resources/report-template.md).
2. For each proposed change, specify:
   - Exact files to modify.
   - Expected performance/reliability trade-offs (e.g., memory vs. loss resilience, FEC overhead vs. NACK RTT).
   - How the change will be verified (unit test, packet-loss/jitter simulation, microbenchmark).
3. **STOP and wait for explicit user approval** before modifying any production code or configuration.

### Validation
- User has explicitly approved the optimization plan (or selected a subset of changes to apply).

## Step 4 — Implement Optimizations & Validation Tests
1. Apply approved optimizations cleanly and modularly, preserving unrelated comments/docstrings and security invariants (e.g., AEAD encryption, anti-replay windows, DoS/amplification guards).
2. Alongside every optimization, add or update automated tests covering:
   - Happy path and edge cases (e.g., out-of-order packets, burst loss, MTU boundary, NAT rebinding/timeout, channel backpressure).
   - Deterministic network-impairment simulation tests or microbenchmarks (`cargo bench` / Criterion / `Instant`-based harness) where applicable.

### Validation
- All new and existing tests compile and pass (`cargo test`).
- Benchmarks or simulation tests run after the final edit with observed before/after metrics.

## Step 5 — Report Before/After Results
Present the final validation report following [report-template.md](./resources/report-template.md), including:
- Exact commands executed and observed pass/fail counts.
- Measured before/after metrics (or clearly labeled qualitative/structural improvements where live network hardware wasn't available).
- Any remaining OS-level tuning recommendations (e.g., Windows/Linux UDP buffer sysctls, firewall/UPnP notes) that cannot be enforced in application code alone.

### Confirmation Output
```
✅ UDP & P2P performance audit and optimization complete.

Modified files:
  - <list of modified source/test files>

Validation summary:
  - Tests: <exact command and observed result>
  - Benchmarks / Simulations: <exact command and observed metrics>

Next step: <recommended follow-up, e.g., test under real WAN/NAT conditions or run release profile benchmarks>
```

## Error Handling
- **No UDP/P2P code found in target path**: STOP and ask the user to clarify the target crate or module.
- **Optimization requires new external dependencies**: STOP and request explicit user authorization before modifying `Cargo.toml` or dependency manifests.
- **Benchmark/network simulation cannot run in sandboxed/offline environment**: Report the exact limitation, run unit-level deterministic tests instead, and never fabricate network numbers.

## Notes
- Reference checklist: [udp-p2p-checklist.md](./resources/udp-p2p-checklist.md)
- Report template: [report-template.md](./resources/report-template.md)
- Always benchmark in `--release` mode when measuring CPU, throughput, or allocation overhead in Rust.
