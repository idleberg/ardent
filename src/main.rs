use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use clap_complete::{Shell, generate};
use glob::{Pattern, glob};

use ardent::{CommentStyle, EndOfLine, Formatter, FormatterOptions};

mod diff;
use diff::print_diff;

mod logger;
use logger::*;

#[derive(Parser)]
#[command(
	name = "ardent",
	version,
	about = "🍁 Ardent is an opinionated code formatter for NSIS scripts"
)]
struct Cli {
	#[arg(short = 'D', long, help = "Print debug messages")]
	debug: bool,

	#[arg(
		long,
		value_name = "SHELL",
		exclusive = true,
		help = "Print a shell completion script"
	)]
	completions: Option<Shell>,

	#[command(subcommand)]
	command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
	#[command(about = "Command to format NSIS scripts")]
	Format {
		#[arg(help = "Files or glob patterns to format")]
		files: Vec<String>,

		#[arg(short, long, help = "Edit files in-place")]
		write: bool,

		#[command(flatten)]
		formatting: FormattingArgs,
	},

	#[command(about = "Command to check if NSIS scripts are formatted correctly")]
	Check {
		#[arg(help = "Files or glob patterns to check")]
		files: Vec<String>,

		#[arg(short, long, help = "Edit files in-place, if check fails")]
		write: bool,

		#[arg(
			short = 'd',
			long,
			help = "Print a unified diff for each file with issues"
		)]
		diff: bool,

		#[arg(
			short = 'S',
			long,
			help = "Suppress all output except errors and warnings"
		)]
		silent: bool,

		#[command(flatten)]
		formatting: FormattingArgs,
	},
}

#[derive(Parser, Debug)]
#[command(next_help_heading = "Formatting Options")]
struct FormattingArgs {
	#[arg(
		short,
		long,
		value_enum,
		help = "Control how line-breaks are represented"
	)]
	eol: Option<EolArg>,

	#[arg(
		short,
		long,
		default_value_t = 2,
		help = "Number of units per indentation level"
	)]
	indent_size: usize,

	#[arg(short = 's', long, help = "Indent with spaces instead of tabs")]
	use_spaces: bool,

	#[arg(
		short = 'q',
		long,
		help = "Prefer single quotes instead of double quotes"
	)]
	single_quote: bool,

	#[arg(
		short = 'c',
		long,
		value_enum,
		help = "Unify the marker used for single-line comments (block comments are unaffected)"
	)]
	comment_style: Option<CommentStyleArg>,

	#[arg(short = 'T', long = "no-trim", help = "Do not trim empty lines")]
	no_trim: bool,

	#[arg(
		short = 'p',
		long,
		default_value_t = 120,
		help = "Maximum line width before wrapping with line continuations (0 to disable)"
	)]
	print_width: usize,
}

#[derive(Clone, Debug, ValueEnum)]
enum EolArg {
	Crlf,
	Lf,
}

#[derive(Clone, Debug, ValueEnum)]
enum CommentStyleArg {
	Hash,
	Semi,
}

fn default_eol() -> EndOfLine {
	if cfg!(windows) {
		EndOfLine::Crlf
	} else {
		EndOfLine::Lf
	}
}

fn dent_options_from(args: &FormattingArgs) -> FormatterOptions {
	FormatterOptions {
		end_of_line: Some(args.eol.as_ref().map_or_else(default_eol, |e| match e {
			EolArg::Crlf => EndOfLine::Crlf,
			EolArg::Lf => EndOfLine::Lf,
		})),
		indent_size: args.indent_size,
		trim_empty_lines: !args.no_trim,
		use_tabs: !args.use_spaces,
		print_width: args.print_width,
		single_quote: args.single_quote,
		comment_style: args.comment_style.as_ref().map(|c| match c {
			CommentStyleArg::Hash => CommentStyle::Hash,
			CommentStyleArg::Semi => CommentStyle::Semi,
		}),
	}
}

/// Expands the command-line paths and patterns into files, and returns them with the number of
/// patterns that matched nothing. Each of those is logged as an error. A path that exists is
/// taken as written rather than read as a pattern, so names containing `[` work.
fn resolve_files(patterns: &[String]) -> (Vec<PathBuf>, usize) {
	let mut files = Vec::new();
	let mut unmatched = 0;
	for pattern in patterns {
		let path = Path::new(pattern);
		let effective_patterns = if path.is_dir() {
			let base = Pattern::escape(pattern.trim_end_matches('/'));
			vec![format!("{base}/*.nsi"), format!("{base}/*.nsh")]
		} else if path.exists() {
			files.push(path.to_path_buf());
			continue;
		} else {
			vec![pattern.clone()]
		};

		let before = files.len();
		for pat in &effective_patterns {
			match glob(pat) {
				Ok(paths) => files.extend(paths.flatten()),
				Err(e) => logger_warn!("invalid glob pattern '{}': {}", pat, e),
			}
		}
		if files.len() == before {
			logger_error!("{} matches no files.", blue(&pattern));
			unmatched += 1;
		}
	}
	(files, unmatched)
}

