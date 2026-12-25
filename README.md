# A-LEX

## Install

Install the prebuilt CLI on Linux x86-64 or Apple Silicon macOS:

```sh
curl -fsSL https://raw.githubusercontent.com/ayoolaowoilu/a-lex/main/scripts/install.sh | bash
```

On Windows x86-64, run this in PowerShell:

```powershell
irm https://raw.githubusercontent.com/ayoolaowoilu/a-lex/main/scripts/install.ps1 | iex
```

The installers download the latest published release and verify its checksum. Rust and Cargo are not needed.

The release workflow builds the three CLI binaries when code is pushed to
`main`. To publish downloadable release assets for the installers, update the
version in `Cargo.toml`, create a matching `v` tag (for example `v0.1.1`), and
push that tag. GitHub Actions attaches the binaries and `SHA256SUMS.txt` to the
release.

## Use A-LEX

1. Open your A-LEX website, choose **Get started**, and create an account. Sign in to return to your saved apps later.
2. From **My Apps**, choose **New app**. Enter your app name, website URL, and Android package ID, such as `com.example.mysite`.
3. Open the **Verification** tab and download the verification file. Put it unchanged in your website’s root at the displayed URL, then select **Check now**.
4. Customize your app in its tabs:
   - **Overview**: edit the app name, website URL, or package ID.
   - **Icon**: use your website favicon or upload a square PNG or JPEG.
   - **Splash**: see [Customize the splash screen](#customize-the-splash-screen).
   - **Onboarding**: create up to five welcome slides and [customize the Continue button](#customize-the-continue-button).
   - **Notifications**: add the Firebase configuration file for your app if you use Firebase.
   - **Offline**: choose a GitHub site, upload a ZIP containing `index.html`, or edit the offline message.
5. Open **Build** for the local CLI command. Each laptop generates and keeps its own APK and signing keystore.

App settings are shared through your A-LEX account. Images are stored on the server's persistent upload volume by default, not in MySQL. APKs, generated projects, and signing keystores remain on the laptop that builds them; they are not uploaded or shared between devices.

## Customize the splash screen

1. Open your app and select **Splash**.
2. Select **Refresh website defaults** to fetch the website title, favicon, and social preview image. Choose one of the fetched images from **Background image**, or choose **Upload a splash image** and select a PNG, JPG, or WebP file (up to 10 MB).
3. Turn **Show background image** on or off. You can also independently enable **Overlay fetched website icon** and **Show website title**.
4. Adjust **Time on screen**, check the live preview, and select **Save splash screen**.

You can use a solid-color splash by turning off the background image. The splash settings are saved with the app and applied to its next build.

## Customize the Continue button

1. Open your app and select **Onboarding**.
2. In the **Continue button** settings, choose **Primary color**, **Secondary color**, or **Custom color** from **Button color**. For a custom color, choose the color shown under **Custom button color**.
3. Choose **Button text color** for solid buttons. **Outline** and **Text only** styles use the selected button color for their text and outline.
4. Adjust the button style, corner radius, width, text size, labels, or position. Review the phone preview and save your onboarding changes.

The button settings apply to the onboarding slides, not the splash screen.

## Use the CLI

The CLI reads the non-secret API URL from `~/.alex/server.txt`. Put the API's
HTTPS origin on its only non-empty line. On Windows, create
`%USERPROFILE%\.alex\server.txt`; for example, in PowerShell:

```powershell
New-Item -ItemType Directory -Force "$HOME\.alex"
Set-Content "$HOME\.alex\server.txt" "https://your-api.example.com"
```

On Linux or macOS, run `mkdir -p ~/.alex` and
`printf '%s\n' 'https://your-api.example.com' > ~/.alex/server.txt`. No CLI
`.env` file is needed. Register or sign in interactively: the CLI masks your
password while typing and never saves it. A session token is saved locally so
you do not need to enter your password for every command. Use `alex logout` to
clear the saved session.

Registering creates an account and signs in. For an existing account, use
`alex login`; then use the CLI normally:

```text
alex register
alex apps
```

Open the A-LEX dashboard from the terminal with `alex --web`. It uses the URL
in `~/.alex/server.txt` and opens your browser without printing the address.

Create and verify an app:

```sh
alex init --url "https://example.com" --name "Example" --package com.example.site
alex verify --app-id "<APP_ID>"
```

`init` saves the website-ownership verification file in the current directory.
Publish it unchanged at the root of the website before running `verify`.
Configuration and asset uploads are also available through `alex configure`,
`alex icon`, `alex upload-media`, `alex upload-offline-site`, and
`alex upload-firebase`; use `alex --help` for their arguments.

## Local APK builds

No separate Java, Gradle, or Android SDK setup is needed. The first
`alex build` checks for compatible tools and reuses them if present. Otherwise
it downloads JDK 17, Gradle 8.9, Android SDK platform 34, and build-tools
34.0.0 into `~/.alex/toolchains/` (on Windows, under your user profile).
These tools are reused by later builds.

When Android SDK setup is needed, the SDK manager displays Google's license
terms for you to review and accept. This first setup requires an interactive
terminal, an internet connection, and substantial free disk space. The APK is
saved in the current directory; generated projects and signing keystores and
their password files are kept in `.alex/` under that directory. Back up
`.alex/keystores/` securely if you need to preserve the same app signing
identity.

The build-input API is HTTPS-only, authenticates the app owner, and sends any
decrypted private GitHub token only in the authenticated build-input response.
The CLI does not save that token in the generated project.

## Backend deployment

The backend package and deployment files are in `a-lex-server/`. To start it
locally from the repository root with Docker Compose, copy
`a-lex-server/.env.example` to the repository-root `.env`, replace its
placeholders, then run:

```sh
cp a-lex-server/.env.example .env
docker compose -f a-lex-server/compose.yaml up -d --build
```

The server image does not include Gradle, an Android SDK, or APK volumes. It
still needs an online API and durable database for shared accounts and app
configuration; uploaded images, offline ZIPs, and Firebase files use the
persistent `alex_uploads` volume by default. GitHub releases distribute
CLI binaries but do not host the API or its data. Deploy the API behind HTTPS,
set `ALEX_PUBLIC_URL` to its public HTTPS origin, and keep
`ALEX_COOKIE_SECURE=true`. The HTTPS reverse proxy must forward the matching
`Host` header and set `X-Forwarded-Proto: https`; do not expose the backend
port directly to the internet. Older Docker deployments may retain an unused
`alex_builds` volume; back it up and remove it manually if its historic APKs
are no longer needed.

`ALEX_IMAGE_STORAGE=filesystem` keeps image files out of MySQL. Set it to
`mysql` only if you specifically want images compressed into the database.
This server-side option does not provide browser IndexedDB storage. Existing
image blobs already in MySQL are not automatically migrated or deleted when
you change the setting.

The CLI does not need a `.env` file. The backend still needs database
credentials and security settings; provide them through the hosting platform's
environment settings when deploying. `a-lex-server/.env.example` is a template
for local Docker Compose use, not a place to commit secrets.
