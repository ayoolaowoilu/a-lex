use std::process::Command;

#[test]
fn cli_help_lists_the_documented_commands() {
    let output = Command::new(env!("CARGO_BIN_EXE_alex"))
        .arg("--help")
        .output()
        .expect("alex --help should run");

    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).expect("CLI help should be valid UTF-8");
    for command in [
        "register",
        "login",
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
        .env_remove("ALEX_SERVER_URL")
        .env_remove("ALEX_EMAIL")
        .env_remove("ALEX_PASSWORD")
        .output()
        .expect("alex build should run");

    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).expect("CLI error should be valid UTF-8");
    assert!(error.contains("--app-id"));
}
