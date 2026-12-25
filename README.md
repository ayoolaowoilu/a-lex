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
5. Open **Build**, select **Build APK**, and follow the build progress. When it succeeds, download the APK or its QR code. Select **Rebuild** later to create another APK from your saved settings.

Your app settings and build history are saved to your account. Uploaded splash and onboarding images are compressed and stored in the server’s MySQL database by default. The server must also retain its APK storage for past downloads to remain available.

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

## CLI note

The CLI is an administrator tool that connects directly to the A-LEX MySQL database; it is not a website-login client and does not connect to a hosted A-LEX URL. Website users should sign in to manage apps and download APKs. Do not expose your database publicly to make the CLI available.
