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
| `alex build --app-id ID [--platform android|ios] [--output FILE]` | Build an APK or generate/build an iOS app locally. |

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
  include only the sections you want to change.

  For example, this sets the splash duration and customizes the onboarding
  button:
  ```json
  {
    "splash": {
      "duration": 2500,
      "image": true,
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
      "button_x": 50,
      "button_y": 88,
      "show_skip": true,
      "use_cards": true
    },
    "onboarding": [
      {
        "title": "Welcome",
        "description": "Everything you need, in one place.",
        "layout": "text",
        "image": false,
        "text_alignment": "center",
        "card_color": "#FFFFFF",
        "card_radius": 24,
        "card_shadow": true
      }
    ]
  }
  ```

  Save the file, then apply it to your app:
  ```sh
  alex configure --app-id "<APP_ID>" --file "settings.json"
  ```

  Colors use `#RRGGBB`. `button_color_source` can be `primary`, `secondary`,
  or `custom`; `button_style` can be `filled`, `outline`, or `text`.
  `button_width` is a percentage (25–100), `button_radius` is pixels (0–28),
  and `button_text_size` is pixels (10–24). `button_x` and `button_y` position
  the button as percentages across and down the screen. Splash `duration` is
  milliseconds; use 1000–5000. To use an uploaded splash image, upload it with
  `alex upload-media --app-id "<APP_ID>" --name splash --src "splash.png"`.
  `image_source` can be `upload`, `site-logo`, or `site-hero`.

  You can also define onboarding slides with an `onboarding` array containing
  up to five objects. Each slide supports `title`, `description`, `layout`
  (`text`, `image`, or `mixed`), `image` (`true` or `false`),
  `image_fit` (`cover`, `contain`, or `fill`), `image_position` (`top`,
  `center`, or `bottom`), `text_alignment` (`left`, `center`, or `right`),
  `card_color`, `card_radius`, and `card_shadow`. For an image slide, set
  `"image": true` and upload its image using the matching zero-based name,
  such as `--name slide-0` for the first slide. Build the app again after
  changing settings to include them in the next APK.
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
alex build --app-id "<APP_ID>" --platform ios
```

Android is the default platform if `--platform` is omitted. The app must be
verified before building. Android produces a signed APK in the current
directory; generated project files and signing keys stay on that computer.
On the first Android build, A-LEX downloads JDK 17, Gradle 8.9, Android SDK
platform 35, and build-tools 35.0.0 when needed. Review and accept the SDK
license prompt in the terminal.

iOS generates an Xcode project under `.alex/projects/`. On Windows or Linux,
the command creates the project for you to open/build on a Mac. To build a
signed IPA directly, run the CLI on macOS with Xcode installed, sign in to your
Apple Developer account, and set `ALEX_IOS_TEAM_ID` to your 10-character Team
ID. Use `--project-only` to generate the project without creating an IPA.
Optionally set `--output FILE.ipa` for the IPA destination.
The current iOS target wraps the configured live website in a basic WebView;
Android-specific offline assets, splash/onboarding settings, and Firebase
push setup are not applied to iOS.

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
   - **Onboarding**: create up to five welcome slides and [customize the Continue button](#customize-the-continue-button).
   - **Notifications**: add the Firebase configuration file for your app if you use Firebase.
   - **Offline**: choose a GitHub site, upload a ZIP containing `index.html`, or edit the offline message.
5. Open **Build** for the local CLI command. Each laptop generates and keeps its own APK and signing keystore.

App settings are saved to your A-LEX account. APKs, generated projects, and signing keystores stay on the computer that builds them.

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