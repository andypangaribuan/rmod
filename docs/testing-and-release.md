# Testing & Release Guide

---

## 1. Devbox Toolchain Setup

`rmod` pins Rust `1.100.0` (Edition 2024) via Devbox (`~/.devbox/global/rust-1.100/devbox.json`). Do not use a global system Rust installation.

Enter the Devbox shell using `.taskfile` (`__shell` in `.taskfile`, lines 51–86):

```bash
./.taskfile shell
```

When `DEVBOX_SHELL_ENABLED=1` is already set, you are inside the Devbox environment. For non-interactive single commands outside the shell:

```bash
devbox run --config ~/.devbox/global/rust-1.100/devbox.json -- cargo test -q -- --test-threads=1
```

Environment paths managed by Devbox:
- `RUSTUP_HOME`: `~/.devbox/global/rust-1.100/.rustup`
- `CARGO_HOME`: `~/.devbox/global/rust-1.100/.cargo`
- `LIBRARY_PATH`: `~/.devbox/global/rust-1.100/.devbox/nix/profile/default/lib`

---

## 2. Running Checks & Tests

```bash
# Format, compile, build, and lint
task check
cargo clippy --all-targets
cargo clippy --manifest-path rmod-macros/Cargo.toml --all-targets

# Run full test suite (single-threaded for env/global-state test isolation)
task test
```

### Local PostgreSQL Container (Distributed Lock Tests)

`lock::dist::tests::test_dist_lock_pg_combined` tests real PostgreSQL advisory transaction locks against `127.0.0.1:15432` (and skips automatically if Postgres is not reachable).

To start the local Postgres 18 test container defined in `res/compose/compose.yml`:

```bash
cd res/compose
docker compose up -d
./.taskfile create-db
```

### Central Log Test

`tests/central_log.rs` starts a REST server and a log service on `127.0.0.1` and checks which log entries arrive for real requests. It is a separate test program, because `clog::init` cannot be undone and would change the other tests.

### HTTP Mock-Server Tests

`http::tests::*` start a local `axum` mock server on `127.0.0.1:0` and test GET/POST/PUT/PATCH/DELETE and timeout behavior.
- If `HTTP_PROXY` is set in your shell without excluding `127.0.0.1`, `reqwest` will route loopback calls through the proxy and fail these tests.
- Run `cargo test --lib http::tests` in a normal shell (without loopback proxying) before tagging a release.

---

## 3. Release & Tagging Checklist

1. **Verify `rmod` cleanly (0 warnings, all tests green):**
   ```bash
   cargo fmt --check
   cargo clippy --all-targets
   cargo clippy --manifest-path rmod-macros/Cargo.toml --all-targets
   cargo build
   cargo test -q -- --test-threads=1
   ```
2. **Verify downstream consumers against local path:**
   - Temporarily switch downstream `Cargo.toml` files to `rmod = { path = "/path/to/rmod" }` and run `cargo check --all-targets && cargo fmt --check` on every consumer.
3. **Commit, tag, and push `rmod`:**
   ```bash
   git add -A
   git commit -m "release: v1.0.xx"
   git tag v1.0.xx
   git push origin main --tags
   ```
4. **Update downstream `Cargo.toml` back to the GitHub tag:**
   - Comment out `path = ...` and point `git = "https://github.com/andypangaribuan/rmod", tag = "v1.0.xx"`.
5. **Coordinated deployment check:**
   - If a release modifies PostgreSQL advisory lock key hashing (`src/lock/pg_lock.rs`) or shared wire formats, deploy all affected services together during a maintenance window.
