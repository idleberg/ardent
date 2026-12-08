use std::fs;
use std::process::Command;

#[test]
fn logs_have_no_color_codes_when_stderr_is_redirected() {
	let dir = tempfile::tempdir().unwrap();
	let file = dir.path().join("dirty.nsi");
	fs::write(&file, "Section \"demo\"\n  DetailPrint \"x\"\nSectionEnd\n").unwrap();

	// One error line and one start line, so both the label and the symbol prefixes are covered.
	let output = Command::new(env!("CARGO_BIN_EXE_ardent"))
		.arg("check")
		.arg(&file)
		.arg(dir.path().join("missing.nsi"))
		.output()
		.expect("ardent runs");
	let stderr = String::from_utf8(output.stderr).expect("stderr is valid UTF-8");

	assert!(stderr.contains("ERROR"), "{stderr}");
	assert!(stderr.contains("Checking 1 file"), "{stderr}");
	assert!(!stderr.contains('\x1b'), "{stderr:?}");
}
