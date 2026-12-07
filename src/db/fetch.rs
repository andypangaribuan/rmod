/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use crate::store;

use super::{PgArgs, Tx};
pub use sqlx::FromRow;

/// Executes a query using the first initialized database pool and returns exactly one row.
pub async fn query<T>(sql: &str, args: PgArgs<T>) -> Result<T, sqlx::Error>
where
    T: for<'r> FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin + std::fmt::Debug + 'static,
{
    let debug_args = if args.is_empty() { None } else { Some(args.values().to_vec()) };
    let args_opt = debug_args.as_deref();
    super::log_db_exec(None, sql, args_opt, async move {
        let force_rw = args.is_force_rw();
        let use_read = !force_rw && store::db_is_read_real();
        let pool = if use_read { store::db_read() } else { store::db() };

        let mut res = sqlx::query_as_with(sql, args.build_inner()).fetch_optional(pool).await?;

        if use_read
            && let Some(validate) = args.opt.as_ref().and_then(|o| o.validate.as_ref())
            && !validate(&res)
        {
            res = sqlx::query_as_with(sql, args.build_inner()).fetch_optional(store::db()).await?;
        }

        res.ok_or(sqlx::Error::RowNotFound)
    })
    .await
}

/// Executes a query on a specific database and returns exactly one row.
pub async fn query_on<T>(key: &str, sql: &str, args: PgArgs<T>) -> Result<T, sqlx::Error>
where
    T: for<'r> FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin + std::fmt::Debug + 'static,
{
    let debug_args = if args.is_empty() { None } else { Some(args.values().to_vec()) };
    let args_opt = debug_args.as_deref();
    super::log_db_exec(Some(key), sql, args_opt, async move {
        let force_rw = args.is_force_rw();
        let use_read = !force_rw && store::db_is_read_real_on(key);
        let pool = if use_read { store::db_read_on(key) } else { store::db_on(key) };

        let mut res = sqlx::query_as_with(sql, args.build_inner()).fetch_optional(pool).await?;

        if use_read
            && let Some(validate) = args.opt.as_ref().and_then(|o| o.validate.as_ref())
            && !validate(&res)
        {
            res = sqlx::query_as_with(sql, args.build_inner()).fetch_optional(store::db_on(key)).await?;
        }

        res.ok_or(sqlx::Error::RowNotFound)
    })
    .await
}

pub async fn tx_query<T>(tx: &Tx, sql: &str, args: PgArgs<T>) -> Result<T, sqlx::Error>
where
    T: for<'r> FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin + std::fmt::Debug + 'static,
{
    let debug_args = if args.is_empty() { None } else { Some(args.values().to_vec()) };
    let args_opt = debug_args.as_deref();
    super::log_tx_db_exec(tx, sql, args_opt, async move {
        let mut lock = tx.inner.lock().await;
        let inner_tx = lock.as_mut().ok_or_else(|| sqlx::Error::Protocol("Transaction already committed or rolled back".into()))?;
        sqlx::query_as_with(sql, args.build_inner()).fetch_one(&mut **inner_tx).await
    })
    .await
}

/// Executes a query using the first initialized database pool and returns an optional row.
pub async fn fetch<T>(sql: &str, args: PgArgs<T>) -> Result<Option<T>, sqlx::Error>
where
    T: for<'r> FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin + std::fmt::Debug + 'static,
{
    let debug_args = if args.is_empty() { None } else { Some(args.values().to_vec()) };
    let args_opt = debug_args.as_deref();
    super::log_db_exec(None, sql, args_opt, async move {
        let force_rw = args.is_force_rw();
        let use_read = !force_rw && store::db_is_read_real();
        let pool = if use_read { store::db_read() } else { store::db() };

        let mut res = sqlx::query_as_with(sql, args.build_inner()).fetch_optional(pool).await?;

        if use_read
            && let Some(validate) = args.opt.as_ref().and_then(|o| o.validate.as_ref())
            && !validate(&res)
        {
            res = sqlx::query_as_with(sql, args.build_inner()).fetch_optional(store::db()).await?;
        }

        Ok(res)
    })
    .await
}

