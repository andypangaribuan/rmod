# rmod — Agent Guidelines

`rmod` is a shared Rust 2024 core library (`rust-toolchain.toml`: `1.100.0`) with a companion proc-macro crate (`rmod-macros`). Downstream services consume `rmod` both directly and as a dependency proxy (`extern crate rmod as sqlx`, `chrono`, `serde`, `tokio`, `tonic`, `rust_decimal`, `rust_decimal_macros`).

Treat every public API change, struct field addition, or dependency major bump as potentially breaking across multiple production services.

---

## Devbox Environment & Commands

**Always use the pinned Devbox Rust 1.100 toolchain** (never rely on a global Rust installation). Reference: `.taskfile` (`__shell`, lines 51–86).

- Check if already inside Devbox: `DEVBOX_SHELL_ENABLED=1` (with `RUSTUP_HOME=~/.devbox/global/rust-1.100/.rustup` and `CARGO_HOME=~/.devbox/global/rust-1.100/.cargo`).
- Interactive shell: `./.taskfile shell` (starts the Nix daemon if needed and enters `devbox shell --config ~/.devbox/global/rust-1.100/devbox.json`).
- Non-interactive one-shot command (preferred for agents when not already in Devbox):
  ```bash
  devbox run --config ~/.devbox/global/rust-1.100/devbox.json -- <command>
  ```

```bash
task check                                           # cargo check; cargo build; cargo clippy && cargo fmt --check
cargo clippy --all-targets                           # lint library + all tests
cargo clippy --manifest-path rmod-macros/Cargo.toml --all-targets
task test                                            # cargo test -q -- --test-threads=1
```

- `lock::dist::tests::test_dist_lock_pg_combined` connects to the local Postgres container on `127.0.0.1:15432` (configured in `res/compose/`) and skips automatically if not running.
- `http::tests::*` spin up a local `axum` mock server on `127.0.0.1:0`; an active `HTTP_PROXY` without loopback bypass will intercept those tests.
- `tests/central_log.rs` checks the central logs of real requests. It is its own test program because `clog::init` cannot be undone.
- All hand-written code and tests must compile with **0 warnings**.

---

## Intentional Design Invariants (Do NOT "Fix" or Remove)

These behaviors are deliberate production design choices. Do not alter them unless explicitly instructed:

1. **Unredacted / uncapped `API_INCOMING` headers (`src/fuse/fuse.rs`):** Incoming request headers are intentionally logged verbatim to the strictly-authorized central logging service (`clog`) so engineers can reproduce downstream/partner API issues. Do not redact or truncate logged header values.
2. **Read-replica-to-primary fallback on `select*` (`src/db/fetch.rs`):** `select`, `select_on`, `select_all`, and `select_all_on` intentionally retry on the primary (write) pool when a read replica returns `RowNotFound` or empty results. This mitigates replication lag on managed PostgreSQL read replicas (e.g., GCP Cloud SQL).
3. **Numeric `FCT` JSON format & float operators (`src/fct/fct.rs`):** `FCT::to_json()` and `FCT::to_json_val()` must continue emitting JSON numbers (not strings) to preserve external API wire contracts. Keep `f32`/`f64` arithmetic operators (`impl_op_float!`) intact; use `checked_{add,sub,mul,div,rem}` for fallible/overflow-safe math.
4. **Legacy AES-GCM helpers (`src/util/crypto.rs`):** Keep `encrypt`, `decrypt`, `encrypt_raw`, `decrypt_raw`, `encrypt_bytes`, `decrypt_bytes`, `encrypt_as_bytes`, and `decrypt_from_bytes` intact for backwards compatibility with existing protocols and stored ciphertexts. Use `encrypt_aead*` / `decrypt_aead*` (random 12-byte nonce from the OS RNG) for all new encryption features.
5. **Sync `Tx::rollback(&self)` (`src/db/tx.rs`):** Keep synchronous `rollback(&self)` intact because callers rely on `defer! { tx.rollback() }`. `rollback_async(&self)` is available for explicit async rollbacks.
6. **Shutdown exit (`src/util/lifecycle.rs`):** Keep `std::process::exit(0)` in `graceful_shutdown` so background jobs/loops do not stall pod termination until `SIGKILL`.

