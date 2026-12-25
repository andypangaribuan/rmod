/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use super::model::DbConfig;
use sqlx::{
    Pool, Postgres,
    postgres::{PgConnectOptions, PgPoolOptions, PgSslMode},
};
use std::time::Duration;

pub fn timezone(val: &str) {
    crate::store::update_timezone(val.to_string());
}

pub fn graceful_shutdown() {
    let duration = crate::util::env::string_or("GRACEFUL_SHUTDOWN_DURATION", "30s");
    crate::util::lifecycle::graceful_shutdown(Some(crate::time::to_duration(&duration)));
}

pub async fn healthcheck() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() <= 1 || args[1] != "--healthcheck" {
        return;
    }

    let grpc_port: u16 = crate::util::env::int_or("APP_PORT_GRPC", 0);
    let rest_port: u16 = crate::util::env::int_or("APP_PORT_RESTFUL", 0);

    if grpc_port == 0 && rest_port == 0 {
        eprintln!("healthcheck failed: neither APP_PORT_GRPC nor APP_PORT_RESTFUL is configured");
        std::process::exit(1);
    }

    let mut all_ok = true;
    if grpc_port > 0 && !crate::util::ext::check_grpc_health(grpc_port).await {
        all_ok = false;
    }
    if rest_port > 0 && !crate::util::ext::check_rest_health(rest_port) {
        all_ok = false;
    }

    if all_ok {
        std::process::exit(0);
    } else {
        std::process::exit(1);
    }
}

pub async fn db_setup(
    key: &str,
    write: DbConfig,
    read: Option<DbConfig>,
    updated_at: i64,
    state: &str,
    conn_str: &str,
) -> Result<(), sqlx::Error> {
    let write_pool = create_db_pool(&write).await?;
    let read_pool = if let Some(config) = read { Some(create_db_pool(&config).await?) } else { None };
    crate::store::set_db(key, write_pool, read_pool, updated_at, state, conn_str, &write);
    Ok(())
}

pub(crate) fn validate_pg_schema(schema: &str) -> Result<(), sqlx::Error> {
    if schema.is_empty() {
        return Err(sqlx::Error::Configuration("PostgreSQL schema cannot be empty".into()));
    }
    for part in schema.split(',') {
        if part.is_empty() {
            return Err(sqlx::Error::Configuration(format!("Invalid PostgreSQL schema '{}'", schema).into()));
        }
        let mut chars = part.chars();
        let first = chars.next().unwrap();
        if !(first.is_ascii_alphabetic() || first == '_') || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$') {
            return Err(sqlx::Error::Configuration(format!("Invalid PostgreSQL schema identifier '{}'", part).into()));
        }
    }
    Ok(())
}

pub(crate) fn build_pg_connect_options(config: &DbConfig) -> Result<PgConnectOptions, sqlx::Error> {
    let schema = config.schema.as_deref().unwrap_or("public");
    validate_pg_schema(schema)?;

    let mut connect_options = PgConnectOptions::new()
        .host(&config.host)
        .port(config.port)
        .username(&config.username)
        .password(&config.password)
        .database(&config.database)
        .options([("search_path", schema)]);

    if let Some(ref mode_str) = config.ssl_mode {
        let trimmed = mode_str.trim();
        if !trimmed.is_empty() {
            let mode = match trimmed.to_ascii_lowercase().as_str() {
                "disable" => PgSslMode::Disable,
                "allow" => PgSslMode::Allow,
                "prefer" => PgSslMode::Prefer,
                "require" => PgSslMode::Require,
                "verify-ca" => PgSslMode::VerifyCa,
                "verify-full" => PgSslMode::VerifyFull,
                other => {
                    return Err(sqlx::Error::Configuration(format!("Invalid PostgreSQL ssl_mode '{}'", other).into()));
                }
            };
            connect_options = connect_options.ssl_mode(mode);
        }
    }

    if let Some(ref cert_path) = config.ssl_root_cert {
        let trimmed = cert_path.trim();
        if !trimmed.is_empty() {
            connect_options = connect_options.ssl_root_cert(trimmed);
        }
    }

    // The only mode that needs it. The mode can also come from the environment variable `PGSSLMODE`.
    if matches!(connect_options.get_ssl_mode(), PgSslMode::VerifyCa) {
        crate::util::tls::ensure_crypto_provider();
    }

    Ok(connect_options)
}

async fn create_db_pool(config: &DbConfig) -> Result<Pool<Postgres>, sqlx::Error> {
    let connect_options = build_pg_connect_options(config)?;

    let pool = PgPoolOptions::new()
        .max_connections(config.max_connections)
        .min_connections(config.min_connections)
        .acquire_timeout(Duration::from_secs(config.acquire_timeout.unwrap_or(30).max(0) as u64))
        .idle_timeout(Duration::from_secs(config.idle_timeout.unwrap_or(10).max(0) as u64))
        .connect_with(connect_options)
        .await?;

    Ok(pool)
}
