/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use std::fmt::Write;

pub(crate) fn validate_sql_identifier(name: &str) -> Result<(), sqlx::Error> {
    if name.is_empty() {
        return Err(sqlx::Error::Configuration("SQL table identifier cannot be empty".into()));
    }
    let parts: Vec<&str> = name.split('.').collect();
    if parts.len() > 2 {
        return Err(sqlx::Error::Configuration(format!("Invalid SQL table identifier '{}'", name).into()));
    }
    for part in parts {
        if part.is_empty() {
            return Err(sqlx::Error::Configuration(format!("Invalid SQL table identifier '{}'", name).into()));
        }
        let mut chars = part.chars();
        let first = chars.next().unwrap();
        if !(first.is_ascii_alphabetic() || first == '_') || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$') {
            return Err(sqlx::Error::Configuration(format!("Invalid SQL table identifier '{}'", name).into()));
        }
    }
    Ok(())
}

pub(crate) fn validate_opt_table_name<T>(opt: Option<&crate::db::Opt<T>>) -> Result<(), sqlx::Error> {
    if let Some(table) = opt.and_then(|o| o.table_name.as_deref()) {
        validate_sql_identifier(table)?;
    }
    Ok(())
}

pub(crate) fn build_select_sql<T>(table_name: &str, where_clause: &str, opt: Option<&crate::db::Opt<T>>) -> String {
    if let Some(full_query) = opt.and_then(|o| o.full_query.as_ref()) {
        if let Some(new_table) = opt.and_then(|o| o.table_name.as_ref()) {
            return replace_table_name(full_query, table_name, new_table);
        }
        return full_query.to_string();
    }

    let table_name = opt.and_then(|o| o.table_name.as_ref()).map(|s| s.as_str()).unwrap_or(table_name);
    let with_deleted_at = opt.and_then(|o| o.with_deleted_at).unwrap_or_else(crate::store::get_db_with_deleted_at);
    let mut sql = if where_clause.trim().is_empty() {
        if with_deleted_at {
            format!("SELECT * FROM {} WHERE deleted_at IS NULL", table_name)
        } else {
            format!("SELECT * FROM {}", table_name)
        }
    } else if with_deleted_at {
        format!("SELECT * FROM {} WHERE deleted_at IS NULL AND ({})", table_name, where_clause)
    } else {
        format!("SELECT * FROM {} WHERE {}", table_name, where_clause)
    };

    if let Some(tail_query) = opt.and_then(|o| o.tail_query.as_ref()) {
        sql.push(' ');
        sql.push_str(tail_query);
    }

    sql
}

pub(crate) fn build_count_sql<T>(table_name: &str, where_clause: &str, opt: Option<&crate::db::Opt<T>>) -> String {
    if let Some(full_query) = opt.and_then(|o| o.full_query.as_ref()) {
        if let Some(new_table) = opt.and_then(|o| o.table_name.as_ref()) {
            return replace_table_name(full_query, table_name, new_table);
        }
        return full_query.to_string();
    }

    let table_name = opt.and_then(|o| o.table_name.as_ref()).map(|s| s.as_str()).unwrap_or(table_name);
    let with_deleted_at = opt.and_then(|o| o.with_deleted_at).unwrap_or_else(crate::store::get_db_with_deleted_at);
    let mut sql = if where_clause.trim().is_empty() {
        if with_deleted_at {
            format!("SELECT COUNT(*) FROM {} WHERE deleted_at IS NULL", table_name)
        } else {
            format!("SELECT COUNT(*) FROM {}", table_name)
        }
    } else if with_deleted_at {
        format!("SELECT COUNT(*) FROM {} WHERE deleted_at IS NULL AND ({})", table_name, where_clause)
    } else {
        format!("SELECT COUNT(*) FROM {} WHERE {}", table_name, where_clause)
    };

    if let Some(tail_query) = opt.and_then(|o| o.tail_query.as_ref()) {
        sql.push(' ');
        sql.push_str(tail_query);
    }

    sql
}

