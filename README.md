# A-LEX

<p align="center">
  <img src="site/static/logo.svg" alt="A-LEX logo" width="240">
</p>

<p align="center">
  <a href="https://github.com/ayoolaowoilu/a-lex/stargazers"><img alt="GitHub stars" src="https://img.shields.io/github/stars/ayoolaowoilu/a-lex?style=for-the-badge"></a>
  <a href="https://github.com/ayoolaowoilu/a-lex/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/ayoolaowoilu/a-lex?style=for-the-badge"></a>
  <a href="./LICENSE"><img alt="Apache-2.0 license" src="https://img.shields.io/github/license/ayoolaowoilu/a-lex?style=for-the-badge"></a>
  <a href="https://github.com/ayoolaowoilu/a-lex/actions/workflows/cli-release.yml"><img alt="CLI build workflow" src="https://img.shields.io/github/actions/workflow/status/ayoolaowoilu/a-lex/cli-release.yml?branch=main&style=for-the-badge"></a>
</p>


A-LEX builds customizable Android apps from existing websites and can generate
a basic iOS website-wrapper app. Use the CLI to open a dashboard served locally
on your computer, manage shared app details, icons, splash screens, onboarding,
notifications, and offline behavior, then build a signed APK locally or
generate an Xcode project and signed IPA on a Mac. The shared server provides
the API only; app builds and signing keys stay on your computer.

##  Install

Install the prebuilt CLI on Linux x86-64 or Apple Silicon macOS:

```sh
curl -fsSL https://raw.githubusercontent.com/ayoolaowoilu/a-lex/main/scripts/install.sh | bash
```

On Windows x86-64, run this in PowerShell:

```powershell
irm https://raw.githubusercontent.com/ayoolaowoilu/a-lex/main/scripts/install.ps1 | iex
```

The installers download the latest published release and verify its checksum. Rust and Cargo are not needed.

Installed release builds quietly check GitHub for a newer CLI no more often than
once every three days. A successful check with no newer release also waits
three days; network failures are ignored and retried after six hours. Updates
are checksum-verified and installed in the background so the current command
can finish normally. Set `ALEX_NO_UPDATE=1` to disable checks; debug builds do
not self-update.

| Platform | Supported architecture | Installer |
| --- | --- | --- |
| Linux | x86-64 | `install.sh` |
| macOS | Apple Silicon (ARM64) | `install.sh` |
| Windows | x86-64 | `install.ps1` |

##  Use the CLI

Run `alex` or `alex --help` to see the command list. Add `--help` after a
command for its options, for example `alex build --help`.

| Command | Purpose |
| --- | --- |
| `alex --help` | Show all commands and options. |
| `alex <command> --help` | Show options for one command, e.g. `alex build --help`. |
| `alex --version` | Print the installed version. |
| `alex --web` | Run the dashboard locally and open it in your browser. |
| `alex docs` | Open the built-in documentation in your browser; no login is needed. |
| `alex register` | Create an account and sign in. |
| `alex login` | Sign in to an existing account. |
| `alex logout` | Clear the saved sign-in. |
| `alex apps` | List your apps and their IDs. |
| `alex init --url URL --name NAME --package PACKAGE` | Create an app and save its verification file. |
| `alex verify --app-id ID` | Check that the verification file is published on your website. |
| `alex icon --app-id ID --src FILE` | Upload an app icon. |
| `alex configure --app-id ID --file FILE` | Apply JSON app settings. |
| `alex upload-media --app-id ID --name NAME --src FILE` | Upload splash or onboarding artwork. |
| `alex upload-offline-site --app-id ID --src ZIP` | Upload a zipped offline website. |
| `alex upload-firebase --app-id ID --src FILE` | Upload `google-services.json`. |
| `alex build --app-id ID [--platform android|ios] [--output FILE] [--emulator]` | Build an APK or generate/build an iOS app locally; optionally install and open the APK in an emulator. |

### 🔐 Sign in

```sh
alex --web
```

First time using A-LEX:

```sh
alex register
```

For an existing account:

```sh
alex login
```

To clear the saved sign-in:

```sh
alex logout
```

`alex --web` serves the dashboard from the CLI on a loopback-only local
address, opens it in your browser, and keeps the terminal process running
until you press Ctrl+C. Dashboard requests use the shared HTTPS API; account
and app data remain shared. `alex register` asks for your email
and a password (typed invisibly), creates an account, and signs in. Use
`alex login` for an existing account; the password is not saved. A sign-in
session is stored locally. `alex logout` clears it.

