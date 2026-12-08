# rmod Architecture

`rmod` is a shared Rust 2024 core runtime and toolkit crate (plus its companion proc-macro crate `rmod-macros`) that standardizes HTTP/gRPC serving, PostgreSQL access, distributed locking, centralized logging, caching, cryptography, decimal math, and operational lifecycle across microservices.

---

## 1. Crate Structure

```text
rmod/
├── Cargo.toml                  # Core library crate (Rust 2024, pinned 1.100.0)
├── rmod-macros/                # Proc-macro crate (#[rmod::fuse_handler])
├── res/compose/                # Local PostgreSQL 18 container for lock tests
├── docs/                       # Architecture, ADRs, security, testing/release docs
└── src/
    ├── lib.rs                  # Public module tree + dependency proxy re-exports
    ├── cache/                  # Moka in-memory caches (TTL & per-key EXP registries)
    ├── clog/                   # Centralized gRPC log batcher & LOG_CTX propagation
    ├── config/                 # DbConfig, RedisLockConfig, pool/lock setup, healthcheck
    ├── conv/                   # Date/time formatting helpers
    ├── db/                     # PostgreSQL fetch/select/exec/update/count, Repo<T>, Tx, PgArgs
    ├── fct/                    # FCT fixed-point decimal wrapper & fct! macro
    ├── fuse/                   # Axum REST framework (Fuse, FuseRContext, FuseHtml) & gRPC middleware
    ├── future/                 # Bounded concurrency (FuturePool, FutureBurst, vmove!)
    ├── grc/                    # Generated tonic/prost bindings for central log gRPC
    ├── http/                   # Shared reqwest client, domain timeouts, internal header propagation
    ├── job/                    # Periodic background job scheduler
    ├── lock/                   # Distributed locks (PG advisory xact locks & Redis Lua locks)
    ├── store/                  # Global DB pool registry & shared runtime config store
    ├── time/                   # Chrono/Tokio time & duration utilities
    ├── types/                  # ArcX<T> interior-mutable shared wrapper & arcx! macro
    ├── uid/                    # Timestamp-prefixed Base62 ID generator
    └── util/                   # crypto, jwt, env (ZX_ENV), defer!, ext, grpc_client, lifecycle, support
```

---

## 2. Dependency Proxy Pattern

Downstream services avoid version drift by importing core runtime crates through `rmod` (`src/lib.rs`):

```rust
extern crate rmod as chrono;
extern crate rmod as rust_decimal;
extern crate rmod as rust_decimal_macros;
extern crate rmod as serde;
extern crate rmod as sqlx;
extern crate rmod as tokio;
extern crate rmod as tonic;
```

Key re-exports:
- **Async & Web:** `tokio`, `axum`, `axum_extra::extract::cookie::CookieJar`, `tower`, `tower_http`, `askama`, `http`, `bytes`
- **gRPC & Proto:** `tonic`, `tonic_health`, `prost`
- **Database & Serialization:** `sqlx` (`FromRow`, `Type`, `Encode`, `Decode`, `Row`, `Error`), `serde`, `serde_json` (as `rmod::json`), `rust_decimal`, `rust_decimal_macros`, `chrono`, `chrono_tz`
- **TLS:** `rustls` (with `aws_lc_rs` default provider + `ring` enabled for backwards compatibility)

Because derive macros (`#[derive(sqlx::FromRow)]`, `#[derive(Serialize)]`, `#[derive(Template)]`) expand against these re-exports, major bumps of `sqlx`, `tonic`/`prost`, or `askama` affect downstream code directly.

---

## 3. Request, Data & Telemetry Flow

