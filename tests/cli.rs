use std::process::Command;

#[test]
fn cli_help_lists_the_documented_commands() {
    let output = Command::new(env!("CARGO_BIN_EXE_alex"))
        .arg("--help")
        .output()
        .expect("alex --help should run");

    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).expect("CLI help should be valid UTF-8");
    assert!(help.contains("--web"));
    for command in [
        "register",
        "login",
        "logout",
        "docs",
        "apps",
        "init",
        "verify",
        "build",
        "icon",
        "configure",
        "upload-media",
        "upload-offline-site",
        "upload-firebase",
    ] {
        assert!(
            help.contains(command),
            "CLI help should list the {command} command"
        );
    }
    assert!(!help.contains("serve"));
    assert!(!help.contains("download"));
}

#[test]
fn build_requires_an_app_id() {
    let output = Command::new(env!("CARGO_BIN_EXE_alex"))
        .arg("build")
        .output()
        .expect("alex build should run");

    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).expect("CLI error should be valid UTF-8");
    assert!(error.contains("--app-id"));
}

#[test]
fn build_help_exposes_android_and_ios_target_options() {
    let output = Command::new(env!("CARGO_BIN_EXE_alex"))
        .args(["build", "--help"])
        .output()
        .expect("alex build --help should run");

    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).expect("CLI help should be valid UTF-8");
    assert!(help.contains("--platform"));
    assert!(help.contains("android"));
    assert!(help.contains("ios"));
    assert!(help.contains("--project-only"));
    assert!(help.contains("--emulator"));
    assert!(help.contains("--view"));
}

#[test]
fn root_version_prints_the_cli_banner() {
    let output = Command::new(env!("CARGO_BIN_EXE_alex"))
        .arg("--version")
        .output()
        .expect("alex --version should run");

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("CLI output should be valid UTF-8");
    assert!(stdout.contains("A-LEX"));
    assert!(stdout.contains(env!("CARGO_PKG_VERSION")));
}