fn is_nsis_file(path: &Path) -> bool {
	path.extension()
		.and_then(|e| e.to_str())
		.is_some_and(|ext| ext == "nsi" || ext == "nsh")
}

fn file_noun(count: usize) -> &'static str {
	if count == 1 { "file" } else { "files" }
}

fn init_formatter(
	patterns: &[String],
	formatting: &FormattingArgs,
	debug: bool,
	subcommand: &str,
) -> Result<Formatter, ExitCode> {
	if debug {
		logger_debug!("args={:?}, options={:?}", patterns, formatting);
	}

	if !formatting.use_spaces && formatting.indent_size != 2 {
		logger_warn!("the \"indent-size\" option is ignored when \"use-spaces\" is not set.");
	}

	if patterns.is_empty() && io::stdin().is_terminal() {
		Cli::command()
			.find_subcommand_mut(subcommand)
			.unwrap()
			.print_help()
			.unwrap();
		return Err(ExitCode::from(2));
	}

	Formatter::new(dent_options_from(formatting)).map_err(|e| {
		logger_error!("{e}");
		ExitCode::from(1)
	})
}

/// Checks `contents` like [`Formatter::check`], but keeps a leading byte order mark on the result.
/// Formatting strips the mark, yet makensis reads it to pick the file's encoding, so a file that is
/// written back must keep it.
fn check_keeping_bom(formatter: &Formatter, contents: &str) -> Result<Option<String>, String> {
	let Some(text) = contents.strip_prefix('\u{FEFF}') else {
		return formatter.check(contents);
	};
	Ok(formatter
		.check(text)?
		.map(|formatted| format!("\u{FEFF}{formatted}")))
}

fn format_stdin(formatter: &Formatter) -> Result<(String, Option<String>), ExitCode> {
	let raw_contents = io::read_to_string(io::stdin()).map_err(|e| {
		logger_error!("reading stdin: {e}");
		ExitCode::from(2)
	})?;
	let result = check_keeping_bom(formatter, &raw_contents).map_err(|e| {
		logger_error!("parsing stdin: {e}");
		ExitCode::from(2)
	})?;
	Ok((raw_contents, result))
}

/// Runs `on_result` for every file that could be read and parsed, and returns the number of
/// files that failed. Failures must surface in the exit code: a file that cannot be parsed
/// produces no output at all, so silently succeeding would look like an empty format result.
fn for_each_file(
	files: &[PathBuf],
	formatter: &Formatter,
	mut on_result: impl FnMut(&Path, &str, Option<String>, u128),
) -> usize {
	let mut failures = 0;

	for file in files {
		if !is_nsis_file(file) {
			logger_warn!("{} is not an NSIS script, skipping.", blue(&file.display()));
			continue;
		}

		// Not dead: a wildcard glob also yields dangling symlinks, which are skipped rather than
		// counted as a failure.
		if !file.exists() {
			logger_warn!("{} does not exist, skipping.", blue(&file.display()));
			continue;
		}

		let start = Instant::now();
		let raw_contents = match fs::read_to_string(file) {
			Ok(c) => c,
			Err(e) => {
				logger_error!("reading {}: {e}", blue(&file.display()));
				failures += 1;
				continue;
			}
		};

		let result = match check_keeping_bom(formatter, &raw_contents) {
			Ok(r) => r,
			Err(e) => {
				logger_error!("parsing {}: {e}", blue(&file.display()));
				failures += 1;
				continue;
			}
		};

		let duration = start.elapsed().as_millis();
		on_result(file, &raw_contents, result, duration);
	}

	failures
}

