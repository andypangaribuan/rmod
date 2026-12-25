/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use super::{
    PgArgs, Tx,
    function::{replace_table_name, validate_opt_table_name, validate_sql_identifier},
};
use crate::store;
use sqlx::AssertSqlSafe;

fn build_update_sql<T>(table: &str, set: &str, condition: &str, args: &PgArgs<T>) -> Result<String, sqlx::Error> {
    validate_opt_table_name(args.opt.as_ref())?;
    let original_table = table;
    let table = args.opt.as_ref().and_then(|o| o.table_name.as_ref()).map(|s| s.as_str()).unwrap_or(table);
    validate_sql_identifier(table)?;
    let with_deleted_at = args.opt.as_ref().and_then(|o| o.with_deleted_at).unwrap_or_else(crate::store::get_db_with_deleted_at);

    let sql = if let Some(full_query) = args.opt.as_ref().and_then(|o| o.full_query.as_ref()) {
        if original_table != table { replace_table_name(full_query, original_table, table) } else { full_query.to_string() }
    } else if condition.trim().is_empty() {
        if with_deleted_at {
            format!("UPDATE {} SET {} WHERE deleted_at IS NULL", table, set)
        } else {
            format!("UPDATE {} SET {}", table, set)
        }
    } else if with_deleted_at {
        format!("UPDATE {} SET {} WHERE deleted_at IS NULL AND ({})", table, set, condition)
    } else {
        format!("UPDATE {} SET {} WHERE {}", table, set, condition)
    };
    Ok(sql)
}

/// Executes an UPDATE query using the first initialized database pool.
pub async fn update<T>(table: &str, set: &str, condition: &str, args: PgArgs<T>) -> Result<sqlx::postgres::PgQueryResult, sqlx::Error> {
    let sql = build_update_sql(table, set, condition, &args)?;
    let sql_log = sql.clone();
    let redact = args.is_redact_log();
    let debug_args = args.log_values();
    let args_opt = debug_args.as_deref();
    super::function::log_db_update(None, &sql_log, args_opt, redact, async move {
        let pool = store::try_db()?;
        let inner_args = args.build_inner()?;
        sqlx::query_with(AssertSqlSafe(sql), inner_args).execute(pool).await
    })
    .await
}

/// Executes an UPDATE query on a specific database.
pub async fn update_on<T>(
    key: &str,
    table: &str,
    set: &str,
    condition: &str,
    args: PgArgs<T>,
) -> Result<sqlx::postgres::PgQueryResult, sqlx::Error> {
    let sql = build_update_sql(table, set, condition, &args)?;
    let sql_log = sql.clone();
    let redact = args.is_redact_log();
    let debug_args = args.log_values();
    let args_opt = debug_args.as_deref();
    super::function::log_db_update(Some(key), &sql_log, args_opt, redact, async move {
        let pool = store::try_db_on(key)?;
        let inner_args = args.build_inner()?;
        sqlx::query_with(AssertSqlSafe(sql), inner_args).execute(pool).await
    })
    .await
}

/// Executes an UPDATE query within a transaction.
pub async fn tx_update<T>(
    tx: &Tx,
    table: &str,
    set: &str,
    condition: &str,
    args: PgArgs<T>,
) -> Result<sqlx::postgres::PgQueryResult, sqlx::Error> {
    let sql = build_update_sql(table, set, condition, &args)?;
    let sql_log = sql.clone();
    let redact = args.is_redact_log();
    let debug_args = args.log_values();
    let args_opt = debug_args.as_deref();
    super::function::log_tx_db_update(tx, &sql_log, args_opt, redact, async move {
        let inner_args = args.build_inner()?;
        let mut lock = tx.inner.lock().await;
        let inner_tx = lock.as_mut().ok_or_else(|| sqlx::Error::Protocol("Transaction already committed or rolled back".into()))?;
        sqlx::query_with(AssertSqlSafe(sql), inner_args).execute(&mut **inner_tx).await
    })
    .await
}

/// Executes a query using the first initialized database pool that does not return rows (e.g., INSERT, UPDATE, DELETE).
pub async fn execute<T>(sql: &str, args: PgArgs<T>) -> Result<sqlx::postgres::PgQueryResult, sqlx::Error> {
    validate_opt_table_name(args.opt.as_ref())?;
    let sql_query = args.opt.as_ref().and_then(|o| o.full_query.as_ref()).map(|s| s.to_string()).unwrap_or_else(|| sql.to_string());
    let sql_log = sql_query.clone();
    let redact = args.is_redact_log();
    let debug_args = args.log_values();
    let args_opt = debug_args.as_deref();
    super::function::log_db_execute(None, &sql_log, args_opt, redact, async move {
        let pool = store::try_db()?;
        let inner_args = args.build_inner()?;
        sqlx::query_with(AssertSqlSafe(sql_query), inner_args).execute(pool).await
    })
    .await
}

/// Executes a query that does not return rows (e.g., INSERT, UPDATE, DELETE).
pub async fn execute_on<T>(key: &str, sql: &str, args: PgArgs<T>) -> Result<sqlx::postgres::PgQueryResult, sqlx::Error> {
    validate_opt_table_name(args.opt.as_ref())?;
    let sql_query = args.opt.as_ref().and_then(|o| o.full_query.as_ref()).map(|s| s.to_string()).unwrap_or_else(|| sql.to_string());
    let sql_log = sql_query.clone();
    let redact = args.is_redact_log();
    let debug_args = args.log_values();
    let args_opt = debug_args.as_deref();
    super::function::log_db_execute(Some(key), &sql_log, args_opt, redact, async move {
        let pool = store::try_db_on(key)?;
        let inner_args = args.build_inner()?;
        sqlx::query_with(AssertSqlSafe(sql_query), inner_args).execute(pool).await
    })
    .await
}

pub async fn tx_execute<T>(tx: &Tx, sql: &str, args: PgArgs<T>) -> Result<sqlx::postgres::PgQueryResult, sqlx::Error> {
    validate_opt_table_name(args.opt.as_ref())?;
    let sql_query = args.opt.as_ref().and_then(|o| o.full_query.as_ref()).map(|s| s.to_string()).unwrap_or_else(|| sql.to_string());
    let sql_log = sql_query.clone();
    let redact = args.is_redact_log();
    let debug_args = args.log_values();
    let args_opt = debug_args.as_deref();
    super::function::log_tx_db_execute(tx, &sql_log, args_opt, redact, async move {
        let inner_args = args.build_inner()?;
        let mut lock = tx.inner.lock().await;
        let inner_tx = lock.as_mut().ok_or_else(|| sqlx::Error::Protocol("Transaction already committed or rolled back".into()))?;
        sqlx::query_with(AssertSqlSafe(sql_query), inner_args).execute(&mut **inner_tx).await
    })
    .await
}