pub(crate) fn build_custom_select_sql<T>(
    table_name: &str,
    select_clause: &str,
    where_clause: &str,
    opt: Option<&crate::db::Opt<T>>,
) -> String {
    if let Some(full_query) = opt.and_then(|o| o.full_query.as_ref()) {
        if let Some(new_table) = opt.and_then(|o| o.table_name.as_ref()) {
            return replace_table_name(full_query, table_name, new_table);
        }
        return full_query.to_string();
    }

    let table_name = opt.and_then(|o| o.table_name.as_ref()).map(|s| s.as_str()).unwrap_or(table_name);
    let with_deleted_at = opt.and_then(|o| o.with_deleted_at).unwrap_or_else(crate::store::get_db_with_deleted_at);
    let mut sql = if where_clause.trim().is_empty() {
        if with_deleted_at {
            format!("SELECT {} FROM {} WHERE deleted_at IS NULL", select_clause, table_name)
        } else {
            format!("SELECT {} FROM {}", select_clause, table_name)
        }
    } else if with_deleted_at {
        format!("SELECT {} FROM {} WHERE deleted_at IS NULL AND ({})", select_clause, table_name, where_clause)
    } else {
        format!("SELECT {} FROM {} WHERE {}", select_clause, table_name, where_clause)
    };

    if let Some(tail_query) = opt.and_then(|o| o.tail_query.as_ref()) {
        sql.push(' ');
        sql.push_str(tail_query);
    }

    sql
}
pub(crate) fn build_insert_sql<T>(table_name: &str, columns: &str, opt: Option<&crate::db::Opt<T>>) -> String {
    if let Some(full_query) = opt.and_then(|o| o.full_query.as_ref()) {
        if let Some(new_table) = opt.and_then(|o| o.table_name.as_ref()) {
            return replace_table_name(full_query, table_name, new_table);
        }
        return full_query.to_string();
    }

    let table_name = opt.and_then(|o| o.table_name.as_ref()).map(|s| s.as_str()).unwrap_or(table_name);

    let trimmed_cols = columns.trim();
    if trimmed_cols.is_empty() {
        return format!("INSERT INTO {} DEFAULT VALUES", table_name);
    }

    let mut count = 0usize;
    let mut in_parens = 0usize;
    let mut in_quotes = false;
    for c in trimmed_cols.chars() {
        match c {
            '"' => in_quotes = !in_quotes,
            '(' if !in_quotes => in_parens += 1,
            ')' if !in_quotes => in_parens = in_parens.saturating_sub(1),
            ',' if !in_quotes && in_parens == 0 => count += 1,
            _ => {}
        }
    }
    count += 1; // last column

    let mut placeholders = String::with_capacity(count * 4);
    for i in 1..=count {
        if i > 1 {
            placeholders.push_str(", ");
        }

        write!(placeholders, "${}", i).unwrap();
    }
    format!("INSERT INTO {} ({}) VALUES ({})", table_name, columns, placeholders)
}

fn format_truncated_debug<T: std::fmt::Debug>(val: &T) -> String {
    let res_str = format!("{:?}", val);
    if res_str.len() > 100_000 { format!("{}... [TRUNCATED]", crate::clog::truncate_utf8(&res_str, 100_000)) } else { res_str }
}

fn capture_stacktrace_string() -> Option<String> {
    let bt = std::backtrace::Backtrace::force_capture();
    let bt_str = format!("{}", bt);
    if !bt_str.trim().is_empty() { Some(bt_str) } else { None }
}

pub(crate) async fn log_db_exec<F, T, E>(key: Option<&str>, sql: &str, args: Option<&[String]>, redact: bool, fut: F) -> Result<T, E>
where
    F: std::future::Future<Output = Result<T, E>>,
    T: std::fmt::Debug,
    E: std::fmt::Display,
{
    if crate::clog::get_config().is_none() {
        return fut.await;
    }

    let start = std::time::Instant::now();
    let res = fut.await;
    let duration_ms = i32::try_from(start.elapsed().as_millis()).unwrap_or(i32::MAX);

    match &res {
        Ok(val) => {
            let res_truncated = if redact { "[REDACTED]".to_string() } else { format_truncated_debug(val) };
            crate::clog::log_db_query(key, sql, args, Some(&res_truncated), duration_ms, 200, None, None);
        }
        Err(e) => {
            let st = capture_stacktrace_string();
            crate::clog::log_db_query(key, sql, args, None, duration_ms, 500, Some(&e.to_string()), st.as_deref());
        }
    }

    res
}

