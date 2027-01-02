use super::*;

#[derive(Parser)]
#[command(
    name = "alex",
    version,
    about = "Turn websites into native Android and iOS apps"
)]
pub(super) struct Cli {
    #[command(subcommand)]
    pub(super) command: Option<CommandLine>,
    #[arg(long, help = "Run the dashboard locally and open it in your browser")]
    pub(super) web: bool,
}

#[derive(Subcommand)]
pub(super) enum CommandLine {
    Register,
    Login,
    Logout,
    Docs,
    Apps,
    Init {
        #[arg(long)]
        url: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        package: String,
    },
    Verify {
        #[arg(long)]
        app_id: String,
    },
    Build {
        #[arg(long)]
        app_id: String,
        #[arg(long, help = "Save the APK or IPA to this path")]
        output: Option<PathBuf>,
        #[arg(long, value_enum, default_value_t = BuildPlatform::Android)]
        platform: BuildPlatform,
        #[arg(long, help = "Generate the iOS Xcode project without building an IPA")]
        project_only: bool,
        #[arg(
            long,
            visible_alias = "view",
            help = "Install and open the APK on an Android emulator if available"
        )]
        emulator: bool,
    },
    Icon {
        #[arg(long)]
        app_id: String,
        #[arg(long)]
        src: PathBuf,
    },
    Configure {
        #[arg(long)]
        app_id: String,
        #[arg(long)]
        file: PathBuf,
    },
    UploadMedia {
        #[arg(long)]
        app_id: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        src: PathBuf,
    },
    UploadOfflineSite {
        #[arg(long)]
        app_id: String,
        #[arg(long)]
        src: PathBuf,
    },
    UploadFirebase {
        #[arg(long)]
        app_id: String,
        #[arg(long)]
        src: PathBuf,
    },
}

impl CommandLine {
    pub(super) fn name(&self) -> &'static str {
        match self {
            Self::Register => "register",
            Self::Login => "login",
            Self::Logout => "logout",
            Self::Docs => "docs",
            Self::Apps => "apps",
            Self::Init { .. } => "init",
            Self::Verify { .. } => "verify",
            Self::Build { .. } => "build",
            Self::Icon { .. } => "icon",
            Self::Configure { .. } => "configure",
            Self::UploadMedia { .. } => "upload-media",
            Self::UploadOfflineSite { .. } => "upload-offline-site",
            Self::UploadFirebase { .. } => "upload-firebase",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub(super) enum BuildPlatform {
    #[default]
    Android,
    Ios,
}

pub(super) fn print_cli_banner() {
    let color = std::io::stdout().is_terminal() && env::var_os("NO_COLOR").is_none();
    println!();
    for row in alex_logo_grid() {
        for cell in row {
            match (cell, color) {
                (2, true) => print!("\x1b[38;2;139;130;255m██\x1b[0m"),
                (1, true) => print!("\x1b[38;2;47;39;139m░░\x1b[0m"),
                (2, false) => print!("##"),
                (1, false) => print!("::"),
                (_, _) => print!("  "),
            }
        }
        println!();
    }
    if color {
        println!("\x1b[1;38;2;91;77;255m  A-LEX  ANDROID APP BUILDER\x1b[0m");
        println!("\x1b[38;2;119;119;139m  Save your build. Ship with confidence.\x1b[0m");
    } else {
        println!("  A-LEX  ANDROID APP BUILDER");
        println!("  Save your build. Ship with confidence.");
    }
    println!();
}

pub(super) fn alex_logo_grid() -> Vec<Vec<u8>> {
    const LETTERS: [[&str; 5]; 5] = [
        ["  #  ", " # # ", "#####", "#   #", "#   #"],
        ["     ", "     ", "#####", "     ", "     "],
        ["#    ", "#    ", "#    ", "#    ", "#####"],
        ["#####", "#    ", "#### ", "#    ", "#####"],
        ["#   #", " # # ", "  #  ", " # # ", "#   #"],
    ];
    let gap = 2;
    let width = LETTERS.len() * 5 + (LETTERS.len() - 1) * gap + 2;
    let mut grid = vec![vec![0; width]; 7];

    for (letter_index, letter) in LETTERS.iter().enumerate() {
        let offset = letter_index * (5 + gap);
        for (y, line) in letter.iter().enumerate() {
            for (x, pixel) in line.bytes().enumerate() {
                if pixel == b'#' {
                    for depth in 1..=2 {
                        grid[y + depth][offset + x + depth] = 1;
                    }
                }
            }
        }
    }

    for (letter_index, letter) in LETTERS.iter().enumerate() {
        let offset = letter_index * (5 + gap);
        for (y, line) in letter.iter().enumerate() {
            for (x, pixel) in line.bytes().enumerate() {
                if pixel == b'#' {
                    grid[y][offset + x] = 2;
                }
            }
        }
    }
    grid
}