fn run_format(
	patterns: &[String],
	write: bool,
	formatting: &FormattingArgs,
	debug: bool,
) -> ExitCode {
	let formatter = match init_formatter(patterns, formatting, debug, "format") {
		Ok(f) => f,
		Err(code) => return code,
	};

	if patterns.is_empty() {
		if write {
			logger_warn!("the \"--write\" option is ignored when reading from stdin.");
		}
		let (raw_contents, result) = match format_stdin(&formatter) {
			Ok(r) => r,
			Err(code) => return code,
		};
		let output = result.as_deref().unwrap_or(&raw_contents);
		let _ = io::stdout().write_all(output.as_bytes());
		return ExitCode::SUCCESS;
	}

	let (files, num_unmatched) = resolve_files(patterns);
	if files.is_empty() {
		logger_error!("no valid input files provided, exiting.");
		return ExitCode::from(2);
	}

	if write {
		logger_start!("Formatting {} {}...", files.len(), file_noun(files.len()));
	}

	let outer_start = Instant::now();
	let mut num_formatted: usize = 0;
	let mut num_unchanged: usize = 0;
	let mut num_write_errors: usize = 0;

	let num_errors = for_each_file(
		&files,
		&formatter,
		|file, raw_contents, result, duration| {
			if write {
				if let Some(formatted) = result {
					num_formatted += 1;
					if let Err(e) = fs::write(file, &formatted) {
						logger_error!("writing {}: {e}", blue(&file.display()));
						num_write_errors += 1;
						return;
					}
					logger_info!(
						"{} formatted {}",
						blue(&file.display()),
						dim(&format_args!("({}ms)", duration))
					);
				} else {
					num_unchanged += 1;
					logger_info!(
						"{} already formatted {}",
						blue(&file.display()),
						dim(&format_args!("({}ms)", duration))
					);
				}
			} else {
				let output = result.as_deref().unwrap_or(raw_contents);
				let _ = io::stdout().write_all(output.as_bytes());
			}
		},
	);

	if write {
		let outer_duration = outer_start.elapsed().as_millis();
		let total = num_formatted + num_unchanged;
		let summary = if num_formatted == 0 {
			format!(
				"All {} {} already formatted.",
				total,
				if total == 1 { "file was" } else { "files" }
			)
		} else {
			format!(
				"Formatted {} of {} {}.",
				num_formatted,
				total,
				file_noun(total)
			)
		};
		logger_success!("Completed in {}ms. {}", outer_duration, summary);
	}

	if num_errors + num_write_errors + num_unmatched > 0 {
		ExitCode::from(2)
	} else {
		ExitCode::SUCCESS
	}
}

fn run_check(
	patterns: &[String],
	write: bool,
	diff: bool,
	formatting: &FormattingArgs,
	debug: bool,
) -> ExitCode {
	let formatter = match init_formatter(patterns, formatting, debug, "check") {
		Ok(f) => f,
		Err(code) => return code,
	};

	if patterns.is_empty() {
		logger_start!("Checking standard input...");
		if write {
			logger_warn!("the \"--write\" option is ignored when reading from stdin.");
		}
		let start = Instant::now();
		let (raw_contents, result) = match format_stdin(&formatter) {
			Ok(r) => r,
			Err(code) => return code,
		};
		let duration = start.elapsed().as_millis();
		return if let Some(formatted) = &result {
			if diff && !is_silent() {
				print_diff(None, &raw_contents, formatted);
			}
			logger_warn!(
				"Script has issues {}",
				dim(&format_args!("({}ms)", duration))
			);
			logger_success!("Completed in {}ms.", duration);
			ExitCode::from(1)
		} else {
			logger_info!(
				"Script already formatted {}",
				dim(&format_args!("({}ms)", duration))
			);
			logger_success!("Completed in {}ms.", duration);
			ExitCode::SUCCESS
		};
	}

	let (files, num_unmatched) = resolve_files(patterns);
	if files.is_empty() {
		logger_error!("no valid input files provided, exiting.");
		return ExitCode::from(2);
	}

	logger_start!("Checking {} {}...", files.len(), file_noun(files.len()));

	let outer_start = Instant::now();
	let mut num_issues: usize = 0;
	let mut num_unchanged: usize = 0;
	let mut num_write_errors: usize = 0;

	let num_errors = for_each_file(
		&files,
		&formatter,
		|file, raw_contents, result, duration| {
			if let Some(formatted) = result {
				num_issues += 1;
				if diff && !is_silent() {
					print_diff(Some(&file.display().to_string()), raw_contents, &formatted);
				}
				if write {
					if let Err(e) = fs::write(file, &formatted) {
						logger_error!("writing {}: {e}", blue(&file.display()));
						num_write_errors += 1;
						return;
					}
					logger_info!(
						"{} formatted {}",
						blue(&file.display()),
						dim(&format_args!("({}ms)", duration))
					);
				} else {
					logger_warn!(
						"{} has issues {}",
						blue(&file.display()),
						dim(&format_args!("({}ms)", duration))
					);
				}
			} else {
				num_unchanged += 1;
				logger_info!(
					"{} already formatted {}",
					blue(&file.display()),
					dim(&format_args!("({}ms)", duration))
				);
			}
		},
	);

	let outer_duration = outer_start.elapsed().as_millis();
	let total = num_issues + num_unchanged;
	let summary = if num_issues == 0 {
		format!("All {} {} formatted correctly.", total, file_noun(total))
	} else {
		format!(
			"Found formatting issues in {} of {} {}.",
			num_issues,
			total,
			file_noun(total)
		)
	};
	logger_success!("Completed in {}ms. {}", outer_duration, summary);

	// A file that could not be read or parsed was never checked at all, so it outranks
	// "found formatting issues" — report it as an error instead.
	if num_errors + num_write_errors + num_unmatched > 0 {
		ExitCode::from(2)
	} else if num_issues > 0 {
		ExitCode::from(1)
	} else {
		ExitCode::SUCCESS
	}
}

