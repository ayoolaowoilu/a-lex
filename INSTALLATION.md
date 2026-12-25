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

## Configure the CLI

Copy `.env.example` to `.env` in your working directory and set
`ALEX_SERVER_URL`, `ALEX_EMAIL`, and `ALEX_PASSWORD`. The CLI authenticates
through the hosted API; it does not require database access. Use the same
account values on each computer to access shared app configuration.

To build locally, install JDK 17, Gradle, Android SDK platform 34, and
build-tools 34.0.0 on that computer. Set `ANDROID_HOME` or
`ANDROID_SDK_ROOT`, sign in with `alex login`, and run
`alex build --app-id "<APP_ID>"`. The APK is saved in the current directory;
the generated project and signing keystore remain under `.alex/`. No APK is
uploaded to the server.

The build-input API requires an HTTPS public origin and secure session cookies.
Set `ALEX_PUBLIC_URL=https://...` and `ALEX_COOKIE_SECURE=true` in the server
environment. The HTTPS proxy must forward the matching `Host` header and set
`X-Forwarded-Proto: https`; block direct internet access to the backend port.
Private GitHub tokens are decrypted only for the authenticated owner’s local
build-input response and are not written into the local project.

## Troubleshooting

- **Release asset not found:** the installer requires a published GitHub release. Publish a `v*` tag and wait for the CLI release workflow to finish.
- **`alex` is not recognized:** open a new terminal; check that `~/.local/bin` (Linux/macOS) or `%LOCALAPPDATA%\Programs\A-LEX` (Windows) is on `PATH`.
- **Download checksum fails:** do not run the binary. Retry later or download the binary and `SHA256SUMS.txt` from the same release.
- **CLI cannot connect:** check `ALEX_SERVER_URL` and ensure the hosted API is online.
- **Build-input request is rejected:** configure the server's HTTPS public URL and secure cookie setting, then verify the website from the dashboard.
- **Local build fails:** check JDK 17, Gradle, Android SDK platform 34/build-tools 34.0.0, and the SDK environment variable.