Run `alex docs` to open the built-in guide at the local `/docs` path.

### 🆕 Find and create apps

```sh
alex apps
alex init --url "https://example.com" --name "Example" --package com.example.site
alex verify --app-id "<APP_ID>"
```

`alex apps` lists your apps and their IDs. `alex init` creates an app and
saves its ownership-verification file in the current directory. Upload that
file unchanged to the root of the website, then run `alex verify`.

### ⚙️ Configure app assets and settings

```sh
alex icon --app-id "<APP_ID>" --src "icon.png"
alex configure --app-id "<APP_ID>" --file "settings.json"
alex upload-media --app-id "<APP_ID>" --name splash --src "splash.png"
alex upload-offline-site --app-id "<APP_ID>" --src "offline-site.zip"
alex upload-firebase --app-id "<APP_ID>" --src "google-services.json"
```

- `icon` uploads an app icon image.
- `configure` applies settings from a JSON file. Create `settings.json` in a
  text editor such as Notepad; save it as `settings.json`, not
  `settings.json.txt`, in the folder where you run the command. Use double
  quotes for keys and text, and do not add comments or trailing commas. It
  merges the keys you provide into the app's current settings, so you can
  include only the sections you want to change. JSON objects merge
  recursively; when you supply `onboarding`, that array replaces the saved
  slide list. These settings are used by the Android build. The current iOS
  WebView build does not apply Android splash, onboarding, offline, or
  notification settings. The Android generator ignores unrecognized fields.

  The supported sections and fields are listed below. Omit a field to use its
  default. Colors must be six-digit `#RRGGBB` strings; numeric fields must be
  JSON numbers, and switches must be `true` or `false`.

  **`splash` — Android launch screen**

  | Field | Type / allowed values | Default and behavior |
  | --- | --- | --- |
  | `type` | `"static"`, `"lottie"`, or `"slideshow"` | `"static"`. Selecting an image or site icon uses the slideshow presentation automatically; `slideshow` without artwork falls back to static. |
  | `duration` | Integer, 500–5000 | `1800` milliseconds. The dashboard slider offers 1000–5000 ms. |
  | `image` | Boolean | `false`. Set `true` to show the selected background image. |
  | `image_source` | `"upload"`, `"site-logo"`, or `"site-hero"` | `"upload"`. `site-logo` and `site-hero` require the corresponding website image to be available. |
  | `show_site_icon` | Boolean | `false`. Overlays the fetched website icon; requires that icon to be available. |
  | `show_text` | Boolean | `false`. Shows the website title over the splash screen. |

  For an uploaded splash image, run
  `alex upload-media --app-id "<APP_ID>" --name splash --src "splash.png"`.
  The dashboard accepts PNG, JPG, and WebP images up to 10 MB.

  **`onboarding_settings` — shared onboarding appearance**

  | Field | Type / allowed values | Default and behavior |
  | --- | --- | --- |
  | `primary_color` | `#RRGGBB` | `"#5B4DFF"`. Main accent and default button color. |
  | `secondary_color` | `#RRGGBB` | `"#475569"`. Alternate button color. |
  | `background` | `#RRGGBB` | `"#FAF9FF"`. Onboarding screen background. |
  | `background_image` | Boolean | `false`. When enabled and an image is uploaded in the dashboard, shows it behind all onboarding slides. |
  | `button_color_source` | `"primary"`, `"secondary"`, or `"custom"` | `"primary"`. Chooses which color is used for the button. |
  | `button_color` | `#RRGGBB` | `"#5B4DFF"`. Used when `button_color_source` is `"custom"`. |
  | `button_text_color` | `#RRGGBB` | `"#FFFFFF"`. Text color for a filled button. |
  | `button_style` | `"filled"`, `"outline"`, or `"text"` | `"filled"`. |
  | `button_radius` | Integer, 0–28 | `10` pixels. |
  | `button_width` | Integer, 25–100 | `66` percent of the screen width. |
  | `button_text_size` | Integer, 10–24 | `14` pixels. |
  | `button_label` | Text, 1–32 characters | `"Continue"`. Label used before the last slide. |
  | `finish_label` | Text, 1–32 characters | `"Get started"`. Label on the final slide. |
  | `button_placement` | `"top"` or `"bottom"` | `"bottom"`. Sets the default vertical position when `button_y` is omitted. |
  | `button_x` | Integer, 0–100 | `50` percent from the left. |
  | `button_y` | Integer, 0–100 | `88` percent from the top, or `14` when `button_placement` is `"top"`. |
  | `show_skip` | Boolean | `true`. Shows a Skip control. |
  | `use_cards` | Boolean | `true`. Shows slide content on cards. |
  | `slide_transition` | `"cards"`, `"fade"`, `"slide"`, `"zoom"`, `"flip"`, `"rotate"`, or `"rise"` | `"cards"`. Motion effect used when moving between slides. |

  The builder clamps numeric values to the ranges above. For a good visual
  result, keep `button_x` around 4–96 and `button_y` around 8–94; the dashboard
  controls use those narrower ranges.

  **`onboarding` — slides**

  This is an array of up to five slide objects. An empty array uses a single
  welcome slide based on the app's fetched website title and description.
  Dashboard inputs allow titles up to 80 characters and descriptions up to
  240 characters.

  | Slide field | Type / allowed values | Default and behavior |
  | --- | --- | --- |
  | `title` | Text | `"Welcome"` when omitted. |
  | `description` | Text | Empty text when omitted. |
  | `layout` | `"text"`, `"image"`, `"mixed"`, or `"overlay"` | `"text"`. `image` shows only artwork; `mixed` combines artwork and text; `overlay` places text over a full-screen background image. |
  | `image` | Boolean | `false`. Set `true` when the slide uses an uploaded image, including a full-screen background. |
  | `image_fit` | `"cover"`, `"contain"`, or `"fill"` | `"cover"`. Crop to fill, fit the full image, or stretch it. |
  | `image_position_x`, `image_position_y` | Integer, 0–100 | `50`. Horizontal and vertical image focus. The legacy `image_position` (`"top"`, `"center"`, `"bottom"`) remains supported as a vertical fallback. |
  | `text_alignment` | `"left"`, `"center"`, or `"right"` | `"center"`. |
  | `title_size`, `description_size` | Integer, 10–48 | `25` and `15` pixels. |
  | `title_color`, `description_color` | `#RRGGBB` | `"#232237"` and `"#77778B"`. |
  | `title_x`, `title_y`, `description_x`, `description_y` | Integer, 4–96 | Text positions as percentages of the card. X defaults to 50; Y defaults depend on the slide layout. |
  | `title_alignment`, `description_alignment` | `"left"`, `"center"`, or `"right"` | Inherit `text_alignment` or default to `"center"`. |
  | `title_bold`, `description_bold` | Boolean | `true` and `false`. Controls each text layer's weight. |
  | `text_elements` | Array, up to 8 objects | Additional text layers. Each object has `text` (up to 240 characters), `x` and `y` (4–96), `size` (10–48), `color` (`#RRGGBB`), `alignment` (`"left"`, `"center"`, `"right"`), and `bold` (boolean). |
  | `card_color` | `#RRGGBB` | `"#FFFFFF"`. |
  | `card_radius` | Integer, 0–40 | `24` pixels. |
  | `card_shadow` | Boolean | `true`. |
  | `card_width`, `card_height` | Integer, 40–100 | `88` and `78` percent of the available slide canvas. |
  | `show_skip` | Boolean | `true`. Allows Skip on this slide, subject to the shared `onboarding_settings.show_skip` setting. |
  | `button_label` | Text, up to 32 characters | Empty. Overrides the shared Continue/Finish label for this slide. |

  For an image slide, set `"image": true` and upload the matching zero-based
  image name: `--name slide-0` for the first slide, `--name slide-1` for the
  second, and so on through `slide-4`. For example:
  `alex upload-media --app-id "<APP_ID>" --name slide-0 --src "welcome.png"`.
  Image-only and overlay layouts need an image. Supported dashboard image
  formats are PNG, JPG, and WebP.

  **`integrations` — optional generated-app API work**

  The dashboard's **Integrations** tab configures these fields per app.
  Endpoints must use HTTPS; headers must be a JSON object and request bodies
  must be JSON. Background intervals are 15 minutes or longer and Android may
  delay them to honor the selected network and charging constraints.

  ```json
  {
    "integrations": {
      "onboarding_close": {
        "enabled": false,
        "endpoint": "https://api.example.com/onboarding/closed",
        "method": "POST",
        "headers": {},
        "body": "{\"event\":\"closed\"}",
        "trigger": "both"
      },
      "background": {
        "enabled": false,
        "endpoint": "https://api.example.com/sync",
        "method": "POST",
        "headers": {},
        "body": "",
        "interval_minutes": 60,
        "wifi_only": false,
        "charging": false
      }
    }
  }
  ```

  Requests run in Android WorkManager and do not block onboarding. Values
  embedded in an APK, including endpoints, headers, and request bodies, can be
  extracted; never store privileged server secrets in these settings.

  **`offline` — offline behavior**

  | Field | Type / allowed values | Default and behavior |
  | --- | --- | --- |
  | `source` | `"fallback"`, `"github"`, or `"upload"` | `"fallback"`. Selects the offline content source. |
  | `title` | Text, up to 100 characters | `"You're offline"`. Fallback page heading. |
  | `message` | Text, up to 500 characters | `"Reconnect to the internet and try again."` Fallback page message. |
  | `repository` | GitHub repository URL | Required for `"github"`; use a URL such as `https://github.com/owner/site`. |
  | `branch` | Text, 1–200 characters | `"main"` for `"github"`. |
  | `directory` | Relative path inside the downloaded or uploaded archive | Optional; leave empty to use the archive root. Absolute paths and parent-directory traversal are rejected. |

  For `"github"`, a private-repository token is stored separately by the
  dashboard; do not put credentials in `settings.json`. For `"upload"`, upload
  a ZIP of the static site with `alex upload-offline-site`; it must contain an
  `index.html` file. `directory` can select a subfolder such as `dist`.

  **Other app settings:** `site_metadata` is fetched from the website and is
  maintained by A-LEX; do not edit it in this file. Configure push notifications
  by uploading the matching Firebase Android `google-services.json` with
  `alex upload-firebase`, rather than setting `notifications` manually. The app
  icon is set separately with `alex icon`.

  Example `settings.json`:
  ```json
  {
    "splash": {
      "type": "static",
      "duration": 1800,
      "image": false,
      "image_source": "upload",
      "show_site_icon": false,
      "show_text": true
    },
    "onboarding_settings": {
      "primary_color": "#5B4DFF",
      "secondary_color": "#475569",
      "background": "#FAF9FF",
      "button_color_source": "custom",
      "button_color": "#11AA88",
      "button_text_color": "#FFFFFF",
      "button_style": "filled",
      "button_radius": 12,
      "button_width": 70,
      "button_text_size": 16,
      "button_label": "Continue",
      "finish_label": "Open app",
      "button_placement": "bottom",
      "button_x": 50,
      "button_y": 88,
      "show_skip": true,
      "use_cards": true,
      "slide_transition": "cards"
    },
    "onboarding": [
      {
        "title": "Welcome",
        "description": "Everything you need, in one place.",
        "layout": "text",
        "image": false,
        "image_fit": "cover",
        "image_position": "center",
        "text_alignment": "center",
        "card_color": "#FFFFFF",
        "card_radius": 24,
        "card_shadow": true,
        "card_width": 88,
        "card_height": 78,
        "title_size": 25,
        "title_color": "#232237",
        "title_x": 50,
        "title_y": 42,
        "title_alignment": "center",
        "title_bold": true,
        "description_size": 15,
        "description_color": "#77778B",
        "description_x": 50,
        "description_y": 65,
        "description_alignment": "center",
        "description_bold": false,
        "text_elements": [
          {
            "text": "A message you can move",
            "x": 50,
            "y": 82,
            "size": 18,
            "color": "#5B4DFF",
            "alignment": "center",
            "bold": true
          }
        ]
      }
    ],
    "offline": {
      "source": "fallback",
      "title": "You're offline",
      "message": "Reconnect to the internet and try again."
    }
  }
  ```

  Save the file, then apply it to your app:
  ```sh
  alex configure --app-id "<APP_ID>" --file "settings.json"
  ```
  Build the app again after changing settings to include them in the next APK.
