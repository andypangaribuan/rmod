# Security Model & Hardening Guide

This document describes the security controls built into `rmod` and how downstream services should configure opt-in protections.

---

## 1. Database & SQL Safety

- **Dynamic table identifier validation (`src/db/function.rs`, `src/db/repo.rs`):**
  - `Opt::table_name(...)` is validated by `validate_sql_identifier` before SQL execution or table substitution.
  - Only `table` or `schema.table` identifiers matching `^[A-Za-z_][A-Za-z0-9_$]*$` per segment are accepted; SQL injection payloads (`;`, whitespace, quotes, >2 segments) return `sqlx::Error::Configuration`.
- **PostgreSQL `search_path` GUC injection protection (`src/config/app_config.rs`):**
  - `DbConfig.schema` is validated by `validate_pg_schema` before passing `search_path` to `PgConnectOptions`, rejecting spaces and `-c` parameter injection.
- **Soft-delete predicate precedence (`src/db/function.rs`, `src/db/exec.rs`):**
  - Soft-delete filters always wrap user conditions as `WHERE deleted_at IS NULL AND (<condition>)` so `OR` clauses in user conditions cannot bypass soft-delete filtering.
- **Argument encoding integrity (`src/db/args.rs`):**
  - `PgArgs::build_inner()` propagates encode errors (`Result<PgArguments, sqlx::Error>`) instead of silently skipping failed binds and shifting `$N` placeholders.
- **SQL text built at runtime (`src/db/exec.rs`, `src/db/fetch.rs`):**
  - Since `sqlx 0.9`, `sqlx::query*` only accepts fixed SQL text. The `rmod::db` functions still accept any text because they wrap it in `AssertSqlSafe`, so sqlx does not check it: never put user input into the SQL text, always pass it through `args![...]`.
  - Code that calls `sqlx` directly with SQL text built at runtime uses `sqlx::QueryBuilder`.
- **Sensitive query argument redaction (`src/db/args.rs`):**
  - Pass `db::args_opt().redact_log()` on queries handling passwords, secrets, or tokens so `clog` records `["[REDACTED]"]` instead of raw bind values.
- **Tenant pool isolation (`src/store/db_store.rs`):**
  - Missing DB pool keys return an explicit error instead of falling back to DB #1.
- **Optional TLS (`src/config/model.rs`, `src/config/app_config.rs`, `src/lock/redis_lock.rs`):**
  - `DbConfig.ssl_mode`: optional (`disable`, `allow`, `prefer`, `require`, `verify-ca`, `verify-full`). `None` or empty preserves `sqlx` defaults.
  - `DbConfig.ssl_root_cert`: optional CA certificate file path (e.g., GCP Cloud SQL `server-ca.pem`). Since `sqlx 0.9`, each pool reads this file only once: restart the service after replacing the file.
  - `RedisLockConfig.use_tls`: optional `bool` (`Some(true)` enables verified Rustls TLS via `TcpTls` with `insecure: false`).
  - Up to `v1.0.46`, `verify-ca` and `use_tls` crashed the service at startup.
- **Never set `PGHOSTADDR` in a service:**
  - Since `sqlx 0.9`, this environment variable replaces the server address of every PostgreSQL pool (main, partner and lock databases), whatever `DbConfig.host` says.

---

## 2. Web & Reverse-Proxy Hardening

- **Anti-XSS HTML rendering (`src/fuse/fuse.rs`):**
  - Use `ctx.html(StatusCode::OK, rendered_html)` for HTML templates (`FuseHtml`).
  - `ctx.ok(status, string)` always responds with `text/plain` so untrusted text starting with `<` is never rendered as HTML.
- **Client IP spoofing defense (`src/fuse/r_context_client_ip.rs`):**
  - Configure trusted reverse-proxy IPs or CIDRs at startup:
    ```rust
    rmod::fuse::set_trusted_proxies(vec![
        "10.0.0.0/8".to_string(),
        "172.16.0.0/12".to_string(),
    ]);
    ```
  - All candidate header values (`CF-Connecting-IP`, `True-Client-IP`, `X-Real-IP`, `X-Forwarded-For`, RFC 7239 `Forwarded`) are strictly parsed as `std::net::IpAddr`.
  - `X-Forwarded-For` is scanned **right-to-left**, stopping at the first untrusted hop.
  - Remote (non-loopback) peers are blocked from spoofing loopback (`127.0.0.1` / `::1`) via forwarding headers.
  - The logged `client_ip` is this checked address. The original header stays in the logged `headers`.