/// Executes a query using the first initialized database pool and returns all rows.
pub async fn fetch_all<T>(sql: &str, args: PgArgs<T>) -> Result<Vec<T>, sqlx::Error>
where
    T: for<'r> FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin + std::fmt::Debug + 'static,
{
    let debug_args = if args.is_empty() { None } else { Some(args.values().to_vec()) };
    let args_opt = debug_args.as_deref();
    super::log_db_exec(None, sql, args_opt, async move {
        let force_rw = args.is_force_rw();
        let use_read = !force_rw && store::db_is_read_real();
        let pool = if use_read { store::db_read() } else { store::db() };

        let mut res = sqlx::query_as_with(sql, args.build_inner()).fetch_all(pool).await?;

        if use_read
            && let Some(validate_all) = args.opt.as_ref().and_then(|o| o.validate_all.as_ref())
            && !validate_all(&res)
        {
            res = sqlx::query_as_with(sql, args.build_inner()).fetch_all(store::db()).await?;
        }

        Ok(res)
    })
    .await
}

/// Executes a query and returns an optional row.
pub async fn fetch_on<T>(key: &str, sql: &str, args: PgArgs<T>) -> Result<Option<T>, sqlx::Error>
where
    T: for<'r> FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin + std::fmt::Debug + 'static,
{
    let debug_args = if args.is_empty() { None } else { Some(args.values().to_vec()) };
    let args_opt = debug_args.as_deref();
    super::log_db_exec(Some(key), sql, args_opt, async move {
        let force_rw = args.is_force_rw();
        let use_read = !force_rw && store::db_is_read_real_on(key);
        let pool = if use_read { store::db_read_on(key) } else { store::db_on(key) };

        let mut res = sqlx::query_as_with(sql, args.build_inner()).fetch_optional(pool).await?;

        if use_read
            && let Some(validate) = args.opt.as_ref().and_then(|o| o.validate.as_ref())
            && !validate(&res)
        {
            res = sqlx::query_as_with(sql, args.build_inner()).fetch_optional(store::db_on(key)).await?;
        }

        Ok(res)
    })
    .await
}

/// Executes a query and returns all rows.
pub async fn fetch_all_on<T>(key: &str, sql: &str, args: PgArgs<T>) -> Result<Vec<T>, sqlx::Error>
where
    T: for<'r> FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin + std::fmt::Debug + 'static,
{
    let debug_args = if args.is_empty() { None } else { Some(args.values().to_vec()) };
    let args_opt = debug_args.as_deref();
    super::log_db_exec(Some(key), sql, args_opt, async move {
        let force_rw = args.is_force_rw();
        let use_read = !force_rw && store::db_is_read_real_on(key);
        let pool = if use_read { store::db_read_on(key) } else { store::db_on(key) };

        let mut res = sqlx::query_as_with(sql, args.build_inner()).fetch_all(pool).await?;

        if use_read
            && let Some(validate_all) = args.opt.as_ref().and_then(|o| o.validate_all.as_ref())
            && !validate_all(&res)
        {
            res = sqlx::query_as_with(sql, args.build_inner()).fetch_all(store::db_on(key)).await?;
        }

        Ok(res)
    })
    .await
}

pub async fn tx_fetch<T>(tx: &Tx, sql: &str, args: PgArgs<T>) -> Result<Option<T>, sqlx::Error>
where
    T: for<'r> FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin + std::fmt::Debug + 'static,
{
    let debug_args = if args.is_empty() { None } else { Some(args.values().to_vec()) };
    let args_opt = debug_args.as_deref();
    super::log_tx_db_exec(tx, sql, args_opt, async move {
        let mut lock = tx.inner.lock().await;
        let inner_tx = lock.as_mut().ok_or_else(|| sqlx::Error::Protocol("Transaction already committed or rolled back".into()))?;
        sqlx::query_as_with(sql, args.build_inner()).fetch_optional(&mut **inner_tx).await
    })
    .await
}

