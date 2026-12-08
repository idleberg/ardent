use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};

const UNFORMATTED: &str = "Section \"demo\"\n  DetailPrint \"x\"\nSectionEnd\n";
const FORMATTED: &str = "Section \"demo\"\n\tDetailPrint \"x\"\nSectionEnd\n";
// The string is never closed, so this cannot be parsed.
const UNPARSEABLE: &str = "Section \"demo\"\n\tDetailPrint \"x\nSectionEnd\n";

struct Run {
	stdout: String,
	code: Option<i32>,
}

fn run(subcommand: &str, args: &[&str]) -> Run {
	let output = Command::new(env!("CARGO_BIN_EXE_ardent"))
		.arg(subcommand)
		.args(args)
		.output()
		.expect("ardent runs");

	Run {
		stdout: String::from_utf8(output.stdout).expect("stdout is valid UTF-8"),
		code: output.status.code(),
	}
}

#[test]
fn format_exits_with_an_error_when_a_file_cannot_be_parsed() {
	let dir = tempfile::tempdir().unwrap();
	let file = dir.path().join("broken.nsi");
	fs::write(&file, UNPARSEABLE).unwrap();

	let result = run("format", &[file.to_str().unwrap()]);

	// Nothing is written to stdout for an unparseable file, so exiting 0 here would look
	// exactly like formatting a file to nothing.
	assert_eq!(result.code, Some(2));
	assert!(result.stdout.is_empty(), "{}", result.stdout);
}

#[test]
fn format_exits_with_an_error_even_when_other_files_succeed() {
	let dir = tempfile::tempdir().unwrap();
	let good = dir.path().join("good.nsi");
	let bad = dir.path().join("broken.nsi");
	fs::write(&good, FORMATTED).unwrap();
	fs::write(&bad, UNPARSEABLE).unwrap();

	let result = run("format", &[good.to_str().unwrap(), bad.to_str().unwrap()]);

	assert_eq!(result.code, Some(2));
	assert_eq!(result.stdout, FORMATTED);
}

#[test]
fn format_exits_successfully_for_a_parseable_file() {
	let dir = tempfile::tempdir().unwrap();
	let file = dir.path().join("dirty.nsi");
	fs::write(&file, UNFORMATTED).unwrap();

	let result = run("format", &[file.to_str().unwrap()]);

	assert_eq!(result.code, Some(0));
	assert_eq!(result.stdout, FORMATTED);
}

#[test]
fn check_exits_with_an_error_when_a_file_cannot_be_parsed() {
	let dir = tempfile::tempdir().unwrap();
	let file = dir.path().join("broken.nsi");
	fs::write(&file, UNPARSEABLE).unwrap();

	let result = run("check", &[file.to_str().unwrap()]);

	// 2 (error) rather than 1 (formatting issues) — the file was never checked at all.
	assert_eq!(result.code, Some(2));
}

#[test]
fn check_reports_an_error_over_formatting_issues() {
	let dir = tempfile::tempdir().unwrap();
	let dirty = dir.path().join("dirty.nsi");
	let bad = dir.path().join("broken.nsi");
	fs::write(&dirty, UNFORMATTED).unwrap();
	fs::write(&bad, UNPARSEABLE).unwrap();

	let result = run("check", &[dirty.to_str().unwrap(), bad.to_str().unwrap()]);

	assert_eq!(result.code, Some(2));
}

#[cfg(unix)]
#[test]
fn check_skips_a_dangling_symlink_instead_of_failing() {
	let dir = tempfile::tempdir().unwrap();
	fs::write(dir.path().join("good.nsi"), FORMATTED).unwrap();
	std::os::unix::fs::symlink(dir.path().join("gone.nsi"), dir.path().join("link.nsi")).unwrap();

	// The wildcard matches the dangling link too; it is a warning, not a read error.
	let result = run("check", &[&format!("{}/*.nsi", dir.path().display())]);

	assert_eq!(result.code, Some(0));
}

#[test]
fn check_exits_with_an_error_when_a_named_file_does_not_exist() {
	let dir = tempfile::tempdir().unwrap();
	let good = dir.path().join("good.nsi");
	fs::write(&good, FORMATTED).unwrap();

	let missing = dir.path().join("typo.nsi");
	let result = run(
		"check",
		&[good.to_str().unwrap(), missing.to_str().unwrap()],
	);

	// A renamed script must not let CI go green.
	assert_eq!(result.code, Some(2));
}

#[test]
fn format_exits_with_an_error_when_a_named_file_does_not_exist() {
	let dir = tempfile::tempdir().unwrap();
	let good = dir.path().join("good.nsi");
	fs::write(&good, FORMATTED).unwrap();

	let missing = dir.path().join("typo.nsi");
	let result = run(
		"format",
		&[good.to_str().unwrap(), missing.to_str().unwrap()],
	);

	assert_eq!(result.code, Some(2));
	assert_eq!(result.stdout, FORMATTED);
}

#[test]
fn check_exits_with_an_error_when_a_wildcard_matches_nothing() {
	let dir = tempfile::tempdir().unwrap();
	let good = dir.path().join("good.nsi");
	fs::write(&good, FORMATTED).unwrap();

	let empty = format!("{}/*.nsh", dir.path().display());
	let result = run("check", &[good.to_str().unwrap(), &empty]);

	assert_eq!(result.code, Some(2));
}

#[test]
fn check_reads_a_file_with_brackets_in_its_name() {
	let dir = tempfile::tempdir().unwrap();
	let file = dir.path().join("My [App].nsi");
	fs::write(&file, FORMATTED).unwrap();

	let result = run("check", &[file.to_str().unwrap()]);

	assert_eq!(result.code, Some(0));
}

#[test]
fn check_reads_a_folder_with_brackets_in_its_name() {
	let dir = tempfile::tempdir().unwrap();
	let folder = dir.path().join("My [App]");
	fs::create_dir(&folder).unwrap();
	fs::write(folder.join("x.nsi"), UNFORMATTED).unwrap();

	let result = run("check", &[folder.to_str().unwrap()]);

	// 1, not 2: the file inside was found and checked.
	assert_eq!(result.code, Some(1));
}

#[test]
fn format_exits_with_an_error_when_no_input_files_are_found() {
	let dir = tempfile::tempdir().unwrap();
	let empty = format!("{}/*.nsi", dir.path().display());

	let result = run("format", &[&empty]);

	// Same as `check`: nothing to format is an error, not a formatting issue.
	assert_eq!(result.code, Some(2));
}

#[test]
fn format_warns_that_write_is_ignored_on_stdin() {
	let mut child = Command::new(env!("CARGO_BIN_EXE_ardent"))
		.args(["format", "--write"])
		.stdin(Stdio::piped())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.spawn()
		.expect("ardent runs");
	child
		.stdin
		.take()
		.unwrap()
		.write_all(UNFORMATTED.as_bytes())
		.unwrap();
	let output = child.wait_with_output().unwrap();

	assert_eq!(output.status.code(), Some(0));
	assert_eq!(String::from_utf8(output.stdout).unwrap(), FORMATTED);
	let stderr = String::from_utf8(output.stderr).unwrap();
	assert!(stderr.contains("\"--write\" option is ignored"), "{stderr}");
}