- `upload-media` accepts `splash`, `site-logo`, `site-hero`, or `slide-0`
  through `slide-4` as the media name. Use the app's **Splash** or
  **Onboarding** tab to configure how the uploaded image is used.
- `upload-offline-site` uploads a ZIP containing a static website with an
  `index.html` file.
- `upload-firebase` uploads the app's `google-services.json` file.

You can also change the icon, splash screen, onboarding slides, notifications,
and offline behavior in the app's browser interface.

### 📦 Build for Android or iOS

```sh
alex build --app-id "<APP_ID>" --platform android
alex build --app-id "<APP_ID>" --platform android --output "my-app.apk"
alex build --app-id "<APP_ID>" --platform android --emulator
alex build --app-id "<APP_ID>" --platform ios
```

Android is the default platform if `--platform` is omitted. The app must be
verified before building. Android produces a signed APK named after the app
(for example, `My App.apk`) in the current directory unless `--output` is
specified; generated project files and signing keys stay on that computer.
On the first Android build, A-LEX downloads JDK 17, Gradle 8.9, Android SDK
platform 35, and build-tools 35.0.0 when needed. Review and accept the SDK
license prompt in the terminal. When a settings validation error occurs,
the CLI opens the matching app settings field in the local dashboard; sign in
if asked and press Ctrl+C in the CLI when finished. On success, the CLI prints
the APK or IPA path in a highlighted completion message.