pub async fn tx_fetch_all<T>(tx: &Tx, sql: &str, args: PgArgs<T>) -> Result<Vec<T>, sqlx::Error>
where
    T: for<'r> FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin + std::fmt::Debug + 'static,
{
    let debug_args = if args.is_empty() { None } else { Some(args.values().to_vec()) };
    let args_opt = debug_args.as_deref();
    super::log_tx_db_exec(tx, sql, args_opt, async move {
        let mut lock = tx.inner.lock().await;
        let inner_tx = lock.as_mut().ok_or_else(|| sqlx::Error::Protocol("Transaction already committed or rolled back".into()))?;
        sqlx::query_as_with(sql, args.build_inner()).fetch_all(&mut **inner_tx).await
    })
    .await
}

pub async fn count<T>(sql: &str, args: PgArgs<T>) -> Result<i64, sqlx::Error> {
    let debug_args = if args.is_empty() { None } else { Some(args.values().to_vec()) };
    let args_opt = debug_args.as_deref();
    super::log_db_exec(None, sql, args_opt, async move {
        let force_rw = args.is_force_rw();
        let use_read = !force_rw && store::db_is_read_real();
        let pool = if use_read { store::db_read() } else { store::db() };

        let mut res: i64 = sqlx::query_scalar_with(sql, args.build_inner()).fetch_one(pool).await?;

        if use_read
            && let Some(validate) = args.opt.as_ref().and_then(|o| o.validate_count.as_ref())
            && !validate(res)
        {
            res = sqlx::query_scalar_with(sql, args.build_inner()).fetch_one(store::db()).await?;
        }

        Ok(res)
    })
    .await
}

pub async fn count_on<T>(key: &str, sql: &str, args: PgArgs<T>) -> Result<i64, sqlx::Error> {
    let debug_args = if args.is_empty() { None } else { Some(args.values().to_vec()) };
    let args_opt = debug_args.as_deref();
    super::log_db_exec(Some(key), sql, args_opt, async move {
        let force_rw = args.is_force_rw();
        let use_read = !force_rw && store::db_is_read_real_on(key);
        let pool = if use_read { store::db_read_on(key) } else { store::db_on(key) };

        let mut res: i64 = sqlx::query_scalar_with(sql, args.build_inner()).fetch_one(pool).await?;

        if use_read
            && let Some(validate) = args.opt.as_ref().and_then(|o| o.validate_count.as_ref())
            && !validate(res)
        {
            res = sqlx::query_scalar_with(sql, args.build_inner()).fetch_one(store::db_on(key)).await?;
        }

        Ok(res)
    })
    .await
}

pub async fn tx_count<T>(tx: &Tx, sql: &str, args: PgArgs<T>) -> Result<i64, sqlx::Error> {
    let debug_args = if args.is_empty() { None } else { Some(args.values().to_vec()) };
    let args_opt = debug_args.as_deref();
    super::log_tx_db_exec(tx, sql, args_opt, async move {
        let mut lock = tx.inner.lock().await;
        let inner_tx = lock.as_mut().ok_or_else(|| sqlx::Error::Protocol("Transaction already committed or rolled back".into()))?;
        sqlx::query_scalar_with(sql, args.build_inner()).fetch_one(&mut **inner_tx).await
    })
    .await
}

pub async fn select<T, A>(sql: &str, args: PgArgs<T>) -> Result<A, sqlx::Error>
where
    A: for<'r> FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin + std::fmt::Debug + 'static,
{
    let debug_args = if args.is_empty() { None } else { Some(args.values().to_vec()) };
    let args_opt = debug_args.as_deref();
    super::log_db_exec(None, sql, args_opt, async move {
        let force_rw = args.is_force_rw();
        let use_read = !force_rw && store::db_is_read_real();
        let pool = if use_read { store::db_read() } else { store::db() };

        let mut res = sqlx::query_as_with(sql, args.build_inner()).fetch_optional(pool).await?;

        if use_read && res.is_none() {
            // Fallback or retry on master could be added if needed, but for now we just try it directly.
            // Wait, normally `query` requires fetching exactly one row. If `fetch_optional` is None, we error or return A?
            // Query returns `Result<T, Error>`. Let's fallback like `query` does if None.
            res = sqlx::query_as_with(sql, args.build_inner()).fetch_optional(store::db()).await?;
        }

        res.ok_or(sqlx::Error::RowNotFound)
    })
    .await
}

