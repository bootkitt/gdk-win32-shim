//! The short log: warnings and errors only, each kind at most once a minute,
//! and a summary beside it of how often each kind came.
//!
//! `VICTORY_LOG_IMPORTANT=<path>` names the file (`0`: none). Unset, it is
//! `<stem>-onemli.log` beside `VICTORY_LOG_FILE` when that is set. The
//! summary is `<stem>-ozet.txt` beside it, written again every 15 seconds,
//! so a run that ends without a clean exit still has one at most that old.
//!
//! A kind is the target and the message with its digits left out: the
//! Streamline lines that carry their own clock are one kind, so are those
//! of one texture slot and another. A kind that comes again within a
//! minute of its last written line is only counted; its next written line
//! says how many were left out.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, Layer};

/// How long a kind's next line waits after the last one written.
const QUIET: Duration = Duration::from_secs(60);
/// How often the summary is written again.
const SUMMARY_EVERY: Duration = Duration::from_secs(15);
/// The most kinds the summary keeps apart; past them, one "others" row.
const MOST_KINDS: usize = 2000;
/// The longest sample line kept per kind, in bytes.
const SAMPLE: usize = 400;

/// The file this run's short log goes to, if any.
pub(super) fn path() -> Option<PathBuf> {
    match std::env::var_os("VICTORY_LOG_IMPORTANT") {
        Some(v) if v == "0" => None,
        Some(v) if !v.is_empty() => Some(PathBuf::from(v)),
        _ => {
            let full = PathBuf::from(std::env::var_os("VICTORY_LOG_FILE").filter(|v| !v.is_empty())?);
            Some(beside(&full, "-onemli.log"))
        }
    }
}

/// `path` with its extension replaced by `tail` after the stem.
fn beside(path: &Path, tail: &str) -> PathBuf {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    path.with_file_name(format!("{stem}{tail}"))
}

struct Kind {
    level: Level,
    target: String,
    sample: String,
    count: u64,
    /// Seconds since the Unix epoch.
    first: u64,
    last: u64,
    written: Option<Instant>,
    left_out: u64,
}

struct State {
    file: std::fs::File,
    kinds: HashMap<String, Kind>,
    others: u64,
    started: u64,
}

/// The layer; cloned into the summary thread.
pub(super) struct Important {
    state: Arc<Mutex<State>>,
}

impl Important {
    pub(super) fn open(path: &Path) -> Option<Important> {
        let file = std::fs::OpenOptions::new().create(true).append(true).open(path).ok()?;
        let state = Arc::new(Mutex::new(State {
            file,
            kinds: HashMap::new(),
            others: 0,
            started: now(),
        }));
        let summary = path.with_file_name(summary_name(path));
        let shared = Arc::clone(&state);
        let _ = std::thread::Builder::new().name("victory log summary".into()).spawn(move || {
            loop {
                std::thread::sleep(SUMMARY_EVERY);
                let text = shared.lock().map(|s| summary_text(&s)).unwrap_or_default();
                let _ = std::fs::write(&summary, text);
            }
        });
        Some(Important { state })
    }
}

fn summary_name(path: &Path) -> String {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = stem.strip_suffix("-onemli").unwrap_or(&stem);
    format!("{stem}-ozet.txt")
}

/// The message and the other fields of one event.
#[derive(Default)]
struct Text {
    message: String,
    fields: String,
}

impl Visit for Text {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message.push_str(value);
        } else {
            let _ = write!(self.fields, " {}={value:?}", field.name());
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            let _ = write!(self.message, "{value:?}");
        } else {
            let _ = write!(self.fields, " {}={value:?}", field.name());
        }
    }
}

impl<S: Subscriber> Layer<S> for Important {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let level = *event.metadata().level();
        if level > Level::WARN {
            return;
        }
        let target = event.metadata().target();
        let mut text = Text::default();
        event.record(&mut text);
        let key = format!("{level} {target} {}", without_digits(&text.message));
        let now_s = now();
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        let state = &mut *state;
        if !state.kinds.contains_key(&key) && state.kinds.len() >= MOST_KINDS {
            state.others += 1;
            return;
        }
        let mut sample = format!("{}{}", text.message, text.fields);
        sample.truncate(floor_char_boundary(&sample, SAMPLE));
        let kind = state.kinds.entry(key).or_insert_with(|| Kind {
            level,
            target: target.to_owned(),
            sample,
            count: 0,
            first: now_s,
            last: now_s,
            written: None,
            left_out: 0,
        });
        kind.count += 1;
        kind.last = now_s;
        if kind.written.is_some_and(|at| at.elapsed() < QUIET) {
            kind.left_out += 1;
            return;
        }
        let left_out = std::mem::take(&mut kind.left_out);
        kind.written = Some(Instant::now());
        let more = if left_out > 0 {
            format!("  [{left_out} more of this kind left out since its last line]")
        } else {
            String::new()
        };
        let _ = writeln!(
            state.file,
            "{} {level:>5} {target}: {}{}{more}",
            clock(now_s),
            text.message,
            text.fields
        );
    }
}