Build download endpoints and the Gradle checksum are managed in
[build-tool-links.json](./build-tool-links.json). The CLI fetches this file
from the repository's `main` branch when a required tool is not already
installed; after pushing link updates, new toolchain downloads use them while
cached tools remain untouched.

Add `--emulator` (also available as `--view`) to install and launch the APK on a
running emulator or the first configured Android Virtual Device after the
build. This is optional: if the Android Emulator and an AVD are not installed,
install them through Android Studio's SDK Manager and Device Manager. The APK
build remains successful even when no emulator is available.

Click the **App readiness** meter on the dashboard or app page to open a
checklist of completed and unfinished setup items. Use **Set up** beside an
unfinished item to jump directly to its settings tab.

#### Android build toolchain

| Tool / component | Version | Purpose |
| --- | --- | --- |
| JDK (Eclipse Adoptium) | 17 | Runs Gradle and provides `keytool` for the local APK signing keystore. |
| Gradle | 8.9 | Runs the generated build scripts and `assembleRelease` through the Gradle wrapper. |
| Android SDK platform | API 35 | Compile-time Android APIs (`compileSdk`). |
| Android SDK build-tools | 35.0.0 | Packages and signs the APK with tools such as AAPT2, D8, zipalign, and apksigner. |
| Android platform-tools | Installed package | Android platform utilities installed with the required SDK components. |
| Android command-line tools | Latest official repository package | Installs SDK components and requests license acceptance; A-LEX prefers `android sdk install` and falls back to `sdkmanager` if the new Android CLI is unavailable. |
| Android Gradle Plugin | 8.7.3 | Adds Android project and packaging tasks to Gradle. |
| Kotlin Android plugin | 2.0.21 | Compiles generated Kotlin sources. |

