use std::fmt;
use std::io::IsTerminal;
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;

pub(crate) static SILENT: AtomicBool = AtomicBool::new(false);

pub fn is_silent() -> bool {
	SILENT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Logs go to stderr, so color follows stderr being a terminal and `NO_COLOR` (https://no-color.org).
fn use_color() -> bool {
	static COLOR: OnceLock<bool> = OnceLock::new();
	*COLOR.get_or_init(|| {
		std::io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty())
	})
}

fn paint(code: &str, value: &dyn fmt::Display) -> String {
	if use_color() {
		format!("\x1b[{code}m{value}\x1b[0m")
	} else {
		value.to_string()
	}
}

fn is_unicode_supported() -> bool {
	if cfg!(windows) {
		std::env::var("CI").is_ok()
			|| std::env::var("WT_SESSION").is_ok()
			|| std::env::var("TERM_PROGRAM").is_ok_and(|v| v == "vscode")
			|| std::env::var("TERM").is_ok_and(|v| v == "xterm-256color" || v == "alacritty")
	} else {
		std::env::var("TERM").is_ok_and(|v| v != "dumb" && v != "linux")
	}
}

pub enum Level {
	Debug,
	Info,
	Warn,
	Error,
	Success,
	Start,
}

impl Level {
	fn prefix(&self) -> String {
		let unicode = is_unicode_supported();
		match self {
			Level::Debug => {
				let sym = if unicode { "⚙" } else { "D" };
				paint("90", &sym)
			}
			Level::Info => {
				let sym = if unicode { "ℹ" } else { "i" };
				paint("36", &sym)
			}
			Level::Warn if !use_color() => "WARN".to_string(),
			Level::Warn => paint("43;30", &" WARN "),
			Level::Error if !use_color() => "ERROR".to_string(),
			Level::Error => paint("41;30", &" ERROR "),
			Level::Success => {
				let sym = if unicode { "✔" } else { "√" };
				paint("32", &sym)
			}
			Level::Start => {
				let sym = if unicode { "◐" } else { "*" };
				paint("35", &sym)
			}
		}
	}

	fn has_padding(&self) -> bool {
		matches!(self, Level::Warn | Level::Error)
	}
}

pub fn log(level: Level, args: fmt::Arguments<'_>) {
	if level.has_padding() {
		eprintln!("\n{} {}\n", level.prefix(), args);
	} else {
		eprintln!("{} {}", level.prefix(), args);
	}
}

pub fn blue(value: &dyn fmt::Display) -> String {
	paint("34", value)
}

pub fn dim(value: &dyn fmt::Display) -> String {
	paint("2", value)
}

/// Logs at `$level` unless `--silent` is set. Warnings and errors bypass it.
macro_rules! logger_unless_silent {
    ($level:ident, $($arg:tt)*) => {
        if !$crate::logger::is_silent() {
            $crate::logger::log($crate::logger::Level::$level, format_args!($($arg)*))
        }
    };
}

macro_rules! logger_debug {
    ($($arg:tt)*) => { $crate::logger::logger_unless_silent!(Debug, $($arg)*) };
}

macro_rules! logger_info {
    ($($arg:tt)*) => { $crate::logger::logger_unless_silent!(Info, $($arg)*) };
}

macro_rules! logger_warn {
    ($($arg:tt)*) => { $crate::logger::log($crate::logger::Level::Warn, format_args!($($arg)*)) };
}

macro_rules! logger_error {
    ($($arg:tt)*) => { $crate::logger::log($crate::logger::Level::Error, format_args!($($arg)*)) };
}

macro_rules! logger_success {
    ($($arg:tt)*) => { $crate::logger::logger_unless_silent!(Success, $($arg)*) };
}

macro_rules! logger_start {
    ($($arg:tt)*) => { $crate::logger::logger_unless_silent!(Start, $($arg)*) };
}

pub(crate) use logger_debug;
pub(crate) use logger_error;
pub(crate) use logger_info;
pub(crate) use logger_start;
pub(crate) use logger_success;
pub(crate) use logger_unless_silent;
pub(crate) use logger_warn;
