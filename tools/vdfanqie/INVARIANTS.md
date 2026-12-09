# VeraDroid `vdfanqie` & `appslim` Formal Invariants and Counterexample Audit

Scope: `tools/vdfanqie/src/*`, `tools/vdfanqie/shim/src/lib.rs`, `host/*/boot/appslim.conf`, `tests/appslim-test.sh`, and git history (`8615d23`, `686c3ac`, `a176717`, `6118743`).

---

## 1. ZIP EOCD / Central Directory / RFC 1951 Inflate / AXML Bounds & Overflow Safety (`src/axml.rs`)

- **I1.1 (EOCD Tail-Scan Termination)**:
  `min_pos = len.saturating_sub(65558)` bounds the backward scan from `len.saturating_sub(22)` (max ZIP comment 65535 + 22-byte EOCD).
  *Proof sketch*: `p` decreases monotonically by 1 per iteration and terminates when `p <= min_pos` (or `len < 22` where `p == 0 == min_pos`). No underflow is possible.
- **I1.2 (Central Directory Monotonic Progress)**:
  Each CD entry advances `pos` by `46 + name_len + extra_len + comment_len >= 46 > 0`.
  *Proof sketch*: `pos` strictly increases on every iteration of `0..total_entries`, so malformed CDs cannot loop infinitely; out-of-range offsets are rejected by `.get()`/`u32_le`.
- **I1.3 (RFC 1951 Inflate Distance & Huffman Bounds)**:
  Huffman code lengths are bounded to `0..16`; back-reference distances satisfy `1 <= dist <= out.len()`.
  *Proof sketch*: `HuffTable::from_lengths` rejects `len >= 16`, and LZ77 copy checks `dist == 0 || dist > out.len()` before indexing `out[out.len() - dist]`.
- **I1.4 (AXML Chunk Loop Progress)**:
  `parse_axml` requires `csize >= 8 && pos + csize <= data.len()` before advancing `pos += csize`.
  *Proof sketch*: `csize >= 8` guarantees strict forward progress (`pos' >= pos + 8`), preventing infinite loops on `csize == 0`.