pub(crate) async fn log_tx_db_exec<F, T, E>(tx: &super::Tx, sql: &str, args: Option<&[String]>, redact: bool, fut: F) -> Result<T, E>
where
    F: std::future::Future<Output = Result<T, E>>,
    T: std::fmt::Debug,
    E: std::fmt::Display,
{
    if crate::clog::get_config().is_none() {
        return fut.await;
    }

    let start = std::time::Instant::now();
    let res = fut.await;
    let duration_ms = i32::try_from(start.elapsed().as_millis()).unwrap_or(i32::MAX);

    match &res {
        Ok(val) => {
            let res_truncated = if redact { "[REDACTED]".to_string() } else { format_truncated_debug(val) };
            crate::clog::log_db_tx_query(&tx.id, tx.key.as_deref(), sql, args, Some(&res_truncated), duration_ms, 200, None, None);
        }
        Err(e) => {
            let st = capture_stacktrace_string();
            crate::clog::log_db_tx_query(&tx.id, tx.key.as_deref(), sql, args, None, duration_ms, 500, Some(&e.to_string()), st.as_deref());
        }
    }

    res
}

pub(crate) async fn log_db_update<F, T, E>(key: Option<&str>, sql: &str, args: Option<&[String]>, redact: bool, fut: F) -> Result<T, E>
where
    F: std::future::Future<Output = Result<T, E>>,
    T: std::fmt::Debug,
    E: std::fmt::Display,
{
    if crate::clog::get_config().is_none() {
        return fut.await;
    }

    let start = std::time::Instant::now();
    let res = fut.await;
    let duration_ms = i32::try_from(start.elapsed().as_millis()).unwrap_or(i32::MAX);

    match &res {
        Ok(val) => {
            let res_truncated = if redact { "[REDACTED]".to_string() } else { format_truncated_debug(val) };
            crate::clog::log_db_update(key, sql, args, Some(&res_truncated), duration_ms, 200, None, None);
        }
        Err(e) => {
            let st = capture_stacktrace_string();
            crate::clog::log_db_update(key, sql, args, None, duration_ms, 500, Some(&e.to_string()), st.as_deref());
        }
    }

    res
}

pub(crate) async fn log_tx_db_update<F, T, E>(tx: &super::Tx, sql: &str, args: Option<&[String]>, redact: bool, fut: F) -> Result<T, E>
where
    F: std::future::Future<Output = Result<T, E>>,
    T: std::fmt::Debug,
    E: std::fmt::Display,
{
    if crate::clog::get_config().is_none() {
        return fut.await;
    }

    let start = std::time::Instant::now();
    let res = fut.await;
    let duration_ms = i32::try_from(start.elapsed().as_millis()).unwrap_or(i32::MAX);

    match &res {
        Ok(val) => {
            let res_truncated = if redact { "[REDACTED]".to_string() } else { format_truncated_debug(val) };
            crate::clog::log_db_tx_update(&tx.id, tx.key.as_deref(), sql, args, Some(&res_truncated), duration_ms, 200, None, None);
        }
        Err(e) => {
            let st = capture_stacktrace_string();
            crate::clog::log_db_tx_update(
                &tx.id,
                tx.key.as_deref(),
                sql,
                args,
                None,
                duration_ms,
                500,
                Some(&e.to_string()),
                st.as_deref(),
            );
        }
    }

    res
}

pub(crate) async fn log_db_execute<F, T, E>(key: Option<&str>, sql: &str, args: Option<&[String]>, redact: bool, fut: F) -> Result<T, E>
where
    F: std::future::Future<Output = Result<T, E>>,
    T: std::fmt::Debug,
    E: std::fmt::Display,
{
    if crate::clog::get_config().is_none() {
        return fut.await;
    }

    let start = std::time::Instant::now();
    let res = fut.await;
    let duration_ms = i32::try_from(start.elapsed().as_millis()).unwrap_or(i32::MAX);

    match &res {
        Ok(val) => {
            let res_truncated = if redact { "[REDACTED]".to_string() } else { format_truncated_debug(val) };
            crate::clog::log_db_execute(key, sql, args, Some(&res_truncated), duration_ms, 200, None, None);
        }
        Err(e) => {
            let st = capture_stacktrace_string();
            crate::clog::log_db_execute(key, sql, args, None, duration_ms, 500, Some(&e.to_string()), st.as_deref());
        }
    }

    res
}