fn main() -> ExitCode {
	let cli = Cli::parse();

	// To stdout, for the user to redirect where their shell wants it. Writing the
	// file here would mean four shells with four different rules, and a script that
	// goes stale on the next upgrade with nothing to notice it.
	if let Some(shell) = cli.completions {
		// Buffered, then written in one go: `generate` unwraps its writes, so handing it
		// stdout directly turns `ardent --completions zsh | head` into a panic.
		let mut script = Vec::new();
		generate(shell, &mut Cli::command(), "ardent", &mut script);

		return match io::stdout().write_all(&script) {
			Err(error) if error.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
			Err(error) => {
				logger_error!("{error}");
				ExitCode::FAILURE
			}
			Ok(()) => ExitCode::SUCCESS,
		};
	}

	match cli.command {
		Some(Commands::Format {
			files,
			write,
			formatting,
		}) => run_format(&files, write, &formatting, cli.debug),
		Some(Commands::Check {
			files,
			write,
			diff,
			silent,
			formatting,
		}) => {
			if silent {
				logger::SILENT.store(true, std::sync::atomic::Ordering::Relaxed);
			}
			run_check(&files, write, diff, &formatting, cli.debug)
		}
		None => {
			Cli::command().print_help().unwrap();
			ExitCode::from(2)
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::fs;

	#[test]
	fn completions_name_the_binary_and_every_subcommand() {
		let mut script = Vec::new();
		generate(Shell::Bash, &mut Cli::command(), "ardent", &mut script);
		let script = String::from_utf8(script).unwrap();

		assert!(script.contains("ardent"));
		for subcommand in ["format", "check", "--completions"] {
			assert!(script.contains(subcommand), "{subcommand} is missing");
		}
	}

	#[test]
	fn check_keeping_bom_restores_the_mark() {
		let formatter = Formatter::new(FormatterOptions::default()).unwrap();

		assert_eq!(
			check_keeping_bom(&formatter, "\u{FEFF}name \"a\"\n").unwrap(),
			Some("\u{FEFF}Name \"a\"\n".to_string())
		);
		// A formatted file with a mark is unchanged, not reformatted to drop it.
		assert_eq!(
			check_keeping_bom(&formatter, "\u{FEFF}Name \"a\"\n").unwrap(),
			None
		);
		assert_eq!(
			check_keeping_bom(&formatter, "name \"a\"\n").unwrap(),
			Some("Name \"a\"\n".to_string())
		);
	}

	#[test]
	fn resolve_files_expands_directory() {
		let dir = tempfile::tempdir().unwrap();
		fs::write(dir.path().join("a.nsi"), "").unwrap();
		fs::write(dir.path().join("b.nsh"), "").unwrap();
		fs::write(dir.path().join("c.txt"), "").unwrap();

		let patterns = vec![dir.path().to_str().unwrap().to_string()];
		let (files, _) = resolve_files(&patterns);

		assert_eq!(files.len(), 2);
		assert!(files.iter().any(|f| f.extension().unwrap() == "nsi"));
		assert!(files.iter().any(|f| f.extension().unwrap() == "nsh"));
	}

	#[test]
	fn resolve_files_does_not_recurse_into_subdirectories() {
		let dir = tempfile::tempdir().unwrap();
		fs::write(dir.path().join("top.nsi"), "").unwrap();
		let sub = dir.path().join("sub");
		fs::create_dir(&sub).unwrap();
		fs::write(sub.join("nested.nsi"), "").unwrap();

		let patterns = vec![dir.path().to_str().unwrap().to_string()];
		let (files, _) = resolve_files(&patterns);

		assert_eq!(files.len(), 1);
		assert!(files[0].file_name().unwrap() == "top.nsi");
	}
}
