# A-LEX

A-LEX is a Rust CLI and embedded web dashboard for preparing, signing, and distributing Android WebView apps for websites you control.

## Requirements

- Rust (stable) and Cargo: install using [rustup](https://rustup.rs/).
- MySQL 8 or compatible server.
- Android build environment for APK builds: JDK 17, Android SDK platform 34, build-tools 34.0.0, and Gradle on `PATH`.
- `keytool` from the JDK. Optional `apksigner` is used for an additional signature check when Android SDK paths are configured.

## Setup

1. Create a database and a MySQL user with access to it:

   ```sql
   CREATE DATABASE alex CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
   ```

2. Copy `.env.example` to `.env` and set `DATABASE_URL` for your MySQL server.
3. Install Android SDK packages if you will build APKs:

   ```sh
   sdkmanager "platforms;android-34" "build-tools;34.0.0"
   ```

4. Start the dashboard:

   ```sh
   cargo run
   # or: cargo run -- serve
   ```

   The dashboard listens at <http://127.0.0.1:8080>. Set `ALEX_LISTEN` to change the bind address and `ALEX_PUBLIC_URL` to configure the absolute URL encoded in download QR codes.

## CLI

```text
alex serve
alex init --url https://example.com --name "Example" --package com.example.site
alex verify --app-id <id>
alex build --app-id <id>
alex icon --app-id <id> --src logo.png
```

CLI-created apps belong to a local automation account (`alex-cli@localhost` by default). Set `ALEX_CLI_EMAIL` to choose another account. Register a dashboard account before using the web interface to create user-owned apps.

## Ownership verification

When an app is created, A-LEX generates a random token and stores the token and filename in MySQL. Put a plain-text file named `alex-verify-<token>.txt` at the root of the app's website, with the exact token as its contents. Use the Verification tab to copy the values and check the URL. The server re-checks ownership before every build; a missing file or mismatched content blocks the build and marks ownership unverified.

## Android builds and signing

Builds generate the Android project in `projects/<package>/`, keep one signing keystore in `keystores/`, and save successful APK and QR assets in `builds/`. The keystore is reused across builds. Back up `keystores/` securely: losing a signing key prevents publishing updates under the same Android identity. This initial release uses a development keystore password (`alex2026`); configure production key management and secrets before distributing apps publicly.

Build output is streamed to the dashboard with Server-Sent Events. APK generation needs working JDK, Gradle, and Android SDK installations. If any command is missing, its output is available in the server logs and the build is marked failed.

## Troubleshooting

- **MySQL connection fails:** check that MySQL is running, the database exists, and `DATABASE_URL` credentials are correct.
- **Dashboard port is occupied:** set `ALEX_LISTEN=127.0.0.1:8081` (or another available address).
- **Ownership check fails:** confirm the filename is at the website root, the response is public plain text, and the response body contains the token exactly.
- **Gradle / SDK build fails:** install JDK 17, Gradle, `platforms;android-34`, and `build-tools;34.0.0`; confirm `ANDROID_HOME` or `ANDROID_SDK_ROOT` is configured.
- **Production deployment:** terminate TLS at a trusted reverse proxy, set `ALEX_COOKIE_SECURE=true`, restrict access to generated files and keystores, and replace the development signing-key policy before distributing apps publicly.