- **Counterexamples Found in Baseline `src/axml.rs` (Commit `686c3ac`)**:
  1. `parse_axml` L381, L396, L406 (string pool): After `if p >= pos + csize`, reading varint length bytes advances `p` by up to 3-4 bytes, allowing `p > pos + csize`, which makes `end = (p + len).min(pos + csize) < p` and **panics** on `&data[p..end]` (or `data[p]`).
  2. `parse_axml` L436 (`RES_XML_START_ELEMENT_TYPE`): `let atype = data[off + 15];` performs unchecked slice indexing; a truncated attribute entry (`off + 15 >= data.len()`) **panics** instead of returning `Err`.
  *(Reported to `@perf-shrink` on swarm board #6.)*

---

## 2. `/proc/<pid>/stat` Parsing with `)` in `comm` (`src/procfs.rs`)

- **I2.1 (Field-19 Nice Extraction)**:
  Linux `/proc/<pid>/stat` has format `<pid> (<comm>) <state> <ppid> ... <nice (field 19)> ...`, where `<comm>` is arbitrary 15-byte kernel task name that may contain spaces, `(`, and `)`.
  *Proof sketch*: Fields 3..52 are strictly numeric or single-character tokens containing no `)`. Therefore `stat_str.rfind(')')` uniquely identifies the closing parenthesis of `(<comm>)` even when `<comm>` contains `)` (e.g. `1234 (Binder:1_2)) S ...`). Splitting the suffix after `)` on ASCII whitespace places field 3 (`state`) at index `0` and field 19 (`nice`) at index `19 - 3 = 16`.

---

## 3. Manifest, `appslim.conf`, and 3-Host Identity (`src/manifest.rs`, `host/*/boot/appslim.conf`)

- **I3.1 (No-Activity / No-Auth Disable)**:
  Neither `SLIM_COMPONENTS` nor `host/*/boot/appslim.conf` ever targets `*Activity`, `*.account.*`, `*Login*`, `*Authenticator*`, main-process `ContentProvider`s, `:downloader`, `:sandboxed_process*`, or `:privileged_process*`.
- **I3.2 (62/62 Real 5.6.3.32 APK Coverage)**:
  All 62 `SLIM_COMPONENTS` entries exist in the real `com.dragon.read` `56332` (`5.6.3.32`) `AndroidManifest.xml` with matching component class name and target process.
- **I3.3 (3-Host `appslim.conf` & `appslim.sh` Identity)**:
  `host/pw6/boot/appslim.conf`, `host/k49/boot/appslim.conf`, and `host/legacy/boot/appslim.conf` (and corresponding `boot/lib/appslim.sh`) are byte-for-byte identical.

---

## 4. Parasite Kill-Cap -> `SIGSTOP` & Shutdown Liveness (`src/guard.rs`)

- **I4.1 (Kill-Cap Transition to `SIGSTOP`)**:
  For `com.dragon.read:*` parasites with `oom_score_adj >= 900` (never `< 900` perceptible/fg-service subprocesses), `GuardState::tick` issues at most `cfg.parasite_max_kills` `SIGKILL`s per `cmdline`. Once `kills >= cfg.parasite_max_kills`, it transitions to `SIGSTOP` (skipping if `p.state == 'T'` or `frozen_pids.contains(&p.pid)`), preventing `START_STICKY` respawn loops.
- **I4.2 (`SIGCONT` Thaw & Nice Restoration Liveness)**:
  `GuardState::shutdown()` drains `frozen_pids` and sends `SIGCONT` to every frozen PID, and drains `boosted_threads` restoring `(SCHED_OTHER, orig_nice, IOPRIO_CLASS_BE:4)` for every boosted/demoted thread.
  On foregrounding/un-caching (`oom_score_adj < 900` or protected), non-parasite frozen PIDs are thawed via `SIGCONT` on the next `tick()`.

---

## 5. Protected-Package Safety (`src/guard.rs`)

- **I5.1 (Never Freeze/Kill Protected Packages)**:
  Main process `com.dragon.read`, `com.android.*`, `android`, `com.veradroid.*`, and `cfg.excludes` are never `SIGSTOP`ped or `SIGKILL`ed by the 3-level memory guard.
- **Counterexample Found in Baseline `src/guard.rs` L112 (Commit `686c3ac`)**:
  `base.starts_with("android")` over-matches non-system third-party packages whose name begins with `"android"` (e.g., `"android.bloat"` or `"androidapp"`). Exact boundary requires `base == "android" || base.starts_with("android.")`.
  *(Reported to `@perf-shrink` on swarm board #6.)*

---

## 6. Thread QoS, Touch-Sprint Nice Restoration & Compact Hint Liveness (`src/guard.rs`)

- **I6.1 (Original Nice Preservation)**:
  `boosted_threads` records `th.nice` only on initial insertion; transitioning between normal foreground (`-8`) and touch-sprint (`-10`) updates the target nice without overwriting `orig_nice`. Thus `restore_all_threads()` and `shutdown()` always restore the exact pre-boost `nice`.
- **Counterexample Found in Baseline `src/guard.rs` L179 vs L273 (Commit `686c3ac`)**:
  `self.last_fg_ms = now_ms;` is executed unconditionally inside `if fanqie_fg`, so at L273 `now_ms - self.last_fg_ms` is always `0 < 5_000` whenever `fanqie_fg` is `true`. Consequently `compact_hints` is **unreachable dead code**.
  *(Reported to `@perf-shrink` on swarm board #6.)*

---

## 7. `SupBudget` Sliding-Window Liveness & Timestamp Overflow (`src/guard.rs`)

- **I7.1 (3-Burst / 120s -> 30s Cooldown -> Auto-Recovery)**:
  `SupBudget::allow(now_ms)` permits up to 3 bursts within 120,000 ms, then enters a 30,000 ms cooldown (`cooldown_until_ms = now_ms + 30_000`, `burst = 0`). For any `now_ms >= cooldown_until_ms`, `allow()` recovers to `true`.
- **Counterexample Found in Baseline `src/guard.rs` L73 & L125**:
  Raw `now_ms - self.last_restart_ms` and `now_ms - ts` (in `is_touch_sprint`) can overflow `i64` for extreme negative/positive timestamps; `saturating_sub` is required.

---

## 8. Domain Suffix-Boundary Safety (`shim/src/lib.rs`)

- **I8.1 (Exact Suffix-Boundary Match)**:
  `is_blocked_telemetry_host(host)` trims trailing `.`, compares ASCII case-insensitively against `BLOCKED_TELEMETRY_DOMAINS`, and requires `h.len() == s.len() || h[h.len() - s.len() - 1] == b'.'`.
  *Proof sketch*: Any sibling domain sharing a suffix without a dot separator (e.g. `notlog.snssdk.com` vs `log.snssdk.com`) has `b't' != b'.'` at the boundary byte and is never blocked. Reading, login, bookstore, long-poll/config, and image CDN domains (`reading.snssdk.com`, `passport.snssdk.com`, `api.fqnovel.com`, `p3-novel.byteimg.com`, `fanqienovel.com`, `frontier.snssdk.com`, `ichannel.snssdk.com`, `mon.snssdk.com`, `monsetting.toutiao.com`, `mcs.snssdk.com`) are strictly preserved alongside the 16 blocked telemetry domains.

---

## 9. `setpriority()` Clamp & Lock-Free 64-Slot TID Cache (`shim/src/lib.rs`)

- **I9.1 (Normal-Thread Deprioritization Clamp)**:
  When `which == PRIO_PROCESS && prio > 0 && is_fanqie_proc()`, if `classify_thread_cached(tid)` returns `None` (normal UI/render/network/decode thread), `prio` is clamped to `0`. Telemetry/noise threads (`Some(15 | 19)`) and negative/zero `prio` values pass through unclamped.
- **I9.2 (Lock-Free TID Cache Collision Safety)**:
  `G_TID_PRIO_CACHE: [AtomicU32; 64]` packs `((tid as u32) << 2) | code` for `0 < tid < (1 << 30)` and `code in {1, 2, 3}`.
  *Proof sketch*: Slot index is `tid & 63`. Two distinct TIDs `t1 != t2` colliding on `t1 & 63 == t2 & 63` have `(t1 << 2) != (t2 << 2)` in the upper 30 bits, so `(entry >> 2) == tid` rejects collisions (causing a safe `/proc/self/task/<tid>/comm` fallback) and never returns a false classification. `entry == 0` is unambiguously empty because `tid > 0`.

---

## 10. `errno` Preservation Across All Shim Hooks (`shim/src/lib.rs`)

- **I10.1 (`errno` Transparency)**:
  Hooked `setpriority`, `getaddrinfo`, `fsync`, `fdatasync`, and `syncfs` execute internal `procfs`/env/sysfs reads (`is_fanqie_proc`, `classify_thread_cached`, `fastio_should_skip`). On any fast-path return `0` or delegation to `RTLD_NEXT`, caller `errno` must be saved on entry and restored before returning (or before invoking `RTLD_NEXT`), except when the hook itself intentionally sets an error (`EBADF` on invalid fd, `EAI_NONAME` on blocked host).
- **Counterexample Found in Baseline `shim/src/lib.rs` (Commit `a176717`)**:
  Baseline hooks did not save/restore `errno` around internal `fs::read` / `fs::read_link` calls, clobbering caller `errno` (e.g., to `ENOENT` when `/dev/kfb/fastio` is absent). *(Being fixed by `@shim-perf`.)*

---

## 11. Binary `kfb/touch_ts` Sprint Window & `vdmemd` Coexistence (`src/guard.rs`)

- **I11.1 (Binary 8-Byte LE `kfb/touch_ts` Sprint Window)**:
  `is_touch_sprint` reads `$W/kfb/touch_ts` as an 8-byte little-endian `u64` monotonic millisecond timestamp (matching `input/vinput.c`), falling back to text `touch_ts`/`last_input_ms` only when absent. Touch sprint (`nice = -10`) triggers iff `ts <= now_ms && now_ms.saturating_sub(ts) <= sprint_ms` (`600 ms`); expired (`> 600 ms`) or future (`ts > now_ms`) timestamps stay at `-8`.
- **I11.2 (`vdmemd` Coexistence)**:
  When `$W/vdmemd.pid` names a live `/proc/<pid>` in `proc_root`, `GuardState::tick` skips general 3rd-party background `SIGSTOP`/OOM-`SIGKILL` so `vdfanqie` and `vdmemd` never collide, while retaining `com.dragon.read` thread QoS and `com.dragon.read:*` (`adj >= 900`) parasite containment.