The generated app uses `minSdk 23`, `targetSdk 34`, and Java/Kotlin JVM target
17. API 35 is the compile SDK and does not change the app's target behavior.
App libraries include AndroidX Core KTX 1.15.0, AppCompat 1.7.0, ViewPager2
1.1.0, Material Components 1.12.0, Firebase Messaging 24.1.0, and Lottie
6.6.2. These libraries are packaged into the app; they are not extra host
tools to install. The managed JDK, Gradle, and Android SDK are cached under
`~/.alex/toolchains/` (under your user profile on Windows). The prebuilt CLI
does not require Rust/Cargo; Rust is used to implement A-LEX.

iOS generates an Xcode project under `.alex/projects/`. On Windows or Linux,
the command creates the project for you to open/build on a Mac. To build a
development-signed IPA directly, run the CLI on macOS with Xcode installed,
sign in to your Apple Developer account, and set `ALEX_IOS_TEAM_ID` to your
10-character Team ID. Use `--project-only` to generate the project without
creating an IPA. This development IPA is for devices allowed by its provisioning
profile; it is not an App Store distribution build.
Optionally set `--output FILE.ipa` for the IPA destination.
The current iOS target wraps the configured live website in a basic WebView;
Android-specific offline assets, splash/onboarding settings, and Firebase
push setup are not applied to iOS.
The generated iOS app uses Swift 5 and an iOS 15.0 deployment target. Xcode's
`xcodebuild` archives and exports the IPA; a signed development IPA requires
macOS, Xcode, and a valid Apple Developer provisioning profile.

Each CLI invocation logs its events and subprocess output to a timestamped
file in `.alex/logs/` under the current directory.

Intel macOS and Linux ARM are not currently supported.


## 🌐 Use A-LEX Web