---

## Security & Reliability Invariants (Maintain Strictly)

- **No cross-tenant DB fallback (`src/store/db_store.rs`):** Never fall back to DB pool #1 when a requested pool `key` does not exist. Always use `try_get_pools_pair` / `try_db*` so missing keys return an explicit `Err`.
- **SQL & PG config safety (`src/db/function.rs`, `src/db/repo.rs`, `src/config/app_config.rs`):**
  - Validate dynamic `Opt::table_name` via `validate_sql_identifier` (max `schema.table`, alphanumeric/`_`/`$`).
  - Validate PostgreSQL `schema` via `validate_pg_schema` to block `-c` GUC injection.
  - Keep soft-delete precedence as `WHERE deleted_at IS NULL AND (<user condition>)`.
  - Propagate `PgArgs::build_inner()?` errors instead of swallowing bind failures.
  - Keep `DbConfig::{ssl_mode, ssl_root_cert}` and `RedisLockConfig::use_tls` optional (`None` = preserve default driver behavior).
- **Explicit HTML rendering (`src/fuse/fuse.rs`):** Only `FuseHtml` (`ctx.html(status, body)`) renders `text/html`. Plain `String` responses must always render `text/plain` (never sniff leading `<`).
- **Client IP spoofing defense (`src/fuse/r_context_client_ip.rs`):** Validate all header IPs as strict `IpAddr`, scan `X-Forwarded-For` right-to-left using `fuse::set_trusted_proxies(...)`, and reject remote peers spoofing loopback (`127.0.0.1` / `::1`). The logged `client_ip` uses the same function.
- **gRPC reset limit (`src/fuse/fuse_grpc.rs`):** Keep `http2_max_local_error_reset_streams(Some(1024))` in `server_builder()`. When it is left unset, `tonic 0.14` removes hyper's default limit and one client that sends broken requests can fill the server's memory (RUSTSEC-2024-0003).
- **gRPC client limits (`src/util/grpc_client.rs`):** `connect` gives up after 10 s (connecting, TLS handshake included) and after 30 s (each call). Without them, a frozen server blocks its callers forever. Calls that need more time use `connect_with_timeout`.
- **Central log delivery (`src/clog/worker.rs`):** Never block or fail the caller. A failed batch stays in memory and is sent again unchanged, see ADR-010. Keep the limits (1 MB per batch, 64 MB in memory) and `make_storable`: the log database refuses a whole batch because of one ID over 20 characters or one zero character, and every client can send both.
- **Log context in new tasks (`src/clog/mod.rs`):** A new task has no `LOG_CTX`, so its logs lose the trace ID. `future_burst`, `FuturePool` and `defer_async!` pass it on; wrap other spawned futures in `clog::with_current_ctx(...)`.
- **Bodies that break off (`src/util/body.rs`):** The reader of an incomplete HTTP body must get an error, and the log a status 500. Never pass it on as an empty or complete body.
- **Outbound HTTP safety (`src/http/http.rs`):** Only attach internal context headers (`x-trace-id`, `x-parent-uid`, `x-user-uid`, `x-partner-uid`) to loopback or hosts registered via `http::set_internal_domains(...)`. Block HTTPS→HTTP redirect downgrades.
- **Crypto & JWT (`src/util/crypto.rs`, `src/util/jwt.rs`):** Keep Argon2id strict validation (`Algorithm::Argon2id`, `Version::V0x13`, `m`: 8–256 MiB, `t`: 1–20, `p`: 1–16) and JWT strict header validation (`alg == "HS256"`, reject `crit`, non-empty secret, `exp <= now` rejected).
- **Distributed locks (`src/lock/`):** PG advisory lock keys use SHA-256 over `schema:key` (`hash_lock_key`). Any change to the lock hash scheme requires coordinated maintenance-window deployment across all services sharing a lock DB.
- **Cache registries (`src/cache/`):** Keep `TTL_GROUPS` and `EXP_GROUPS` in separate statics and preserve `add_group_ttl` / `add_group_exp` signatures (`maximum_capacity: i64`, where `<= 0` means unbounded).
- **TLS crypto provider:** Use `rustls::crypto::aws_lc_rs::default_provider()` (not deprecated `ring::default_provider()`). Keep `"ring"` enabled on `rustls` in `Cargo.toml` for backwards compatibility. With both enabled, `rustls` panics if no provider was chosen: call `util::tls::ensure_crypto_provider()` before gRPC, PostgreSQL (`verify-ca`) or Redis use TLS.