fn summary_text(state: &State) -> String {
    let mut kinds: Vec<&Kind> = state.kinds.values().collect();
    // (Errors first: tracing orders the less verbose level as the lesser.)
    kinds.sort_by(|a, b| a.level.cmp(&b.level).then(b.count.cmp(&a.count)));
    let errors: u64 = kinds.iter().filter(|k| k.level == Level::ERROR).map(|k| k.count).sum();
    let warnings: u64 = kinds.iter().filter(|k| k.level == Level::WARN).map(|k| k.count).sum();
    let mut out = format!(
        "# summary since {} (UTC), written at {}: {errors} errors, {warnings} warnings, {} kinds\n\
         # count  level  first     last      target: a line of the kind\n",
        clock(state.started),
        clock(now()),
        kinds.len()
    );
    for k in kinds {
        let _ = writeln!(
            out,
            "{:>7}  {:<5}  {}  {}  {}: {}",
            k.count,
            k.level,
            clock(k.first),
            clock(k.last),
            k.target,
            k.sample.replace('\n', " ")
        );
    }
    if state.others > 0 {
        let _ = writeln!(out, "{:>7}  (lines of kinds past the first {MOST_KINDS})", state.others);
    }
    out
}

fn without_digits(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    for c in message.chars() {
        if c.is_ascii_digit() {
            if !out.ends_with('#') {
                out.push('#');
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn floor_char_boundary(s: &str, at: usize) -> usize {
    if at >= s.len() {
        return s.len();
    }
    (0..=at).rev().find(|&i| s.is_char_boundary(i)).unwrap_or(0)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// `hh:mm:ss` of a time in seconds since the Unix epoch, UTC (as the full
/// log's stamps).
fn clock(secs: u64) -> String {
    let day = secs % 86_400;
    format!("{:02}:{:02}:{:02}", day / 3600, day / 60 % 60, day % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_leave_out_digits() {
        assert_eq!(
            without_digits("[14-48-34][streamline][warn][tid:32616][2572s:722ms:589us]dlfgPresent.cpp:1323"),
            "[#-#-#][streamline][warn][tid:#][#s:#ms:#us]dlfgPresent.cpp:#"
        );
    }

    #[test]
    fn names_beside_the_full_log() {
        let full = Path::new(r"C:\logs\victory-nvidia-20261129-150202.log");
        let short = beside(full, "-onemli.log");
        assert_eq!(short, Path::new(r"C:\logs\victory-nvidia-20261129-150202-onemli.log"));
        assert_eq!(summary_name(&short), "victory-nvidia-20261129-150202-ozet.txt");
    }

    #[test]
    fn a_kind_is_written_once_a_minute_and_summed_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("run-onemli.log");
        let layer = Important::open(&path).unwrap();
        let subscriber = tracing_subscriber::layer::SubscriberExt::with(tracing_subscriber::registry(), layer);
        tracing::subscriber::with_default(subscriber, || {
            for slot in 0..50 {
                tracing::warn!(slot, "a texture changed after its upload {}", slot);
            }
            tracing::error!("a device was lost");
            tracing::info!("not in the short log");
        });
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 2, "{text}");
        assert!(text.contains("a texture changed after its upload 0"));
        assert!(text.contains("a device was lost"));
        assert!(!text.contains("not in the short log"));
    }

    #[test]
    fn the_summary_counts_every_line() {
        let dir = tempfile::tempdir().unwrap();
        let layer = Important::open(&dir.path().join("x-onemli.log")).unwrap();
        let state = Arc::clone(&layer.state);
        let subscriber = tracing_subscriber::layer::SubscriberExt::with(tracing_subscriber::registry(), layer);
        tracing::subscriber::with_default(subscriber, || {
            for _ in 0..7 {
                tracing::warn!("again");
            }
            tracing::error!("once");
        });
        let text = summary_text(&state.lock().unwrap());
        assert!(text.contains("1 errors, 7 warnings, 2 kinds"), "{text}");
        let rows: Vec<&str> = text.lines().skip(2).collect();
        assert!(rows[0].contains("ERROR") && rows[0].trim_start().starts_with('1'), "{text}");
        assert!(rows[1].trim_start().starts_with('7'), "{text}");
    }
}