pub async fn select_on<T, A>(key: &str, sql: &str, args: PgArgs<T>) -> Result<A, sqlx::Error>
where
    A: for<'r> FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin + std::fmt::Debug + 'static,
{
    let debug_args = if args.is_empty() { None } else { Some(args.values().to_vec()) };
    let args_opt = debug_args.as_deref();
    super::log_db_exec(Some(key), sql, args_opt, async move {
        let force_rw = args.is_force_rw();
        let use_read = !force_rw && store::db_is_read_real_on(key);
        let pool = if use_read { store::db_read_on(key) } else { store::db_on(key) };

        let mut res = sqlx::query_as_with(sql, args.build_inner()).fetch_optional(pool).await?;

        if use_read && res.is_none() {
            res = sqlx::query_as_with(sql, args.build_inner()).fetch_optional(store::db_on(key)).await?;
        }

        res.ok_or(sqlx::Error::RowNotFound)
    })
    .await
}

pub async fn select_all<T, A>(sql: &str, args: PgArgs<T>) -> Result<Vec<A>, sqlx::Error>
where
    A: for<'r> FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin + std::fmt::Debug + 'static,
{
    let debug_args = if args.is_empty() { None } else { Some(args.values().to_vec()) };
    let args_opt = debug_args.as_deref();
    super::log_db_exec(None, sql, args_opt, async move {
        let force_rw = args.is_force_rw();
        let use_read = !force_rw && store::db_is_read_real();
        let pool = if use_read { store::db_read() } else { store::db() };

        let mut res = sqlx::query_as_with(sql, args.build_inner()).fetch_all(pool).await?;

        if use_read && res.is_empty() {
            res = sqlx::query_as_with(sql, args.build_inner()).fetch_all(store::db()).await?;
        }

        Ok(res)
    })
    .await
}

pub async fn select_all_on<T, A>(key: &str, sql: &str, args: PgArgs<T>) -> Result<Vec<A>, sqlx::Error>
where
    A: for<'r> FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin + std::fmt::Debug + 'static,
{
    let debug_args = if args.is_empty() { None } else { Some(args.values().to_vec()) };
    let args_opt = debug_args.as_deref();
    super::log_db_exec(Some(key), sql, args_opt, async move {
        let force_rw = args.is_force_rw();
        let use_read = !force_rw && store::db_is_read_real_on(key);
        let pool = if use_read { store::db_read_on(key) } else { store::db_on(key) };

        let mut res = sqlx::query_as_with(sql, args.build_inner()).fetch_all(pool).await?;

        if use_read && res.is_empty() {
            res = sqlx::query_as_with(sql, args.build_inner()).fetch_all(store::db_on(key)).await?;
        }

        Ok(res)
    })
    .await
}

pub async fn tx_select<T, A>(tx: &Tx, sql: &str, args: PgArgs<T>) -> Result<A, sqlx::Error>
where
    A: for<'r> FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin + std::fmt::Debug + 'static,
{
    let debug_args = if args.is_empty() { None } else { Some(args.values().to_vec()) };
    let args_opt = debug_args.as_deref();
    super::log_tx_db_exec(tx, sql, args_opt, async move {
        let mut lock = tx.inner.lock().await;
        let inner_tx = lock.as_mut().ok_or_else(|| sqlx::Error::Protocol("Transaction already committed or rolled back".into()))?;
        sqlx::query_as_with(sql, args.build_inner()).fetch_one(&mut **inner_tx).await
    })
    .await
}
