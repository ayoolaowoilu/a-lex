use anyhow::{Context, anyhow};
use std::{
    path::{Path, PathBuf},
    process::{Output, Stdio},
    time::Duration,
};
use tokio::{
    process::Command,
    time::{Instant, sleep, timeout},
};

use crate::toolchain::Toolchain;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(15);
const BOOT_TIMEOUT: Duration = Duration::from_secs(180);

pub(super) enum EmulatorResult {
    Launched(String),
    Unavailable,
}

pub(super) async fn install_and_launch(
    toolchain: &Toolchain,
    apk: &Path,
    package: &str,
) -> anyhow::Result<EmulatorResult> {
    let adb = sdk_executable(&toolchain.sdk_root, "platform-tools", "adb");
    let emulator = sdk_executable(&toolchain.sdk_root, "emulator", "emulator");
    if !adb.is_file() {
        return Ok(EmulatorResult::Unavailable);
    }

    let devices = run_output(toolchain, &adb, &["devices", "-l"], "adb devices").await?;
    ensure_success(&devices, "adb devices")?;
    let (online, pending) = parse_emulator_devices(&String::from_utf8_lossy(&devices.stdout));
    let serial = if let Some(serial) = online {
        wait_for_emulator(toolchain, &adb, Some(serial)).await?
    } else if let Some(serial) = pending {
        wait_for_emulator(toolchain, &adb, Some(serial)).await?
    } else {
        if !emulator.is_file() {
            return Ok(EmulatorResult::Unavailable);
        }
        let output = run_output(
            toolchain,
            &emulator,
            &["-list-avds"],
            "list Android virtual devices",
        )
        .await?;
        ensure_success(&output, "list Android virtual devices")?;
        let avd = String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::trim)
            .find(|name| !name.is_empty())
            .map(str::to_owned);
        let Some(avd) = avd else {
            return Ok(EmulatorResult::Unavailable);
        };
        start_emulator(toolchain, &emulator, &avd)?;
        wait_for_emulator(toolchain, &adb, None).await?
    };

    let apk = apk
        .to_str()
        .ok_or_else(|| anyhow!("APK output path is not valid Unicode"))?;
    let install = run_output(
        toolchain,
        &adb,
        &["-s", &serial, "install", "-r", apk],
        "install APK on Android emulator",
    )
    .await?;
    ensure_success(&install, "install APK on Android emulator")?;

    let activity = format!("{package}/.SplashActivity");
    let launch = run_output(
        toolchain,
        &adb,
        &["-s", &serial, "shell", "am", "start", "-n", &activity],
        "open app on Android emulator",
    )
    .await?;
    ensure_success(&launch, "open app on Android emulator")?;
    Ok(EmulatorResult::Launched(serial))
}

fn parse_emulator_devices(output: &str) -> (Option<String>, Option<String>) {
    let mut pending = None;
    for line in output.lines().skip(1) {
        let mut fields = line.split_whitespace();
        let Some(serial) = fields
            .next()
            .filter(|serial| serial.starts_with("emulator-"))
        else {
            continue;
        };
        let Some(state) = fields.next() else {
            continue;
        };
        if state == "device" {
            return (Some(serial.to_owned()), pending);
        }
        if pending.is_none() {
            pending = Some(serial.to_owned());
        }
    }
    (None, pending)
}

async fn wait_for_emulator(
    toolchain: &Toolchain,
    adb: &Path,
    known_serial: Option<String>,
) -> anyhow::Result<String> {
    let deadline = Instant::now() + BOOT_TIMEOUT;
    let mut last_problem = "the emulator has not completed startup".to_owned();
    while Instant::now() < deadline {
        match run_output(toolchain, adb, &["devices", "-l"], "check Android emulator").await {
            Ok(output) if output.status.success() => {
                let (online, pending) =
                    parse_emulator_devices(&String::from_utf8_lossy(&output.stdout));
                let serial = known_serial
                    .as_ref()
                    .filter(|serial| online.as_ref() == Some(serial))
                    .cloned()
                    .or(online);
                if let Some(serial) = serial {
                    match run_output(
                        toolchain,
                        adb,
                        &["-s", &serial, "shell", "getprop", "sys.boot_completed"],
                        "check Android emulator startup",
                    )
                    .await
                    {
                        Ok(boot)
                            if boot.status.success()
                                && String::from_utf8_lossy(&boot.stdout).trim() == "1" =>
                        {
                            return Ok(serial);
                        }
                        Ok(boot) => {
                            last_problem = command_problem(&boot);
                        }
                        Err(error) => last_problem = format!("{error:#}"),
                    }
                } else if pending.is_some() {
                    last_problem = "Android emulator is still connecting to adb".to_owned();
                } else {
                    last_problem = "Android emulator is not visible to adb".to_owned();
                }
            }
            Ok(output) => last_problem = command_problem(&output),
            Err(error) => last_problem = format!("{error:#}"),
        }
        sleep(Duration::from_secs(2)).await;
    }
    anyhow::bail!("timed out waiting for Android emulator to boot: {last_problem}")
}

fn start_emulator(toolchain: &Toolchain, emulator: &Path, avd: &str) -> anyhow::Result<()> {
    let mut command = Command::new(emulator);
    toolchain.configure_command(&mut command)?;
    command
        .args(["-avd", avd, "-no-boot-anim"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(false);
    command
        .spawn()
        .with_context(|| format!("could not start Android virtual device {avd}"))?;
    Ok(())
}

async fn run_output(
    toolchain: &Toolchain,
    executable: &Path,
    arguments: &[&str],
    label: &str,
) -> anyhow::Result<Output> {
    let mut command = Command::new(executable);
    toolchain.configure_command(&mut command)?;
    command.args(arguments);
    timeout(COMMAND_TIMEOUT, command.output())
        .await
        .map_err(|_| anyhow!("{label} timed out"))?
        .with_context(|| format!("could not {label}"))
}

fn ensure_success(output: &Output, label: &str) -> anyhow::Result<()> {
    if output.status.success() {
        return Ok(());
    }
    anyhow::bail!("{label} failed: {}", command_problem(output))
}

fn command_problem(output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if stderr.is_empty() {
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    } else {
        stderr
    }
}

fn sdk_executable(sdk_root: &Path, directory: &str, name: &str) -> PathBuf {
    let executable = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    };
    sdk_root.join(directory).join(executable)
}

#[cfg(test)]
mod tests {
    use super::parse_emulator_devices;

    #[test]
    fn adb_device_list_selects_emulators_but_not_phones() {
        let (online, pending) = parse_emulator_devices(
            "List of devices attached\nphone-123 device product:test\nemulator-5554 device product:pixel\n",
        );
        assert_eq!(online.as_deref(), Some("emulator-5554"));
        assert_eq!(pending, None);

        let (online, pending) =
            parse_emulator_devices("List of devices attached\nemulator-5554 offline\n");
        assert_eq!(online, None);
        assert_eq!(pending.as_deref(), Some("emulator-5554"));
    }
}
