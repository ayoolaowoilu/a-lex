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

The CLI release is preconfigured with the API origin from the project-root
`server.txt`; users do not need a URL file or CLI `.env`. The project
maintainer must replace the placeholder with the public HTTPS origin before
building and publishing releases. The URL is embedded in the binary, so
changing servers requires a new CLI release.

Run `alex register` to create an account or `alex login` to sign in. The CLI
prompts for your email and masks your password; it saves a session token
locally, not the password. Run `alex logout` to clear the session. The CLI
does not need direct database access. Run `alex --web` to serve the dashboard
locally on a loopback-only address and open it in your browser. The dashboard
uses the configured shared HTTPS API for account and app data; the server does
not host the dashboard. Keep the CLI running while using it and press Ctrl+C
to stop the local server.

No manual Java, Gradle, or Android SDK setup is needed. On the first
`alex build`, A-LEX reuses compatible tools if available or downloads JDK 17,
Gradle 8.9, Android SDK platform 34, and build-tools 34.0.0 under the user's
home directory. The SDK manager displays Google's license terms for explicit
acceptance. This first setup needs an interactive terminal, internet access,
and substantial free disk space; later builds reuse the installed tools. The
CLI displays download progress for build inputs and toolchain archives. On
Windows, allow network access if your firewall prompts; the CLI does not change
PowerShell execution policy or firewall settings.

Sign in with `alex login`, then run `alex build --app-id "<APP_ID>"`. The APK
is saved in the current directory; the generated project and signing keystore
remain under `.alex/`. No APK is uploaded to the server.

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
- **CLI cannot connect:** ensure the configured API is online. The release URL is embedded from the repository-root `server.txt`; changing it requires a rebuilt release.
- **Build-input request is rejected:** configure the server's HTTPS public URL and secure cookie setting, then verify the website from the dashboard.
- **Toolchain setup fails:** check that the first build is running in an interactive terminal, you have internet access and free disk space, and you accepted the Android SDK license prompts. A-LEX keeps its managed tools under `~/.alex/toolchains/` (under your user profile on Windows).
