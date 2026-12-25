use std::{
    env,
    io::{self, IsTerminal, Write},
};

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