1. Start A-LEX with `alex --web`, choose **Get started**, and create an account. Sign in to return to your saved apps later.
2. From **My Apps**, choose **New app**. Enter your app name, website URL, and Android package ID, such as `com.example.mysite`.
3. Open the **Verification** tab and download the verification file. Put it unchanged in your website’s root at the displayed URL, then select **Check now**.
4. Customize your app in its tabs:
   - **Overview**: edit the app name, website URL, or package ID.
   - **Icon**: use your website favicon or upload a square PNG or JPEG.
   - **Splash**: see [Customize the splash screen](#customize-the-splash-screen).
   - **Onboarding**: create and style up to five welcome slides with the [visual editor](#customize-onboarding-slides).
   - **Notifications**: add the Firebase configuration file for your app if you use Firebase.
   - **Offline**: choose a GitHub site, upload a ZIP containing `index.html`, or edit the offline message.
5. Open **Build** for the local CLI command. Each laptop generates and keeps its own APK and signing keystore.

App settings are saved to your A-LEX account. APKs, generated projects, and signing keystores stay on the computer that builds them.
Opening an app refreshes its website title, favicon, and social preview automatically. Building also refreshes these details so a newly found favicon is included in the APK when no custom icon is selected. If the website cannot be reached, the editor or build reports a warning and continues with saved settings and available images.

## Customize onboarding slides

1. Open **Onboarding** and select a slide from **Your slides**. Add up to five slides, apply a Google clean, Figma playful, or Editorial quick style, and drag slides to reorder.
2. Tap a heading or description in the preview to edit its wording, size, color, alignment, weight, and position. Drag a text layer directly on the preview to move it. Select the Continue button to edit its label and style.
3. Use **Add text** to create up to eight extra text layers on a slide. Open **Slide content, image & card settings** and choose **Full-screen background + text** to place a background image behind the slide copy. Upload a background for each slide, or choose another layout; the same panel controls card styling, per-page Skip visibility, and the Continue label.
4. Under **Screen & button settings → Screen colors**, upload an optional **Screen background image** to place one shared image behind all onboarding slides. Choose **Full screen** to work on a larger preview; the same settings panel contains the shared colors, skip button, continue-button style, and one of seven slide transitions: Cards, Fade, Slide, Zoom, Flip, Rotate, or Rise.
5. Save the design before building. The saved text positions, image framing, and styling are included in the next Android APK.

Select a slide image to open its framing controls, or drag it in the preview to reframe it. Cover and contain layouts support horizontal and vertical focal positions; fill stretches the image and disables positioning. Image-only and full-screen background slides fill the screen without an extra card, even when cards are enabled for other layouts. If **Show a card behind slide content** is turned off, text positions use the full slide canvas.

## Customize the splash screen

1. Open your app and select **Splash**.
2. Website details are refreshed automatically when you open the app; select **Refresh website details** to fetch them again. A fetched favicon is saved and used as the app icon if you have not already chosen one. Choose another found website image, or select **Upload an image** and choose a PNG, JPG, or WebP file (up to 10 MB).
3. Turn **Use the selected image** on or off. Under **Add your branding**, independently show the website icon and name.
4. Adjust **Time on screen**, check the live preview, and select **Save splash screen**.

You can use a solid-color splash by turning off the background image. The splash settings are saved with the app and applied to its next build.

## API and background work

Open **Integrations** to optionally queue an HTTPS request when onboarding is
finished or skipped, or schedule a periodic HTTPS request through Android
WorkManager. Each app owner chooses the endpoint, method, headers, body, and
background interval/constraints. Background work runs no more often than every
15 minutes and Android may defer execution. Requests do not block onboarding.
Values embedded in an APK can be extracted; do not put privileged credentials
or server secrets in request headers or bodies.

## Customize the Continue button

1. Open your app and select **Onboarding**.
2. In the **Continue button** settings, choose **Primary color**, **Secondary color**, or **Custom color** from **Button color**. For a custom color, choose the color shown under **Custom button color**.
3. Choose **Button text color** for solid buttons. **Outline** and **Text only** styles use the selected button color for their text and outline.
4. Adjust the button style, corner radius, width, text size, labels, or position. Review the phone preview and save your onboarding changes.

The button settings apply to the onboarding slides, not the splash screen.

## 🤝 Contributing

Bug reports, feature ideas, and pull requests are welcome. Read
[CONTRIBUTING.md](./CONTRIBUTING.md) before opening a pull request (including
how to run the frontend locally with MSW API mocking—production `alex --web`
builds exclude all mock files and talk directly to the API origin in
`server.txt`). Please follow the [Code of Conduct](./CODE_OF_CONDUCT.md), and
include a clear description of the change and the checks you ran.

For a vulnerability, follow [SECURITY.md](./SECURITY.md) instead of posting
details publicly.

## 📜 License


A-LEX is licensed under the [Apache License 2.0](./LICENSE).