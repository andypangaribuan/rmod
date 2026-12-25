# Design Decisions (ADRs)

This document records intentional design choices in `rmod`. Treat these as deliberate production invariants rather than accidental bugs.

---

## ADR-001: Unredacted & Uncapped `API_INCOMING` Headers in Central Logs
- **Location:** `src/fuse/fuse.rs`
- **Decision:** Incoming HTTP request headers are serialized verbatim (no redaction and no value truncation) into `API_INCOMING` central log entries. Multi-value headers are normalized into JSON arrays (`Value::Array`).
- **Rationale:** Access to the central logging service (`clog`) is strictly restricted to authorized engineers. Full request headers are required to reproduce partner and external API integration bugs accurately.
- **Constraint:** Do not redact, mask, or cap `API_INCOMING` header values unless explicitly requested.

---

## ADR-002: Read-Replica-to-Primary Fallback on `select*`
- **Location:** `src/db/fetch.rs`
- **Decision:** `select`, `select_on`, `select_all`, and `select_all_on` execute against the read replica first and automatically retry on the primary (write) pool when the read replica returns `RowNotFound` or an empty `Vec`.
- **Rationale:** Managed PostgreSQL read replicas (such as GCP Cloud SQL) exhibit replication lag. Falling back to primary prevents transient read-after-write misses on custom queries without forcing all reads onto the primary pool.
- **Constraint:** Keep this fallback intact. Callers needing guaranteed primary reads upfront can also set `db::args_opt().force_rw()`.

---

## ADR-003: Numeric `FCT::to_json()` Format & Float Operators
- **Location:** `src/fct/fct.rs`
- **Decision:**
  - `FCT::to_json()` and `FCT::to_json_val()` emit JSON numbers (not JSON strings). A JSON number keeps 15 to 17 digits, a longer value is rounded: send `to_string()` where every digit counts.
  - `FCT` retains `f32`/`f64` arithmetic operators (`+`, `-`, `*`, `/`, `%` via `impl_op_float!`), while also exposing overflow/zero-safe `checked_{add,sub,mul,div,rem}`.
- **Rationale:** External REST and clearing wire contracts expect numeric JSON fields, and downstream financial calculations rely on existing `FCT` + float convenience operators.
- **Constraint:** Do not change `to_json()` to strings and do not remove float arithmetic operators. Prefer `checked_*` for new fallible calculations.

---

## ADR-004: Explicit `FuseHtml` Instead of HTML Auto-Sniffing
- **Location:** `src/fuse/fuse.rs`
- **Decision:** Only `FuseHtml` (constructed via `ctx.html(status, body)`) produces `Content-Type: text/html`. Plain `String` and `&'static str` bodies always render `text/plain`, even if they start with `<`.
- **Rationale:** Sniffing leading `<` on arbitrary string/error responses creates reflected XSS risks. Explicit `ctx.html(...)` makes HTML rendering opt-in and unambiguous while keeping Askama page handlers clean.

---

## ADR-005: Strict Tenant DB Key Lookup (No Fallback to Pool #1)
- **Location:** `src/store/db_store.rs`, `src/db/{fetch,exec,tx}.rs`
- **Decision:** Missing pool keys in `try_db_on`, `try_db_read_on`, and `try_get_pools_pair` return an explicit `Err` instead of falling back to the first initialized database pool.
- **Rationale:** In multi-tenant deployments where each partner has its own DB pool key, silently falling back to pool #1 causes cross-tenant data reads or writes if a pool key is uninitialized or misconfigured.

---

## ADR-006: Legacy AES-GCM Retained Alongside Randomized-Nonce AEAD
- **Location:** `src/util/crypto.rs`
- **Decision:** Preserve legacy deterministic-IV AES-256-GCM helpers (`encrypt`, `decrypt`, `encrypt_raw`, `decrypt_raw`, `encrypt_bytes`, `decrypt_bytes`, `encrypt_as_bytes`, `decrypt_from_bytes`) and provide `encrypt_aead*` / `decrypt_aead*` (random 12-byte nonce from the OS RNG, prepended to ciphertext) for new code.
- **Rationale:** Existing partner auth protocols and encrypted database credentials stored in production rely on `encrypt_raw` / `decrypt_raw`. Removing them would break production decryption.

---

## ADR-007: SHA-256 + Schema-Isolated PostgreSQL Advisory Lock Keys
- **Location:** `src/lock/pg_lock.rs`
- **Decision:** PostgreSQL advisory lock keys are computed by hashing `"{schema}:{key}"` with `SHA-256` and taking the first 8 bytes as big-endian `(i32, i32)`.
- **Rationale:** Replaces unkeyed `SipHasher13` with a stable, architecture-independent cryptographic hash and isolates services that share a Postgres instance under different schemas.
- **Operational note:** Because lock keys must match across all processes sharing a lock DB, any change to `hash_lock_key` requires a coordinated maintenance-window rollout.

---

## ADR-008: Separate TTL & EXP Cache Registries
- **Location:** `src/cache/ttl_cache.rs`, `src/cache/exp_cache.rs`
- **Decision:** `TTL_GROUPS` and `EXP_GROUPS` are stored in separate static maps, and `add_group_ttl` / `add_group_exp` retain `maximum_capacity: i64` (`<= 0` means unbounded).
- **Rationale:** Prevents a TTL group and an EXP group with the same name from overwriting each other while remaining 100% source-compatible with callers passing `-1`.

---

## ADR-009: Synchronous `Tx::rollback(&self)` & `process::exit(0)` on Shutdown
- **Location:** `src/db/tx.rs`, `src/util/lifecycle.rs`
- **Decision:**
  - Keep synchronous `Tx::rollback(&self)` alongside `rollback_async(&self)` so callers can continue using `defer! { tx.rollback() }`.
  - Keep `std::process::exit(0)` at the end of `lifecycle::graceful_shutdown` so infinite background cron/job loops do not block container termination until Kubernetes `SIGKILL`.

---

## ADR-010: Failed Log Batches Are Sent Again Unchanged
- **Location:** `src/clog/worker.rs`
- **Decision:** A batch that fails stays in memory and is sent again unchanged, at most 3 times. Before that, the worker sends one new `WARN` entry (`clog: sending log entries failed`), and only when this entry is accepted the batch gets its next attempt.
- **Rationale:** After a broken connection nobody knows whether the batch was stored, and the log database refuses a batch with an entry that it already has. New entries in the same batch would be lost. The extra entry shows that the whole way works again: a proxy accepts connections while the log service is down, and the log service accepts an empty batch while its database is down.
- **Constraint:** Do not decide by the gRPC status whether a batch is sent again. The web page that nginx sends for `502` looks like an error of the log service itself.