- **Remove the internal headers at the public ingress:**
  - REST and gRPC endpoints take `X-User-Uid`, `X-Partner-Uid`, `X-Trace-Id` and `X-Parent-Uid` from every caller into the logs, because `rmod` cannot know which callers are internal (`fallback_stream` ignores the first two). Without this, anybody can write entries in the name of another user (nginx: `proxy_set_header X-User-Uid "";`). Never use `clog::Context` for permissions.
- **Body size limits (`src/fuse/fuse.rs`, `src/fuse/fuse_grpc.rs`, `src/http/http.rs`):**
  - Configurable via `RMOD_MAX_BODY_SIZE` (default `100 MiB`). Protobuf wire decoding enforces depth limits (`MAX_PROTO_DECODE_DEPTH = 32`).
- **gRPC reset limit (`src/fuse/fuse_grpc.rs`):**
  - The gRPC server closes a connection once it had to reset 1024 streams on it, for example because of broken requests. `tonic 0.14` has no such limit unless it is set, and then one client can fill the server's memory (RUSTSEC-2024-0003).
- **Nobody can delete log entries of others (`src/clog/worker.rs`):**
  - The log database refuses a whole batch if one entry has an ID over 20 characters or a zero character. `rmod` cuts such IDs and replaces zero characters before sending. Up to `v1.0.46`, one request with a long `X-Trace-Id` header removed all entries of the same batch.

---

## 3. Outbound HTTP Safety

- **Internal context header allowlist (`src/http/http.rs`):**
  - `x-trace-id`, `x-parent-uid`, `x-user-uid`, and `x-partner-uid` are **only** attached automatically when calling loopback (`127.0.0.1`, `localhost`, `::1`) or hosts explicitly registered at startup:
    ```rust
    rmod::http::set_internal_domains(vec![
        "http://internal-service:10101".to_string(),
        ".svc.cluster.local".to_string(),
    ]);
    ```
  - External third-party APIs never receive internal user/partner/trace headers unless passed explicitly in `headers`.
- **Redirect downgrade protection (`src/http/http.rs`):**
  - Custom `reqwest::redirect::Policy` caps redirects at 10 hops and stops `HTTPS → HTTP` protocol downgrades.

---

## 4. Cryptography, Passwords & JWT

- **AEAD encryption (`src/util/crypto.rs`):**
  - Use `encrypt_aead` / `decrypt_aead` (base64 key/output) or `encrypt_aead_bytes` / `decrypt_aead_bytes` (raw bytes) for all new encryption. Each encryption generates a fresh 12-byte random nonce from the OS RNG and prepends it to the AES-256-GCM ciphertext (`[nonce | ciphertext | tag]`).
  - Legacy `encrypt*` / `decrypt*` (caller-supplied IV) remain solely for backwards compatibility with existing protocols/data.
- **Argon2id verification bounds (`src/util/crypto.rs`):**
  - `argon2id_match` strictly requires `Algorithm::Argon2id`, `Version::V0x13`, memory `8 MiB..=256 MiB` (`8192..=262144` KiB), iterations `1..=20`, and parallelism `1..=16`, blocking both weak-hash downgrades and high-memory DoS payloads.
- **JWT validation (`src/util/jwt.rs`):**
  - `encode(...) -> Result<String, String>` rejects empty/whitespace secrets and uses overflow-safe timestamp arithmetic (`Claims.{iat,exp}: i64`).
  - `decode(...)` rejects empty/whitespace secrets, enforces header `alg == "HS256"`, validates `typ == "JWT"` when present, rejects any `crit` header extensions, verifies HMAC-SHA256 in constant time, and rejects `exp <= now`.
  - Use `decode_with_issuer(token, secret, expected_iss)` when cross-service token isolation is required.
- **TLS provider (`src/util/tls.rs`):**
  - Uses `rustls::crypto::aws_lc_rs::default_provider()` (post-quantum capable; replaces deprecated `ring::default_provider()`).

---

## 5. Configuration Parsing (`ZX_ENV`)

- `src/util/env.rs` parses `ZX_ENV` without corrupting passwords containing `#` (inline `#` comments on unquoted values only trigger when preceded by whitespace), preserves leading/trailing spaces inside quotes, supports `\"` and `\\` escapes in double-quoted strings, and trims OS environment values in numeric/bool parsers.
