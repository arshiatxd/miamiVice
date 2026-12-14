//! One tracing setup for every binary.

use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// The most verbose level this build can log.
const CAP: LevelFilter = if cfg!(feature = "diagnostics") {
    LevelFilter::TRACE
} else {
    LevelFilter::INFO
};

/// The filter without `MIVC_LOG`: info, and in a diagnostics build the
/// debug lines of the layer's own crates (every target starting `MiamiVice`).
const DEFAULT: &str = if cfg!(feature = "diagnostics") {
    "info,mivc=debug"
} else {
    "info"
};

pub fn init() {
    let filter = filter(crate::env("MIVC_LOG").ok(), std::env::var("RUST_LOG").ok());
    let _ = tracing_subscriber::registry()
        .with(CAP)
        .with(filter)
        .with(
            tracing_subscriber::fmt::layer()
                .with_target(true)
                .with_writer(std::io::stderr),
        )
        .try_init();
}

/// The filter `MIVC_LOG` (or `LARP_LOG`) asks for, else `RUST_LOG`'s, else
/// [`DEFAULT`]. Surrounding whitespace goes, as cmd keeps it (`set
fn filter(mivc: Option<String>, rust: Option<String>) -> EnvFilter {
    [mivc, rust]
        .into_iter()
        .flatten()
        .map(|v| v.trim().to_owned())
        .find(|v| !v.is_empty())
        .and_then(|v| EnvFilter::try_new(v).ok())
        .unwrap_or_else(|| EnvFilter::new(DEFAULT))
}

#[cfg(test)]
mod filter_tests {
    use super::{DEFAULT, filter};
    use tracing_subscriber::filter::LevelFilter;

    fn read(mivc: Option<&str>, rust: Option<&str>) -> String {
        filter(mivc.map(str::to_owned), rust.map(str::to_owned)).to_string()
    }

    #[test]
    fn an_empty_value_is_as_unset() {
        assert_eq!(read(Some(""), None), DEFAULT);
        assert_eq!(read(Some("  "), None), DEFAULT);
        assert_eq!(read(Some(""), Some("warn")), "warn");
        let off = filter(Some(String::new()), None).max_level_hint();
        assert_ne!(off, Some(LevelFilter::OFF), "an empty MIVC_LOG must not silence every line");
    }

    #[test]
    fn the_spaces_cmd_keeps_are_not_part_of_the_filter() {
        assert_eq!(read(Some("info "), None), "info");
        assert_eq!(read(Some("mivc_loader=trace,info "), None), "mivc_loader=trace,info");
        assert_eq!(read(None, Some(" debug\r")), "debug");
    }

    #[test]
    fn mivc_log_wins_over_rust_log() {
        assert_eq!(read(Some("warn"), Some("trace")), "warn");
        assert_eq!(read(None, Some("trace")), "trace");
        assert_eq!(read(None, None), DEFAULT);
    }
}
