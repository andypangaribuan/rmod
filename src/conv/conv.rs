/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

use chrono::{DateTime, Utc};

/// Formats a DateTime<Utc> into a string with the given format.
pub fn time_parse(dt: DateTime<Utc>, format: &str) -> String {
    dt.format(format).to_string()
}

/// Fallible version of `time_parse` that returns `Err` instead of panicking on invalid strftime specifiers.
pub fn try_time_parse(dt: DateTime<Utc>, format: &str) -> Result<String, std::fmt::Error> {
    use std::fmt::Write;
    let mut out = String::new();
    write!(&mut out, "{}", dt.format(format))?;
    Ok(out)
}
