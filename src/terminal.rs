use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
    process::ExitStatus,
    sync::{Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, anyhow};
use tokio::{io::AsyncRead, process::Command};

static CLI_LOG: OnceLock<Mutex<Option<File>>> = OnceLock::new();

pub(crate) fn begin_session(action: &str) -> Option<PathBuf> {
    let result = (|| -> anyhow::Result<(PathBuf, File)> {
        let directory = env::current_dir()?.join(".alex").join("logs");
        fs::create_dir_all(&directory)?;
        let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_micros();
        let path = directory.join(format!("cli-{time}-{}.log", std::process::id()));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        Ok((path, file))
    })();
    match result {
        Ok((path, file)) => {
            let _ = CLI_LOG.set(Mutex::new(Some(file)));
            record_event(&format!("Starting command: alex {action}"));
            eprintln!("CLI event log: {}", path.display());
            Some(path)
        }
        Err(error) => {
            eprintln!("Could not create the CLI event log: {error}");
            None
        }
    }
}

pub(crate) fn record_event(message: &str) {
    if let Some(log) = CLI_LOG.get()
        && let Ok(mut log) = log.lock()
        && let Some(file) = log.as_mut()
    {
        let _ = writeln!(file, "[{}] {message}", timestamp());
        let _ = file.flush();
    }
}

pub(crate) fn info(message: impl AsRef<str>) {
    let message = message.as_ref();
    println!("{message}");
    record_event(message);
}

pub(crate) fn warning(message: impl AsRef<str>) {
    let message = message.as_ref();
    eprintln!("{message}");
    record_event(&format!("Warning: {message}"));
}

pub(crate) fn artifact_saved(kind: &str, path: &Path) {
    let color = io::stdout().is_terminal() && env::var_os("NO_COLOR").is_none();
    if color {
        print!("{}", artifact_output(kind, path, true));
    } else {
        println!("{}", artifact_output(kind, path, false));
    }
    record_event(&artifact_output(kind, path, false));
}

