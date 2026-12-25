# A-LEX CLI installation

The installer downloads the latest published CLI binary for the current operating system and verifies it against the release SHA-256 checksums. Rust and Cargo are not required.

## Linux and macOS

Linux x86-64 and Apple Silicon macOS are supported:

```sh
curl -fsSL https://raw.githubusercontent.com/ayoolaowoilu/a-lex/main/scripts/install.sh | bash
```

The installer places `alex` in `~/.local/bin`. If that directory is not on `PATH`, add it to your shell profile:

```sh
export PATH="$HOME/.local/bin:$PATH"
```

To install somewhere else, set `ALEX_INSTALL_DIR` before running the installer.

## Windows

Open PowerShell as your normal user (administrator privileges are not required) and run:

```powershell
irm https://raw.githubusercontent.com/ayoolaowoilu/a-lex/main/scripts/install.ps1 | iex
```

The installer places `alex.exe` in `%LOCALAPPDATA%\Programs\A-LEX` and adds that directory to your user `PATH`. Open a new terminal after installation.

## Check or update

Verify the installed version:

```sh
alex --version
```

Run the same install command again to replace the binary with the latest release.

## Manual installation

1. Open the [A-LEX releases page](https://github.com/ayoolaowoilu/a-lex/releases/latest).
2. Download the matching binary:
   - Linux x86-64: `alex-linux-x86_64`
   - Windows x86-64: `alex-windows-x86_64.exe`
   - Apple Silicon macOS: `alex-macos-arm64`
3. Download `SHA256SUMS.txt` and verify the binary's SHA-256 checksum before running it.
4. Put the binary in a directory on your `PATH`. On Linux/macOS, make it executable with `chmod +x alex`.

Intel macOS and Linux ARM binaries are not currently published.

## Important: what the CLI does today

The CLI currently connects directly to MySQL; it is not a website-login client and does not connect to a hosted A-LEX URL. Keep `DATABASE_URL` private and do not expose your database publicly just to use the CLI. For a Docker Compose deployment, run CLI commands inside the server container so they can use the server's database, Android SDK, and persistent volumes.

APK builds require JDK 17, Gradle, and Android SDK platform 34/build-tools 34.0.0. The supplied server Docker image includes these tools. A standalone downloaded binary does not include the Android SDK or database access.

## Troubleshooting

- **Release asset not found:** the installer requires a published GitHub release. Publish a `v*` tag and wait for the CLI release workflow to finish.
- **`alex` is not recognized:** open a new terminal; check that `~/.local/bin` (Linux/macOS) or `%LOCALAPPDATA%\Programs\A-LEX` (Windows) is on `PATH`.
- **Download checksum fails:** do not run the binary. Retry later or download the binary and `SHA256SUMS.txt` from the same release.
- **CLI cannot connect to MySQL:** configure a private, reachable `DATABASE_URL`; for Compose, run the CLI inside its `alex` container instead of exposing MySQL publicly.
