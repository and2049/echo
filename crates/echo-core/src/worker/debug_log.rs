use std::io::Write;

const MAX_LOG_BYTES: u64 = 1_000_000;

/// Appends `line` to the debug log `name`, starting the file over once it grows past ~1MB so a
/// long-running install never accumulates an unbounded log.
pub(crate) fn append(name: &str, line: &str) {
    let path = crate::config::debug_log_path(name);
    if std::fs::metadata(&path).is_ok_and(|meta| meta.len() > MAX_LOG_BYTES) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(file, "{line}");
    }
}

/// [`append`] with an RFC 3339 timestamp in front of `message`.
pub(crate) fn append_stamped(name: &str, message: &str) {
    append(
        name,
        &format!("{} {message}", chrono::Utc::now().to_rfc3339()),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_lines_and_starts_over_past_the_size_cap() {
        let name = format!("echo-debug-test-{}.log", std::process::id());
        let path = crate::config::debug_log_path(&name);
        let _ = std::fs::remove_file(&path);

        append(&name, "first");
        append(&name, "second");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first\nsecond\n");

        std::fs::write(&path, vec![b'x'; MAX_LOG_BYTES as usize + 1]).unwrap();
        append(&name, "fresh");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "fresh\n");
        let _ = std::fs::remove_file(&path);
    }
}
