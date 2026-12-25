# A-LEX

A-LEX turns websites you control into signed Android WebView apps. Use the embedded website dashboard to save app settings under your account, or use the `alex` command-line interface (CLI). Both workflows use the same MySQL database and Android build pipeline.

## Requirements

- Rust stable and Cargo ([install with rustup](https://rustup.rs/)).
- MySQL 8 or compatible server.
- For APK builds: JDK 17, Gradle on `PATH`, and Android SDK platform 34 with build-tools 34.0.0.
- `keytool` from the JDK. `apksigner` is used for an additional signature check when available.
- For container deployment, Docker Engine and the Docker Compose plugin. The supplied image installs the Android build tools for you.

You can run the dashboard and manage app settings without Android build tools. Android tools are only required when you build an APK.

## First-time setup

1. Create the database and tables by running [`data.sql`](./data.sql) in MySQL Workbench, or from a Bash-compatible shell:

   ```sh
   mysql -u root -p < data.sql
   ```

   The MySQL account running the script needs permission to create databases and tables. If you use a separate account for A-LEX, grant it access to the `alex` database (including permission to create tables). A-LEX also creates missing tables automatically when it starts, so running this script is optional.

2. Create or edit `.env` and set `DATABASE_URL` to your MySQL connection string. For example:

   ```dotenv
   DATABASE_URL=mysql://alex_user:your_password@localhost/alex
   ALEX_LISTEN=127.0.0.1:8080
   ALEX_PUBLIC_URL=http://127.0.0.1:8080
   ALEX_COOKIE_SECURE=false
   ALEX_IMAGE_STORAGE=mysql
   # Required only to save private GitHub tokens:
   # ALEX_GITHUB_ENCRYPTION_KEY=<64-hex-character-key>
   ```

   Keep `.env` private; do not commit database credentials or encryption keys. Set `ALEX_PUBLIC_URL` to the URL users can reach if you want generated QR codes to work outside your computer. For private repositories, generate a random 32-byte key (for example, `openssl rand -hex 32`), set it as `ALEX_GITHUB_ENCRYPTION_KEY`, and keep the same key backed up securely.

3. If you plan to build APKs, install the Android SDK packages:

   ```sh
   sdkmanager "platforms;android-34" "build-tools;34.0.0"
   ```

   Install JDK 17 and Gradle, and ensure `java`, `keytool`, and `gradle` are on `PATH`. Set `ANDROID_HOME` or `ANDROID_SDK_ROOT` to your Android SDK directory.

## Use the website

1. Start A-LEX from the repository directory:

   ```sh
   cargo run
   ```

   This is the same as `cargo run -- serve`. The dashboard uses `ALEX_LISTEN` (default `127.0.0.1:8080`).

2. Open <http://127.0.0.1:8080>, choose **Get started**, and register with your email and a password of at least 10 characters. Log in on later visits to get back to your saved apps.

3. From **My Apps**, select **New app**. Enter the app name, website URL, and an Android package ID such as `com.example.mysite`. A-LEX fetches the page title, description, favicon, and same-origin social preview image as starting artwork; use **Refresh website defaults** in the Splash tab to fetch them again.

4. Open the app’s **Verification** tab and download the generated `.txt` file. Upload it unchanged to your website root at the displayed URL, then select **Check now**. The file must be publicly reachable and contain only the verification token, with no extra whitespace or trailing newline.

5. Customize the app in its tabs:
   - **Overview**: edit its name, website URL, and package ID.
   - **Icon**: use the favicon fetched from your site headers or upload a square PNG or JPEG launcher icon.
   - **Splash**: choose an uploaded image, fetched favicon, or fetched social preview image; independently toggle the background image, centered website icon, and site title. Set the display duration and preview the result.
   - **Onboarding**: create up to five image-only, text-only, or mixed slides. Set each card’s color, corner radius, shadow, image fit/focus, and text alignment. Drag the Continue button in the live phone preview or adjust its position, width, and text size; configure its style, labels, and the canvas background. New slide defaults use the fetched site title and description.
   - **Notifications**: upload the Firebase `google-services.json` for the app’s package.
   - **Offline**: bundle a static GitHub site (public or private), upload a local ZIP containing `index.html`, or customize the offline fallback message.

   App details and supported configuration are saved in MySQL under your account. Sign in again later to continue editing or building.

6. Open **Build**, select **Build APK**, and follow the live stage tracker and build output. A-LEX packages the selected offline site into the APK. When the device loses internet, the app opens those bundled pages and returns to the live website when connectivity comes back. When the build succeeds, download the APK or QR code. Select **Rebuild** from My Apps whenever you want another build from the saved configuration.

For private GitHub repositories, create a fine-grained personal access token with read-only **Contents** access to only the required repository. A-LEX encrypts the token in MySQL using `ALEX_GITHUB_ENCRYPTION_KEY`; it is never returned to the browser. The key must remain unchanged to use the saved token. Local ZIP uploads are limited to 50 MB compressed and 100 MB unpacked; select the folder containing `index.html` if the site is nested inside the archive.

The **Product tour** link shows the GIF walkthrough. **Settings** shows the signed-in account and provides a logout action.

## Host A-LEX and build APKs

Deployment configuration lives at the repository root: [`Dockerfile`](./Dockerfile), [`compose.yaml`](./compose.yaml), [`.dockerignore`](./.dockerignore), and [`.env.example`](./.env.example). CLI release automation is in [`.github/workflows/cli-release.yml`](./.github/workflows/cli-release.yml).

1. Copy `.env.example` to `.env`. Set unique, strong `MYSQL_PASSWORD` and `MYSQL_ROOT_PASSWORD` values, and set `ALEX_PUBLIC_URL` to your HTTPS domain. If a database password contains URL-reserved characters, URL-encode it in `DATABASE_URL`.
2. Put a TLS reverse proxy in front of A-LEX and proxy to `127.0.0.1:8080`. Keep the database port private.
3. Build and start the server from the repository root:

   ```sh
   docker compose up --build -d
   ```

   Compose starts MySQL and waits for it to become healthy before starting A-LEX. A-LEX creates and updates its tables, including `app_images`, automatically. View server output with `docker compose logs -f alex`.

The container includes JDK 17, Gradle 8.9, Android SDK platform 34, build-tools 34.0.0, `keytool`, and `apksigner`—the dependencies needed by the APK pipeline. Gradle needs network access the first time it downloads Android project dependencies.

Keep the Compose volumes `alex_mysql`, `alex_uploads`, `alex_projects`, `alex_builds`, and `alex_keystores`. They preserve the database, non-image uploads (Firebase JSON and offline ZIPs), generated projects, APK/QR outputs, and Android signing keys across container updates. Back up the database and all volumes, especially `alex_keystores`; losing a signing key prevents publishing updates under the same Android identity. Uploaded and fetched app images are resized to PNG, gzip-compressed, and stored in MySQL by default (`ALEX_IMAGE_STORAGE=mysql`). Set `ALEX_IMAGE_STORAGE=filesystem` to use image files under `uploads/<app-id>/` instead. Switching storage does not migrate existing files between backends.

Before exposing a public service, replace the development signing-key policy in the source and protect the signing secret; the current build pipeline uses the development password `alex2026`. Keep `.env` private and retain the same `ALEX_GITHUB_ENCRYPTION_KEY` if users save private-repository tokens.

## Use the CLI

Install the latest CLI release:

```sh
curl -fsSL https://raw.githubusercontent.com/ayoolaowoilu/a-lex/main/scripts/install.sh | bash
```

On Windows, run this in PowerShell as your normal user:

```powershell
irm https://raw.githubusercontent.com/ayoolaowoilu/a-lex/main/scripts/install.ps1 | iex
```

See [INSTALLATION.md](./INSTALLATION.md) for manual downloads, supported platforms, and troubleshooting. Rust and Cargo are not required. New CLI binaries are published by pushing a version tag such as `v0.2.0`.

The CLI currently connects directly to MySQL; it is not a website-login client and does not connect to a hosted A-LEX URL. Do not expose your database publicly for CLI access. For the supplied Compose deployment, run admin CLI commands inside the server container so they can use its database and Android SDK:

```sh
docker compose exec alex ./target/release/alex init --url "https://example.com" --name "Example" --package com.example.site
```

For normal users, signing in to the website is the supported way to manage apps and download their APK builds.

## Verification, builds, and saved files

Each app has a generated `alex-verify-<token>.txt` ownership file. A-LEX requests that file from the app website and compares its response body to the exact token. Ownership is checked again immediately before every build. If the file is removed or changed, the app is marked unverified and the build is blocked until verification succeeds again.

Generated Android projects are written to `projects/<package>/`. Uploaded images are gzip-compressed in MySQL by default; Firebase configuration and offline-site ZIPs are stored under `uploads/`. Signed APKs and QR images are stored under `builds/`, and reusable signing keystores under `keystores/`. Back up `keystores/` securely: losing a key prevents publishing updates under the same Android identity. This initial version uses the development keystore password `alex2026`; replace the development signing-key policy and protect secrets before distributing apps publicly.

Dashboard build output is streamed live using Server-Sent Events. Firebase Android configuration is checked against the app’s package and included in the generated project. Sending push notifications from the A-LEX server is not enabled; that requires Firebase service-account credentials.

The six tutorial animations can be regenerated with `cargo run --example generate_gifs`.

## Troubleshooting

- **MySQL connection fails:** ensure the server is running, the database exists, and `DATABASE_URL` credentials are correct.
- **Registration says the email is already registered:** use **Log in instead** on the registration form. Your existing apps and saved configurations remain attached to that account.
- **Dashboard port is occupied:** set `ALEX_LISTEN=127.0.0.1:8081` in `.env` and open that address.
- **Verification fails:** check that the filename is at the website root, the URL is publicly accessible, and the response body contains only the exact token.
- **Gradle or SDK build fails:** install JDK 17, Gradle, Android platform 34, and build-tools 34.0.0; check `PATH` and `ANDROID_HOME` or `ANDROID_SDK_ROOT`.
- **GitHub site build fails:** check the repository URL, branch, and selected site folder; private repositories need a read-only token and the same `ALEX_GITHUB_ENCRYPTION_KEY` used when saving it.
- **QR code does not work on another device:** set `ALEX_PUBLIC_URL` to an address reachable from that device. `127.0.0.1` refers to the device itself, not the computer running A-LEX.
- **Production deployment:** use HTTPS behind a trusted reverse proxy, set `ALEX_COOKIE_SECURE=true`, and restrict access to generated files and keystores.
