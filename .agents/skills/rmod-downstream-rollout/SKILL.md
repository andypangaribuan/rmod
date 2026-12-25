---
name: rmod-downstream-rollout
description: >-
  Scan, update, and verify all downstream repositories that depend on rmod before
  or after changing public APIs, dependencies, or cutting a new rmod GitHub tag.
  Use whenever evaluating breaking impact or rolling out rmod changes across services.
---

# rmod Downstream Rollout & Impact Scan

This skill tracks all downstream repositories consuming `rmod` so breaking API, dependency, or runtime changes can be checked and rolled out safely together.

## 1. Downstream Repository Inventory

The paths are the ones on the Mac. On the Linux machine, the root is `/files/repo/gh`.

### Rust Repositories (15 total)
1. `/Users/apangaribuan/ark/repo/gh/clog/clog-v3` (gRPC central log service; has `src/grc/grc_clog.rs`)
2. `/Users/apangaribuan/ark/repo/gh/untold/treasury/v3/asset-price-fetcher` (REST + cron; depends on `quick-xml`)
3. `/Users/apangaribuan/ark/repo/gh/untold/treasury/v3/asset-price-service` (gRPC service; has `src/grc/grc_asset_price_service.rs`)
4. `/Users/apangaribuan/ark/repo/gh/untold/treasury/v3/cron-agent-clearing` (REST + PG lock + dynamic tenant DBs)
5. `/Users/apangaribuan/ark/repo/gh/untold/treasury/v3/cron-agent-mix` (REST + PG lock + dynamic tenant DBs + `ssh2`/`openssl`)
6. `/Users/apangaribuan/ark/repo/gh/untold/treasury/v3/cron-master-clearing` (REST + calls `cron-agent` via `http::set_internal_domains`)
7. `/Users/apangaribuan/ark/repo/gh/untold/treasury/v3/cron-master-mix` (REST + PG lock + calls `cron-agent` via `http::set_internal_domains`)
8. `/Users/apangaribuan/ark/repo/gh/untold/treasury/v3/partner-api` (REST + gRPC client `grc_asset_price_service.rs` + PG lock + `jwt::encode` + dynamic tenant DBs)
9. `/Users/apangaribuan/ark/repo/gh/untold/treasury/v3/partner-console` (Askama HTML UI via `ctx.html` + `jwt::encode` + `CookieJar` + single `DB_LIB` pool)
10. `/Users/apangaribuan/ark/repo/gh/untold/treasury/v3/partner-dashboard` (Askama HTML UI via `ctx.html` + `jwt::encode` + `CookieJar` + dynamic tenant DBs)
11. `/Users/apangaribuan/ark/repo/gh/rmod-console` (library for web consoles, with its own GitHub tags)
12. `/Users/apangaribuan/ark/repo/gh/bastiq/console` (Askama HTML UI; uses `rmod` and `rmod-console`, and both must point to the same `rmod` tag, so update and tag `rmod-console` first)
13. `/Users/apangaribuan/ark/repo/gh/bastiq/proxy` (reverse proxy with `Fuse::fallback_stream`)
14. `/Users/apangaribuan/ark/repo/gh/supervise/engine` (PG lock)
15. `/Users/apangaribuan/ark/repo/gh/supervise/web` (Askama HTML UI)

`supervise/engine` and `supervise/web` are still on `v1.0.37` (December 2026) and need code changes for the API changes of `v1.0.39`. That version also changed the PG lock keys: old and new `engine` pods must not run at the same time.

### Do NOT Touch
- `/Users/apangaribuan/ark/repo/gh/untold/backup` — old copies, never scan or update them.
- `/Users/apangaribuan/ark/repo/gh/untold/treasury/v3/docs-partner-api` — Next.js / Markdoc docs site (no `Cargo.toml`, no `.rs` files).

---

## 2. High-Risk Coupling Points to Always Check