pub(crate) async fn log_tx_db_execute<F, T, E>(tx: &super::Tx, sql: &str, args: Option<&[String]>, redact: bool, fut: F) -> Result<T, E>
where
    F: std::future::Future<Output = Result<T, E>>,
    T: std::fmt::Debug,
    E: std::fmt::Display,
{
    if crate::clog::get_config().is_none() {
        return fut.await;
    }

    let start = std::time::Instant::now();
    let res = fut.await;
    let duration_ms = i32::try_from(start.elapsed().as_millis()).unwrap_or(i32::MAX);

    match &res {
        Ok(val) => {
            let res_truncated = if redact { "[REDACTED]".to_string() } else { format_truncated_debug(val) };
            crate::clog::log_db_tx_execute(&tx.id, tx.key.as_deref(), sql, args, Some(&res_truncated), duration_ms, 200, None, None);
        }
        Err(e) => {
            let st = capture_stacktrace_string();
            crate::clog::log_db_tx_execute(
                &tx.id,
                tx.key.as_deref(),
                sql,
                args,
                None,
                duration_ms,
                500,
                Some(&e.to_string()),
                st.as_deref(),
            );
        }
    }

    res
}

pub(super) fn replace_table_name(query: &str, original: &str, new_table: &str) -> String {
    if original.is_empty() || original == new_table {
        return query.to_string();
    }

    let bytes = query.as_bytes();
    let orig_len = original.len();
    let mut result = String::with_capacity(query.len() + new_table.len());
    let mut i = 0;

    while i < bytes.len() {
        // Skip single-quoted SQL string literals (including '' escapes)
        if bytes[i] == b'\'' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\'' {
                    i += 1;
                    if i < bytes.len() && bytes[i] == b'\'' {
                        i += 1;
                    } else {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            result.push_str(&query[start..i]);
            continue;
        }

        // Skip line comments (-- ...)
        if bytes[i] == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
            let start = i;
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            result.push_str(&query[start..i]);
            continue;
        }

        // Skip block comments (/* ... */)
        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            let start = i;
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            if i + 1 < bytes.len() {
                i += 2;
            } else {
                i = bytes.len();
            }
            result.push_str(&query[start..i]);
            continue;
        }

        // Match original table name (case-insensitive for unquoted SQL identifiers)
        if i + orig_len <= bytes.len()
            && query.is_char_boundary(i)
            && query.is_char_boundary(i + orig_len)
            && query[i..i + orig_len].eq_ignore_ascii_case(original)
        {
            let is_valid_start = if i == 0 {
                true
            } else {
                let ch = query[..i].chars().next_back().unwrap();
                !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' || ch == '"')
            };

            let end = i + orig_len;
            let is_valid_end = if end == bytes.len() {
                true
            } else {
                let ch = query[end..].chars().next().unwrap();
                !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' || ch == '"')
            };

            if is_valid_start && is_valid_end {
                result.push_str(new_table);
                i = end;
                continue;
            }
        }

        let ch = query[i..].chars().next().unwrap();
        result.push(ch);
        i += ch.len_utf8();
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_replace_table_name() {
        let sql = "SELECT * FROM partner WHERE uid = $1";
        let res = replace_table_name(sql, "partner", "gopay.partner");
        assert_eq!(res, "SELECT * FROM gopay.partner WHERE uid = $1");
    }

    #[test]
    fn test_replace_table_name_preserves_literals_and_handles_case() {
        let sql = "SELECT * FROM PARTNER WHERE type = 'partner' -- partner comment";
        let res = replace_table_name(sql, "partner", "gopay.partner");
        assert_eq!(res, "SELECT * FROM gopay.partner WHERE type = 'partner' -- partner comment");

        // Empty original must not corrupt query
        assert_eq!(replace_table_name("SELECT 1", "", "x"), "SELECT 1");
    }

    #[test]
    fn test_format_truncated_debug_utf8_safe() {
        // Multi-byte UTF-8 character straddling byte boundary 100_000 must not panic
        let s = "a".repeat(99_998) + "🔥" + "b".repeat(100).as_str();
        let out = format_truncated_debug(&s);
        assert!(out.ends_with("... [TRUNCATED]"));
    }
}
