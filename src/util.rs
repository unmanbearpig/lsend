use localsend::util::filename::{self, Rules};
use std::path::{Path, PathBuf};

pub fn sanitized_name(remote_name: &str) -> String {
    filename::sanitize_path(remote_name, Rules::current())
}

pub fn collision_name(dir: &Path, name: &str, index: usize) -> PathBuf {
    if index == 0 {
        return dir.join(name);
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    dir.join(format!("{stem} ({index}){extension}"))
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Removes terminal control characters from peer-controlled display text.
pub fn terminal_safe(value: &str, multiline: bool) -> String {
    value
        .chars()
        .map(|character| {
            if character == '\n' && multiline {
                '\n'
            } else if character == '\t' {
                ' '
            } else if character.is_control() {
                '�'
            } else {
                character
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untrusted_paths_are_flattened() {
        assert_eq!(sanitized_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitized_name(r"..\..\secret.txt"), "secret.txt");
    }

    #[test]
    fn collision_suffix_precedes_extension() {
        assert_eq!(
            collision_name(Path::new("/downloads"), "report.tar.gz", 2),
            Path::new("/downloads/report.tar (2).gz")
        );
    }

    #[test]
    fn terminal_escape_sequences_are_neutralized() {
        assert_eq!(terminal_safe("safe\u{1b}[31m", false), "safe�[31m");
        assert_eq!(terminal_safe("one\ntwo", true), "one\ntwo");
        assert_eq!(terminal_safe("one\ntwo", false), "one�two");
    }
}
