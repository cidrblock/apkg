use super::*;

#[test]
fn durations() {
    assert_eq!(human_duration(Duration::from_millis(850)), "850ms");
    assert_eq!(human_duration(Duration::from_millis(4210)), "4.2s");
    assert_eq!(human_duration(Duration::from_secs(125)), "2m 05s");
    assert_eq!(human_duration(Duration::from_secs(3780)), "1h 03m");
}

#[test]
fn mode_choice() {
    assert_eq!(Mode::choose(1, true, false), Mode::Verbose);
    assert_eq!(Mode::choose(2, false, false), Mode::Verbose);
    assert_eq!(Mode::choose(0, true, false), Mode::Interactive);
    assert_eq!(Mode::choose(0, true, true), Mode::Plain);
    assert_eq!(Mode::choose(0, false, false), Mode::Plain);
}

#[test]
fn visible_text() {
    assert_eq!(
        visible("Copying blob 10%\rCopying blob done  "),
        "Copying blob done"
    );
    assert_eq!(
        visible("\u{1b}[1mSTEP 3/9: RUN x\u{1b}[0m"),
        "STEP 3/9: RUN x"
    );
    assert_eq!(visible("   "), "");
}

#[test]
fn records_output_and_saves_log() {
    // Tests share the process-wide UI (plain mode, nothing initialised).
    let dir = tempfile::tempdir().unwrap();
    set_log_dir(dir.path());
    let s = step("ui-test step");
    command("ui-test-cmd --flag");
    output_line("ui-test-line-1");
    output_line("ui-test-line-2\r");
    s.done_with("ok");
    let failed = step("ui-test failing step");
    output_line("ui-test-before-failure");
    drop(failed);

    let path = save_log().expect("log saved");
    assert_eq!(path, dir.path().join(LOG_FILE));
    let log = std::fs::read_to_string(path).unwrap();
    for needle in [
        "==> ui-test step",
        "$ ui-test-cmd --flag",
        "ui-test-line-1",
        "==> ui-test failing step",
        "ui-test-before-failure",
    ] {
        assert!(log.contains(needle), "{needle} missing from:\n{log}");
    }
}
