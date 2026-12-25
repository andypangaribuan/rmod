---
name: rmod-verify-and-upgrade
description: >-
  Run full verification (format, clippy, build, unit/integration tests) and safely
  evaluate or upgrade dependencies in the rmod Rust library. Use when verifying edits,
  auditing security/bugs, upgrading Cargo.toml crates, or preparing a new rmod release.
---

# rmod Verification & Dependency Upgrade Runbook

## 1. Full Verification Sequence

Run inside `/Users/apangaribuan/ark/repo/gh/rmod` using the pinned Devbox Rust 1.100 toolchain (`.taskfile` `__shell`, lines 51–86). If `DEVBOX_SHELL_ENABLED=1` is not set, wrap commands with `devbox run --config ~/.devbox/global/rust-1.100/devbox.json -- <cmd>` (or enter `./.taskfile shell`).

1. Format & lint both crates (`rmod` and `rmod-macros`):
   ```bash
   cargo fmt && cargo fmt --check
   cargo clippy --all-targets
   cargo clippy --manifest-path rmod-macros/Cargo.toml --all-targets
   ```
   Confirm **0 warnings** across both crates.

2. Build & run all unit/integration tests:
   ```bash
   cargo build
   cargo test -q -- --test-threads=1
   ```
   - Ensure the local Postgres container on `127.0.0.1:15432` is running if verifying `lock::dist::tests::test_dist_lock_pg_combined`.
   - Note: In sandboxed shells where `HTTP_PROXY` intercepts `127.0.0.1`, run `cargo test --lib -- --skip http::tests` inside the sandbox and ask the user to run `cargo test --lib http::tests` in their normal Devbox shell.

3. Check `git status` and `git diff --stat` to ensure no stray scratch files or unintended lockfile churn remain.

---

## 2. Dependency Upgrade Safety Matrix

Before upgrading crates in `Cargo.toml`, classify each crate:

- **Tier 1 — Semver-compatible patch/minor (drop-in safe):**
  `chrono`, `tokio`, `tower`, `axum`, `serde`, `serde_json`, `serde_path_to_error`, `futures-util`, `rand`, `rust_decimal`, `rust_decimal_macros`, `reqwest`, `rustls`, `http`, `bytes`, `http-body-util`, `chrono-tz`, `percent-encoding`, `redis`, `moka`, `dashmap`, `tracing`, `mime_guess`, `hostname`, `local-ip-address`.
- **Tier 2 — Internal-only or stable-subset major/minor (verify `rmod` + downstream compile):**
  `base64`, `socket2`, `axum-extra` (check `CookieJar::from_headers` + `.get`), `tower-http` (must match `axum` + `tower` + `http` versions).
- **Tier 3 — Internal-only RustCrypto generation (requires internal edits in `crypto.rs`, `jwt.rs`, `pg_lock.rs`):**
  `sha2`, `hmac`, `aes-gcm`, `argon2` — upgrade together as a group when migrating to newer `digest`/`aead` traits. The fixed values from `v1.0.43` in the crypto, JWT and lock-key tests must keep passing unchanged: they prove that stored passwords, secrets, tokens and shared locks still work.
- **Tier 4 — Breaking re-exports (DO NOT bump without explicit user approval & coordinated downstream migration):**
  - `sqlx` (`0.9.x` → `0.10+`): re-exported via `extern crate rmod as sqlx` in all downstream services. (`0.8.6` → `0.9.1`: SQL text built at runtime and passed directly to `sqlx::query*` no longer compiles; `sqlx::QueryBuilder` works with both versions. One line each in `clog-v3`, `bastiq/console`, `supervise/engine` and `supervise/web`.)
  - `tonic` / `tonic-health` (`0.12.x` → `0.13+`) & `prost` (`0.13.x` → `0.14+`): removes `tonic::body::BoxBody` (breaks `src/fuse/fuse_grpc.rs`) and requires regenerating all `grc_*.rs` files in `rmod`, `clog-v3`, `asset-price-service`, and `partner-api`.
  - `askama` (`0.16.x` → `0.17+`): re-exported into every project with HTML templates (`partner-console`, `partner-dashboard`, `rmod-console`, `bastiq/console`, `bastiq/proxy`, `supervise/web`); build all of them before bumping. (`0.15.6` → `0.16.1` needed no template or code changes.)

### Special Deprecation Checks
- Never switch back to deprecated `rustls::crypto::ring::default_provider()` (deprecated in `rustls 0.23.48`); always use `rustls::crypto::aws_lc_rs::default_provider()`. Keep `"ring"` enabled in `rustls` features for backwards compatibility.
- Keep `[lints.clippy] result_large_err = "allow"` in `Cargo.toml` while on `tonic 0.12.x`.