```mermaid
flowchart LR
    Client["Client / Proxy"] --> Fuse["fuse (Axum REST / Tonic gRPC)"]
    Fuse --> ClientIP["r_context_client_ip\n(trusted proxies)"]
    Fuse --> LogCtx["clog::LOG_CTX\n(trace_id, user_uid, partner_uid)"]
    LogCtx --> Handler["#[rmod::fuse_handler]\nPrecondition -> Handler -> Defer"]
    Handler --> DB["db / Repo<T> / Tx\n(store::db_store)"]
    Handler --> Lock["lock::DistLock\n(PG Advisory / Redis Lua)"]
    Handler --> Cache["cache\n(TTL_GROUPS / EXP_GROUPS)"]
    Handler --> OutHTTP["http\n(reqwest + internal allowlist)"]
    DB --> PG[("PostgreSQL\nWrite / Read Pools")]
    Lock --> LockBackend[("PG Lock DB / Redis")]
    Fuse --> ClogBatch["clog gRPC Batcher"]
    DB --> ClogBatch
    Lock --> ClogBatch
    OutHTTP --> ClogBatch
    ClogBatch --> ClogSvc["Central Log Service (gRPC)"]
```

### Core Subsystem Mechanics

- **Web & gRPC (`fuse` + `rmod-macros`):**
  - `#[rmod::fuse_handler]` wraps `async fn handler(ctx: &mut FuseRContext) -> FuseResult` into a `BoxFuture` function pointer (`FuseHandler`), preserving the parameter name.
  - Every route runs `precondition` → `handlers` → `defer`, scoped inside `clog::LOG_CTX` (`tokio::task_local!`) so DB queries, distributed locks, and outbound HTTP calls automatically inherit `trace_id`, `parent_uid`, `user_uid`, and `partner_uid`.
  - Responses dispatch by concrete `Arc<dyn Any>` type: `FuseHtml` (`ctx.html(...)`) renders `text/html`; `String`/`&'static str` renders `text/plain`; `serde_json::Value` renders JSON; `Vec<u8>` renders raw bytes.
- **Database (`db` + `store::db_store`):**
  - `store::db_store` holds named write/read pool pairs indexed by string key (supporting multi-tenant/partner databases).
  - `db::fetch*` / `db::query*` / `db::select*` / `db::count*` read from the read pool when configured; `db::exec*` / `db::update*` / `db::tx*` always use the write pool.
  - `PgArgs<T>` records bind values as reusable closures so queries can be retried cleanly (e.g., primary fallback on read-replica miss) without moving arguments.
- **Distributed Locks (`lock`):**
  - Single global backend selected at startup (`config::pg_lock` or `config::redis_lock`).
  - **PostgreSQL mode:** Acquires `pg_try_advisory_xact_lock(k1, k2)` inside a real `sqlx::Transaction` using deterministic SHA-256 keys scoped by `schema:key`. Multi-key locks sort & deduplicate keys to avoid deadlocks; rollback or `Drop` releases all locks atomically.
  - **Redis mode:** Uses `SET key uid NX PX ttl`, exponential jittered backoff, atomic Lua check-and-`DEL` unlock, and atomic Lua check-and-`PEXPIRE` lease extension (`DistLock::extend`).
- **In-Memory Cache (`cache`):**
  - Two isolated Moka registries: `TTL_GROUPS` (group-wide TTL) and `EXP_GROUPS` (per-entry custom expiry via `CustomExpiry`).
  - Supports point/full invalidation (`invalidate_*`, `invalidate_all_*`, `remove_group_*`) and single-flight stampede protection (`get_or_try_insert_*`).
- **Central Logging (`clog`):**
  - Non-blocking channel (`mpsc`) batches `LogEntry` payloads by count/byte size/interval and ships them over gRPC (`grc_clog::LogServiceClient`) with `flush()` hooked into graceful shutdown.
- **Lifecycle & Healthcheck (`config` + `util::lifecycle` + `util::ext`):**
  - `--healthcheck` CLI flag probes `APP_PORT_GRPC` (gRPC Health v1) and/or `APP_PORT_RESTFUL` (`GET /healthz`) on `u16` ports and exits `0`/`1`.
  - `lifecycle::graceful_shutdown` broadcasts shutdown to servers, runs registered `before_graceful_shutdown` callbacks (e.g., `clog::flush()`), and exits cleanly.