pub(crate) async fn run_logged_command(
    mut command: Command,
    label: &str,
) -> anyhow::Result<ExitStatus> {
    command.stdout(std::process::Stdio::piped());
    command.stderr(std::process::Stdio::piped());
    record_event(&format!("Running subprocess: {label}"));
    let mut child = command
        .spawn()
        .with_context(|| format!("could not start {label}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("could not capture {label} standard output"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| anyhow!("could not capture {label} standard error"))?;
    let stdout_task = tokio::spawn(stream_output(stdout, label.to_owned(), false));
    let stderr_task = tokio::spawn(stream_output(stderr, label.to_owned(), true));
    let status = child
        .wait()
        .await
        .with_context(|| format!("{label} failed to finish"))?;
    stdout_task
        .await
        .context("standard-output logging task failed")??;
    stderr_task
        .await
        .context("standard-error logging task failed")??;
    record_event(&format!("Subprocess finished: {label} ({status})"));
    Ok(status)
}

async fn stream_output<R>(mut reader: R, label: String, is_stderr: bool) -> anyhow::Result<()>
where
    R: AsyncRead + Unpin,
{
    let mut buffer = [0u8; 4096];
    loop {
        let size = tokio::io::AsyncReadExt::read(&mut reader, &mut buffer).await?;
        if size == 0 {
            return Ok(());
        }
        if is_stderr {
            write_terminal(io::stderr(), &buffer[..size])?;
        } else {
            write_terminal(io::stdout(), &buffer[..size])?;
        }
        log_output(&label, is_stderr, &buffer[..size]);
    }
}

fn write_terminal(mut output: impl Write, bytes: &[u8]) -> anyhow::Result<()> {
    output.write_all(bytes)?;
    output.flush()?;
    Ok(())
}

fn log_output(label: &str, is_stderr: bool, bytes: &[u8]) {
    if let Some(log) = CLI_LOG.get()
        && let Ok(mut log) = log.lock()
        && let Some(file) = log.as_mut()
    {
        let channel = if is_stderr { "stderr" } else { "stdout" };
        let _ = write!(file, "[{}] [{channel} {label}] ", timestamp());
        let _ = file.write_all(bytes);
        if !bytes.ends_with(b"\n") {
            let _ = writeln!(file);
        }
        let _ = file.flush();
    }
}

fn timestamp() -> String {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(time) => format!("{}.{:03}Z", time.as_secs(), time.subsec_millis()),
        Err(_) => "time-unavailable".to_owned(),
    }
}

pub(crate) struct DownloadProgress {
    total: Option<u64>,
    downloaded: u64,
    last_percent: u64,
    next_report: u64,
    interactive: bool,
    color: bool,
}

impl DownloadProgress {
    pub(crate) fn new(total: Option<u64>) -> Self {
        let interactive = io::stderr().is_terminal();
        Self {
            total,
            downloaded: 0,
            last_percent: u64::MAX,
            next_report: 128 * 1024 * 1024,
            interactive,
            color: interactive && env::var_os("NO_COLOR").is_none(),
        }
    }

    pub(crate) fn update(&mut self, bytes: usize) {
        self.downloaded = self.downloaded.saturating_add(bytes as u64);
        if self.interactive {
            let percent = self.total.filter(|total| *total > 0).map(|total| {
                self.downloaded
                    .saturating_mul(100)
                    .checked_div(total)
                    .unwrap_or(0)
                    .min(100)
            });
            if percent.is_some_and(|value| value == self.last_percent) {
                return;
            }
            if let Some(value) = percent {
                self.last_percent = value;
            }
            let label = match self.total {
                Some(total) if total > 0 => {
                    format!("{} / {}", format_size(self.downloaded), format_size(total))
                }
                _ => format!("{} downloaded", format_size(self.downloaded)),
            };
            let bar = match percent {
                Some(value) => {
                    let filled = (value * 28 / 100) as usize;
                    format!("[{}{}]", "█".repeat(filled), "░".repeat(28 - filled))
                }
                None => "[••••••••••••••••••••••••••••]".to_owned(),
            };
            let progress = match percent {
                Some(value) => format!("{bar} {value:>3}%  {label}"),
                None => format!("{bar}  {label}"),
            };
            if self.color {
                let _ = write!(io::stderr(), "\r\x1b[38;2;139;130;255m{progress}\x1b[0m");
            } else {
                let _ = write!(io::stderr(), "\r{progress}");
            }
            let _ = io::stderr().flush();
        } else if self.downloaded >= self.next_report {
            eprintln!("Downloaded {}.", format_size(self.downloaded));
            self.next_report = self.downloaded.saturating_add(128 * 1024 * 1024);
        }
    }

    pub(crate) fn finish(&self) {
        if self.interactive {
            eprintln!();
        }
        eprintln!("Download complete.");
        record_event(&format!(
            "Download complete ({})",
            format_size(self.downloaded)
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artifact_output_highlights_path_only_when_color_is_enabled() {
        let output = artifact_output("APK", Path::new("build/app.apk"), true);
        assert!(output.contains("\u{1b}[1;36mbuild/app.apk\u{1b}[0m"));

        let output = artifact_output("APK", Path::new("build/app.apk"), false);
        assert_eq!(output, "APK saved locally to build/app.apk.");
        assert!(!output.contains('\u{1b}'));
    }
}

fn artifact_output(kind: &str, path: &Path, color: bool) -> String {
    let path = path
        .display()
        .to_string()
        .chars()
        .map(|character| {
            if character.is_control() {
                '?'
            } else {
                character
            }
        })
        .collect::<String>();
    if color {
        format!("\n\x1b[1;32m✓ {kind} ready\x1b[0m\n  \x1b[1;36m{path}\x1b[0m\n")
    } else {
        format!("{kind} saved locally to {path}.")
    }
}

fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} {}", bytes, UNITS[unit])
    } else {
        format!("{size:.1} {}", UNITS[unit])
    }
}
