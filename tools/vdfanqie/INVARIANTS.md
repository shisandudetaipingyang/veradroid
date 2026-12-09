# `vdfanqie` Invariants (Executable Source of Truth)

All 17 invariants (`I1.1`–`I11.2`) are enforced and regression-tested directly in `tools/vdfanqie/tests/properties_and_invariants.rs` (15 xorshift64 property tests, 1,000+ cases each) and `tools/vdfanqie/shim/src/lib.rs`:

- **Bounds & Overflow**: Checked ZIP/Inflate/AXML bounds (`I1.1–I1.4`), `rfind(')')` `/proc/<pid>/stat` field-19 nice (`I2.1`), `saturating_sub` timestamps (`I11.1`).
- **Safety**: Protected packages & `vdmemd` coexistence (`I5.1`, `I11.2`), `adj >= 900` parasite kill-cap -> `SIGSTOP` (`I4.1`), `SIGCONT` thaw + nice restore on exit (`I4.2`).
- **Shim**: 16-domain suffix boundary (`I8.1`), `setpriority` clamp + 64-slot TID cache (`I9.1–I9.2`), `errno` preservation (`I10.1`).