1. **`DbConfig` struct literals:** Constructed in `src/app/env.rs` (all repos except `rmod-console`), `src/ext/support.rs` (`cron-agent-*`, `cron-master-*`, `partner-api`, `partner-dashboard`) and `src/ext/node_registry.rs` (`bastiq/console`, `supervise/web`). Any new field on `DbConfig` must be added to all of them.
2. **JWT (`util::jwt::encode`):** Called in `partner-api/src/handler/auth/token.rs`, `partner-console/src/handler/event/auth/login.rs`, and `partner-dashboard/src/handler/event/auth/login.rs`. Note `partner-api` loads per-partner secrets from DB (do not enforce a hard 32-byte minimum unless confirmed in prod DB).
3. **HTML rendering (`ctx.html` / `FuseHtml`):** All full-page Askama templates in `partner-console/src/handler/page/*` and `partner-dashboard/src/handler/page/*` must use `ctx.html(...)` (SSE fragments use `datastar_fragment!`).
4. **DB pool isolation (`partner-console`):** `partner-console` only initializes `DB_LIB` (never per-partner DB pools). Always pass `DB_LIB`, not `&partner.db_key`.
5. **Internal HTTP tracing (`http::set_internal_domains`):** `cron-master-clearing` and `cron-master-mix` register `env::cron_agent_base_url()` in `src/app/setup.rs`.
6. **External wire contracts:**
   - `FCT::to_json()` MUST return JSON numbers (`partner-api` + ICH Clearing in `cron-agent-clearing`).
   - `crypto::decrypt_raw` / `encrypt_raw` are used by Partner API auth and DB credential decryption across 6 repos.
   - `db::select*` read-replica-to-primary fallback is relied on for GCP Cloud SQL replication lag.
7. **gRPC / `tonic` (`grc_*.rs`):** 4 checked-in generated files exist (`rmod`, `clog-v3`, `asset-price-service`, `partner-api`). The file in `rmod` is made with `tonic-prost-build` from `clog-v3/res/proto/grc-clog.proto`; output of the old `tonic-build` does not compile there. The files in the services are made with `tonic-build 0.12.3` and still compile with the current `rmod`. To move a service to the new generator, first move its `rmod` tag past `v1.0.45`, then:
   - in `res/proto-generator.sh`, replace `tonic-build = "0.12.3"` with `tonic-prost-build` (same version as `tonic` in `rmod`) and `tonic_build::configure()` with `tonic_prost_build::configure()`;
   - add `extern crate rmod as tonic_prost;` to `src/main.rs`.
8. **PostgreSQL advisory locks:** `partner-api`, `cron-agent-clearing`, `cron-agent-mix`, and `cron-master-mix` share PG advisory locks. Any change to lock key hashing (e.g., SHA-256 + schema) must be deployed together in a maintenance window.

---

## 3. Local Path vs GitHub Tag Workflow

Each downstream `Cargo.toml` toggles between local development and tagged releases:

```toml
# During local development / verification:
rmod = { path = "/Users/apangaribuan/ark/repo/gh/rmod" }
# rmod = { git = "https://github.com/andypangaribuan/rmod", tag = "v1.0.xx" }

# After pushing a new tag to GitHub:
# rmod = { path = "/Users/apangaribuan/ark/repo/gh/rmod" }
rmod = { git = "https://github.com/andypangaribuan/rmod", tag = "v1.0.xx" }
```

Keep local `path` until the user confirms they have created and pushed the GitHub tag.

---

## 4. Bulk Verification Command

Run across all Rust repositories to confirm zero compile/format errors:

```bash
for d in \
  /Users/apangaribuan/ark/repo/gh/clog/clog-v3 \
  /Users/apangaribuan/ark/repo/gh/untold/treasury/v3/{asset-price-fetcher,asset-price-service,cron-agent-clearing,cron-agent-mix,cron-master-clearing,cron-master-mix,partner-api,partner-console,partner-dashboard} \
  /Users/apangaribuan/ark/repo/gh/{rmod-console,bastiq/console,bastiq/proxy,supervise/engine,supervise/web}
do
  echo "=== $(basename "$d") ==="
  (cd "$d" && cargo check --all-targets && cargo fmt --check) || break
done
```
