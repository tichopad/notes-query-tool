use std::io::{self, IsTerminal};
use std::path::Path;
use std::time::Duration;

use indicatif::{FormattedDuration, ProgressBar, ProgressFinish, ProgressState, ProgressStyle};
use nqt_core::SyncReport;

use crate::discovery::source_entries;

pub fn start(root: &Path, disabled: bool) -> Option<ProgressBar> {
    if disabled || !io::stderr().is_terminal() {
        return None;
    }
    let bar = ProgressBar::new_spinner().with_finish(ProgressFinish::AndClear);
    if bar.is_hidden() {
        return None;
    }
    bar.set_style(
        ProgressStyle::with_template("{spinner} Discovering files… {pos} found").unwrap(),
    );
    bar.enable_steady_tick(Duration::from_millis(250));
    // Only the real scan reads notes and determines whether deletion is safe.
    for _ in source_entries(root).flatten() {
        bar.inc(1);
    }
    let total = bar.position();
    bar.reset();
    bar.set_length(total);
    bar.set_style(
        ProgressStyle::with_template(
            "{spinner} Indexing [{wide_bar}] {percent}%  {pos}/{len} files  {elapsed_precise}  ETA {remaining}\n  {msg}",
        )
        .unwrap()
        .with_key("remaining", |state: &ProgressState, out: &mut dyn std::fmt::Write| {
            if state.pos() == 0 {
                let _ = out.write_str("—");
            } else {
                let _ = write!(out, "{}", FormattedDuration(state.eta()));
            }
        }),
    );
    bar.set_message("0 embedded · 0 reused");
    Some(bar)
}

pub fn update(bar: &ProgressBar, report: &SyncReport) {
    if report.seen > bar.length().unwrap_or_default() {
        bar.set_length(report.seen);
    }
    bar.set_position(report.seen);
    let seconds = bar.elapsed().as_secs_f64().max(0.001);
    bar.set_message(format!(
        "{} embedded · {} reused · {:.1} embeddings/s",
        report.embedded,
        report.reused,
        report.embedded as f64 / seconds
    ));
}
