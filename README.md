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

App settings are shared through your A-LEX account. Uploaded splash and onboarding images are compressed and stored in the server’s MySQL database by default. APKs, generated projects, and signing keystores remain on the laptop that builds them; they are not uploaded or shared between devices.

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

The CLI works from a local terminal and connects to the hosted A-LEX API. On
each computer, copy `.env.example` to `.env` and set the same account and
server URL:

```sh
cp .env.example .env
```

On Windows, copy the file with `Copy-Item .env.example .env` and edit `.env`.
Keep this file private; it contains your account password.

Register an account once, then sign in and list the apps shared by that account:

```sh
alex register
alex login
alex apps
```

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

Install these tools on every computer that will build APKs:

- JDK 17
- Gradle (the CLI uses it to generate the Gradle 8.9 wrapper)
- Android SDK platform 34 and build-tools 34.0.0

Set `ANDROID_HOME` or `ANDROID_SDK_ROOT` to the SDK directory. With the CLI
configured as above, run `alex login`, then `alex build --app-id "<APP_ID>"`.
The APK is saved in the current directory; generated projects and signing
keystores and their password files are kept in `.alex/` under that directory.
Back up `.alex/keystores/` securely if you need to preserve the same app
signing identity.

The build-input API is HTTPS-only, authenticates the app owner, and sends any
decrypted private GitHub token only in the authenticated build-input response.
The CLI does not save that token in the generated project.

## Backend deployment

The backend package and deployment files are in `a-lex-server/`. To start it
from the repository root, copy `a-lex-server/.env.example` to `.env`, configure
the database passwords and public URL, then run:

```sh
docker compose -f a-lex-server/compose.yaml up -d --build
```

The server image does not include Gradle, an Android SDK, or APK volumes. It
still needs an online API and durable database for shared accounts and app
configuration; uploaded offline ZIPs and Firebase files use persistent
filesystem storage, and images use MySQL by default. GitHub releases distribute
CLI binaries but do not host the API or its data. Deploy the API behind HTTPS,
set `ALEX_PUBLIC_URL` to its public HTTPS origin, and keep
`ALEX_COOKIE_SECURE=true`. The HTTPS reverse proxy must forward the matching
`Host` header and set `X-Forwarded-Proto: https`; do not expose the backend
port directly to the internet. Older Docker deployments may retain an unused
`alex_builds` volume; back it up and remove it manually if its historic APKs
are no longer needed.

`ALEX_IMAGE_STORAGE=mysql` is the default and stores compressed images in
MySQL. Set it to `filesystem` only when the server has a durable upload volume;
this option is server-side and does not provide browser IndexedDB storage.
