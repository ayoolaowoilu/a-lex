use std::process::Command;

#[test]
fn cli_help_lists_the_documented_commands() {
    let output = Command::new(env!("CARGO_BIN_EXE_alex"))
        .arg("--help")
        .output()
        .expect("alex --help should run");

    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).expect("CLI help should be valid UTF-8");
    for command in ["serve", "init", "verify", "build", "icon"] {
        assert!(
            help.contains(command),
            "CLI help should list the {command} command"
        );
    }
}
