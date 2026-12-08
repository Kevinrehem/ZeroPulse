# UDP & P2P Performance Report Template

Use this template for **Step 3 (Optimization Plan)** and **Step 5 (Final Validation Report)**.

---

## 1. Scope & Baseline
- **Target Crates / Modules**: `<e.g., crates/zeropulse-net, crates/zeropulse-server>`
- **Hot Path Summary**: `<capture/encode -> packetize -> socket send | socket recv -> jitter buffer -> decode>`
- **Baseline Commands & Results**:
  - Tests: `<command + observed pass/fail/skip>`
  - Benchmarks / Telemetry: `<command + observed metrics, or "None available">`

## 2. Audit Findings (Prioritized)

| ID | Severity | Pillar | Location (`file:symbol`) | Issue & Impact | Recommended Fix |
|---|---|---|---|---|---|
| F-01 | Critical / High / Medium / Low | Transport / P2P / Congestion / Tokio | `path/to/file.rs:fn_name` | `<what happens and why it hurts latency/loss/CPU>` | `<concrete change>` |

## 3. Proposed Optimization Plan (Step 3 Gate)
For each approved item:
- **Change**: `<description>`
- **Files to Modify**: `<exact paths>`
- **Trade-offs**: `<e.g., +2MB socket buffer RAM for zero micro-burst drops>`
- **Verification Plan**: `<unit test / packet-loss simulation / cargo bench>`

---

## 4. Validation Results (Step 5 Post-Implementation)
- **Commands Run (after final edit)**:
  - `<command 1>` → `<exact observed output summary>`
  - `<command 2>` → `<exact observed output summary>`

| Metric | Before | After | Delta / Notes |
|---|---|---|---|
| Packet p99 latency / jitter | `<observed or N/A>` | `<observed or N/A>` | `<delta>` |
| Throughput / pps / CPU | `<observed or N/A>` | `<observed or N/A>` | `<delta>` |
| Loss recovery / P2P connect | `<observed or N/A>` | `<observed or N/A>` | `<delta>` |
| Heap allocations (hot path) | `<observed or N/A>` | `<observed or N/A>` | `<delta>` |

## 5. OS / Infrastructure Recommendations (If Applicable)
- `<e.g., Windows/Linux UDP buffer limits, firewall/UPnP/STUN/TURN deployment notes>`
