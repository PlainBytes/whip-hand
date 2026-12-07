//! `format.ts`: human-readable sizes and spans, spelled once for every
//! surface that shows them.

use crate::js::{number_to_string, to_fixed};

const KB: f64 = 1024.0;
const MB: f64 = 1024.0 * 1024.0;

/// `1.2 MB`, `340 KB`, `12 B`: one decimal only where it carries information.
pub fn format_bytes(bytes: f64) -> String {
    if bytes >= MB {
        return format!("{} MB", to_fixed(bytes / MB, 1));
    }
    if bytes >= KB {
        // Math.round: halves go up.
        return format!("{} KB", number_to_string((bytes / KB + 0.5).floor()));
    }
    format!("{} B", number_to_string(bytes))
}

/// A span at the coarsest useful precision, seconds floored.
pub fn format_elapsed(ms: f64) -> String {
    let total_seconds = (ms.max(0.0) / 1000.0).floor() as u64;
    if total_seconds < 60 {
        return format!("{total_seconds}s");
    }
    let total_minutes = total_seconds / 60;
    if total_minutes < 60 {
        return format!("{total_minutes}m {}s", total_seconds % 60);
    }
    format!("{}h {}m", total_minutes / 60, total_minutes % 60)
}

/// `$0.42`: a dollar cost to the cent, as every summary of spend shows it.
/// (`run.log` keeps the runner's own figure, unrounded.)
pub fn format_usd(usd: f64) -> String {
    format!("${}", to_fixed(usd, 2))
}

/// `950`, `12.3k`, `1.2M`: a token count at the precision a glance needs.
/// One decimal under 100 of a unit, dropped when it is `.0`; whole units from
/// 100 up. A count that would round to `1000k` is shown as `1M` instead.
pub fn format_tokens(n: f64) -> String {
    fn scaled(v: f64, unit: &str) -> String {
        let text = if v < 100.0 {
            to_fixed(v, 1)
        } else {
            // Math.round: halves go up.
            number_to_string((v + 0.5).floor())
        };
        format!("{}{unit}", text.strip_suffix(".0").unwrap_or(&text))
    }
    if n < 1000.0 {
        return number_to_string(n);
    }
    if n < 999_500.0 {
        return scaled(n / 1000.0, "k");
    }
    scaled(n / 1_000_000.0, "M")
}

/// `stage 2 of 7 · Add API routes`.
pub fn stage_label(index: &str, total: &str, title: &str) -> String {
    format!("stage {index} of {total} · {title}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes() {
        assert_eq!(format_bytes(12.0), "12 B");
        assert_eq!(format_bytes(1536.0), "2 KB");
        assert_eq!(format_bytes(348_160.0), "340 KB");
        assert_eq!(format_bytes(1_310_720.0), "1.3 MB");
    }

    #[test]
    fn usd() {
        assert_eq!(format_usd(0.4166), "$0.42");
        assert_eq!(format_usd(3.0), "$3.00");
    }

    #[test]
    fn tokens() {
        assert_eq!(format_tokens(0.0), "0");
        assert_eq!(format_tokens(950.0), "950");
        assert_eq!(format_tokens(1000.0), "1k");
        assert_eq!(format_tokens(12_345.0), "12.3k");
        assert_eq!(format_tokens(99_960.0), "100k");
        assert_eq!(format_tokens(123_456.0), "123k");
        assert_eq!(format_tokens(999_499.0), "999k");
        assert_eq!(format_tokens(999_500.0), "1M");
        assert_eq!(format_tokens(1_234_567.0), "1.2M");
        assert_eq!(format_tokens(250_000_000.0), "250M");
    }

    #[test]
    fn elapsed() {
        assert_eq!(format_elapsed(-5.0), "0s");
        assert_eq!(format_elapsed(61_999.0), "1m 1s");
        assert_eq!(format_elapsed(3_660_000.0), "1h 1m");
    }
}