---

## Dependency Guardrails

- **Do NOT major-bump without explicit coordination across all consumers:**
  - `sqlx` (`0.9.x`) — re-exported via `extern crate rmod as sqlx`
  - `tonic` / `tonic-health` / `tonic-prost` (`0.14.x`) and `prost` (`0.14.x`) — coupled to `src/fuse/fuse_grpc.rs` (`tonic::body::Body`), pre-generated `src/grc/*.rs` files, and the `body` / `codec` / `codegen` modules in `src/lib.rs`, which keep old gRPC files of the services working
  - `askama` (`0.16.x`) — re-exported into downstream HTML template crates
- Semver-compatible patch/minor updates and internal-only crate bumps are safe once `task check && task test` pass.

---

## Module Map (`src/`)

| Module | Responsibility |
|---|---|
| `cache` | In-memory Moka caches (`ttl_cache`, `exp_cache`) with invalidation & single-flight `get_or_try_insert_*` |
| `clog` | Central gRPC log batching and delivery (`worker`), context propagation (`LOG_CTX`, `with_current_ctx`), pod metadata, stacktrace cleaning |
| `config` | `DbConfig`, `RedisLockConfig`, DB pool setup, PG/Redis lock setup, `--healthcheck` (REST + gRPC) |
| `conv` | DateTime formatting (`time_parse`, `try_time_parse`) |
| `db` | PostgreSQL query/exec/fetch/select/count, `Repo<T>`, `PgArgs`/`Opt`, `Tx` |
| `fct` | `FCT` (`rust_decimal::Decimal` wrapper) + `fct!` macro + checked & float arithmetic |
| `fuse` | Axum REST framework (`Fuse`, `FuseRContext`, `FuseHtml`, client IP) & gRPC interceptor (`fuse_grpc`) |
| `future` | Bounded async concurrency (`FuturePool`, `FutureBurst`, `vmove!`) |
| `grc` | Generated `prost`/`tonic` gRPC definitions for `clog` (`grc_clog.rs`) |
| `http` | Shared `reqwest` client, domain timeouts, internal-domain header allowlist, redirect safety |
| `job` | Periodic background job scheduler |
| `lock` | Distributed locks (`DistLock`, `extend`, `unlock`) over PostgreSQL advisory xact locks or Redis Lua |
| `store` | Global DB pool registry (`db_store`) and shared runtime config vars (`var_store`) |
| `time` | Chrono/Tokio time helpers, timezone formatting (`try_format`), duration parsing (`try_to_delta`, `try_to_duration`) |
| `types` | `ArcX<T>` interior-mutable shared wrapper + `arcx!` macro |
| `uid` | Timestamp-prefixed Base62 unique IDs |
| `util` | `crypto` (AES-GCM, AEAD, Argon2id), `jwt`, `env` (`ZX_ENV`), `defer!`, `ext`, `grpc_client`, `lifecycle`, `support` |

---

## Documentation (`docs/`)

Read these on demand when you need deeper context:

- [Architecture](docs/architecture.md) — crate structure, dependency-proxy pattern, request/gRPC/DB/logging dataflow
- [Design Decisions](docs/design-decisions.md) — ADRs for intentional behaviors and production invariants
- [Security](docs/security.md) — security controls, opt-in hardening configs, and crypto/JWT/SQL rules
- [Testing & Release](docs/testing-and-release.md) — Devbox usage, local Postgres test compose setup, and release checklist
