use crate::local_build::BuildInputs;
use anyhow::{Context, anyhow};
use std::{
    env,
    path::{Path, PathBuf},
};
use tokio::{fs, io::copy, process::Command};

pub(super) async fn build(
    app_id: &str,
    inputs: &BuildInputs,
    output: Option<PathBuf>,
    project_only: bool,
) -> anyhow::Result<()> {
    let current_dir = env::current_dir()?;
    let root = current_dir.join(".alex");
    let project = root.join("projects").join(format!("{app_id}-ios"));
    if project_only && output.is_some() {
        anyhow::bail!("--output cannot be used with --project-only");
    }
    let output = output.map(|path| {
        if path.is_absolute() {
            path
        } else {
            current_dir.join(path)
        }
    });
    if let Some(output) = &output {
        if output.extension().and_then(|extension| extension.to_str()) != Some("ipa") {
            anyhow::bail!("iOS build output path must have the .ipa extension");
        }
        if output.starts_with(&root) {
            anyhow::bail!("iOS build output path must be outside the local .alex directory");
        }
        ensure_output_is_new(output).await?;
    }

    match fs::symlink_metadata(&project).await {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
            anyhow::bail!(
                "iOS project path {} is not a regular directory",
                project.display()
            )
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error).with_context(|| {
                format!("could not inspect iOS project path {}", project.display())
            });
        }
    }

    if !inputs
        .metadata
        .package
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
    {
        anyhow::bail!(
            "the app package identifier contains characters that are not valid in an iOS bundle identifier"
        );
    }
    generate_project(
        &project,
        &inputs.metadata.name,
        &inputs.metadata.package,
        &inputs.metadata.url,
    )
    .await?;
    crate::terminal::info(format!(
        "Generated the iOS Xcode project at {}.",
        project.display()
    ));

    if project_only
        || (output.is_none()
            && (env::consts::OS != "macos" || env::var_os("ALEX_IOS_TEAM_ID").is_none()))
    {
        crate::terminal::info(
            "Open ALEX.xcodeproj on a Mac to configure Apple signing and build the app.",
        );
        return Ok(());
    }
    if env::consts::OS != "macos" {
        anyhow::bail!(
            "building an iOS IPA requires macOS and Xcode; the Xcode project was generated"
        );
    }
    let team = env::var("ALEX_IOS_TEAM_ID").context(
        "set ALEX_IOS_TEAM_ID to your 10-character Apple Developer Team ID to sign the IPA",
    )?;
    if team.len() != 10 || !team.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        anyhow::bail!(
            "ALEX_IOS_TEAM_ID must be a 10-character alphanumeric Apple Developer Team ID"
        );
    }
    let output = output.unwrap_or_else(|| current_dir.join(format!("alex-{app_id}.ipa")));
    ensure_output_is_new(&output).await?;
    let build_dir = prepare_build_directory(&project).await?;
    let archive = build_dir.join("ALEX.xcarchive");
    let export = build_dir.join("export");
    crate::terminal::info("Archiving the iOS app with Xcode...");
    let mut archive_command = Command::new("xcodebuild");
    archive_command
        .current_dir(&project)
        .args([
            "-project",
            "ALEX.xcodeproj",
            "-scheme",
            "ALEX",
            "-configuration",
            "Release",
            "-destination",
            "generic/platform=iOS",
            "-archivePath",
        ])
        .arg(&archive)
        .arg("-allowProvisioningUpdates")
        .arg(format!("DEVELOPMENT_TEAM={team}"))
        .arg("CODE_SIGN_STYLE=Automatic");
    run_xcodebuild(archive_command, "Xcode archive failed; confirm Xcode is installed and signed in to your Apple Developer account").await?;

    let mut export_command = Command::new("xcodebuild");
    export_command
        .current_dir(&project)
        .args(["-exportArchive", "-archivePath"])
        .arg(&archive)
        .args(["-exportOptionsPlist", "ExportOptions.plist", "-exportPath"])
        .arg(&export)
        .arg("-allowProvisioningUpdates");
    run_xcodebuild(export_command, "Xcode could not export a signed iOS IPA").await?;

    let generated = export.join("ALEX.ipa");
    if !fs::try_exists(&generated).await? {
        anyhow::bail!("Xcode completed without producing an IPA");
    }
    if let Some(parent) = output.parent().filter(|path| !path.as_os_str().is_empty()) {
        fs::create_dir_all(parent).await?;
    }
    let mut source = fs::File::open(&generated).await?;
    let mut destination = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&output)
        .await
        .with_context(|| format!("could not create iOS IPA at {}", output.display()))?;
    copy(&mut source, &mut destination).await?;
    crate::terminal::info(format!(
        "Signed iOS IPA saved locally to {}.",
        output.display()
    ));
    crate::terminal::info(format!(
        "Generated Xcode project and archive remain on this computer under {}.",
        project.display()
    ));
    Ok(())
}

async fn ensure_output_is_new(output: &std::path::Path) -> anyhow::Result<()> {
    match fs::symlink_metadata(output).await {
        Ok(_) => anyhow::bail!(
            "{} already exists; choose another --output path",
            output.display()
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error)
            .with_context(|| format!("could not inspect output path {}", output.display())),
    }
}

async fn prepare_build_directory(project: &Path) -> anyhow::Result<PathBuf> {
    let build_dir = project.join("build");
    match fs::symlink_metadata(&build_dir).await {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
            anyhow::bail!(
                "iOS build path {} is not a regular directory",
                build_dir.display()
            )
        }
        Ok(_) => fs::remove_dir_all(&build_dir).await.with_context(|| {
            format!(
                "could not clear old iOS build files at {}",
                build_dir.display()
            )
        })?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error).with_context(|| {
                format!("could not inspect iOS build path {}", build_dir.display())
            });
        }
    }
    fs::create_dir_all(&build_dir).await.with_context(|| {
        format!(
            "could not create iOS build directory {}",
            build_dir.display()
        )
    })?;
    Ok(build_dir)
}

async fn generate_project(
    project: &std::path::Path,
    name: &str,
    bundle_id: &str,
    url: &str,
) -> anyhow::Result<()> {
    let xcode = project.join("ALEX.xcodeproj");
    fs::create_dir_all(&xcode).await?;
    let scheme_dir = xcode.join("xcshareddata/xcschemes");
    fs::create_dir_all(&scheme_dir).await?;
    fs::create_dir_all(project.join("Sources")).await?;
    let swift_url = serde_json::to_string(url)?;
    let display_name = xml_escape(name);
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleDisplayName</key><string>{display_name}</string>
<key>CFBundleExecutable</key><string>$(EXECUTABLE_NAME)</string>
<key>CFBundleIdentifier</key><string>{bundle_id}</string>
<key>CFBundleName</key><string>ALEX</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>1.0</string>
<key>CFBundleVersion</key><string>1</string>
<key>LSRequiresIPhoneOS</key><true/>
<key>NSAppTransportSecurity</key><dict><key>NSAllowsArbitraryLoadsInWebContent</key><true/></dict>
<key>UILaunchScreen</key><dict/>
<key>UISupportedInterfaceOrientations</key><array>
<string>UIInterfaceOrientationPortrait</string><string>UIInterfaceOrientationLandscapeLeft</string><string>UIInterfaceOrientationLandscapeRight</string>
</array>
</dict></plist>
"#
    );
    let source = format!(
        r#"import SwiftUI
import WebKit

@main
struct ALEXApp: App {{
    var body: some Scene {{
        WindowGroup {{
            WebsiteView().ignoresSafeArea()
        }}
    }}
}}

struct WebsiteView: UIViewRepresentable {{
    func makeUIView(context: Context) -> WKWebView {{
        let webView = WKWebView()
        if let url = URL(string: {swift_url}) {{
            webView.load(URLRequest(url: url))
        }}
        return webView
    }}

    func updateUIView(_ webView: WKWebView, context: Context) {{}}
}}
"#
    );
    let pbxproj = format!(
        r#"// !$*UTF8*$!
{{
	archiveVersion = 1;
	classes = {{}};
	objectVersion = 56;
	objects = {{
		111111111111111111111111 /* App.swift in Sources */ = {{isa = PBXBuildFile; fileRef = 222222222222222222222222 /* App.swift */; }};
		222222222222222222222222 /* App.swift */ = {{isa = PBXFileReference; lastKnownFileType = sourcecode.swift; path = App.swift; sourceTree = "<group>"; }};
		333333333333333333333333 /* ALEX.app */ = {{isa = PBXFileReference; explicitFileType = wrapper.application; includeInIndex = 0; path = ALEX.app; sourceTree = BUILT_PRODUCTS_DIR; }};
		444444444444444444444444 /* Sources */ = {{isa = PBXGroup; children = (222222222222222222222222 /* App.swift */,); path = Sources; sourceTree = "<group>"; }};
		555555555555555555555555 /* Products */ = {{isa = PBXGroup; children = (333333333333333333333333 /* ALEX.app */,); name = Products; sourceTree = "<group>"; }};
		666666666666666666666666 /* ALEX */ = {{
			isa = PBXNativeTarget;
			buildConfigurationList = 777777777777777777777777 /* Build configuration list for PBXNativeTarget "ALEX" */;
			buildPhases = (888888888888888888888888 /* Sources */, 999999999999999999999999 /* Frameworks */, AAAAAAAAAAAAAAAAAAAAAAAA /* Resources */,);
			buildRules = ();
			dependencies = ();
			name = ALEX;
			productName = ALEX;
			productReference = 333333333333333333333333 /* ALEX.app */;
			productType = "com.apple.product-type.application";
		}};
		BBBBBBBBBBBBBBBBBBBBBBBB /* Project object */ = {{
			isa = PBXProject;
			attributes = {{ LastUpgradeCheck = 1600; }};
			buildConfigurationList = CCCCCCCCCCCCCCCCCCCCCCCC /* Build configuration list for PBXProject "ALEX" */;
			compatibilityVersion = "Xcode 14.0";
			developmentRegion = en;
			hasScannedForEncodings = 0;
			knownRegions = (en, Base,);
			mainGroup = DDDDDDDDDDDDDDDDDDDDDDDD /* Main group */;
			productRefGroup = 555555555555555555555555 /* Products */;
			projectDirPath = "";
			projectRoot = "";
			targets = (666666666666666666666666 /* ALEX */,);
		}};
		888888888888888888888888 /* Sources */ = {{isa = PBXSourcesBuildPhase; buildActionMask = 2147483647; files = (111111111111111111111111 /* App.swift in Sources */,); runOnlyForDeploymentPostprocessing = 0; }};
		999999999999999999999999 /* Frameworks */ = {{isa = PBXFrameworksBuildPhase; buildActionMask = 2147483647; files = (); runOnlyForDeploymentPostprocessing = 0; }};
		AAAAAAAAAAAAAAAAAAAAAAAA /* Resources */ = {{isa = PBXResourcesBuildPhase; buildActionMask = 2147483647; files = (); runOnlyForDeploymentPostprocessing = 0; }};
		DDDDDDDDDDDDDDDDDDDDDDDD /* Main group */ = {{isa = PBXGroup; children = (444444444444444444444444 /* Sources */, 555555555555555555555555 /* Products */,); sourceTree = "<group>"; }};
		EEEEEEEEEEEEEEEEEEEEEEEE /* Debug */ = {{isa = XCBuildConfiguration; buildSettings = {{ALWAYS_SEARCH_USER_PATHS = NO; CLANG_ENABLE_MODULES = YES; IPHONEOS_DEPLOYMENT_TARGET = 15.0; SDKROOT = iphoneos; }}; name = Debug; }};
		FFFFFFFFFFFFFFFFFFFFFFFF /* Release */ = {{isa = XCBuildConfiguration; buildSettings = {{ALWAYS_SEARCH_USER_PATHS = NO; CLANG_ENABLE_MODULES = YES; IPHONEOS_DEPLOYMENT_TARGET = 15.0; SDKROOT = iphoneos; }}; name = Release; }};
		121212121212121212121212 /* Debug */ = {{isa = XCBuildConfiguration; buildSettings = {{CODE_SIGN_STYLE = Automatic; GENERATE_INFOPLIST_FILE = NO; INFOPLIST_FILE = Info.plist; IPHONEOS_DEPLOYMENT_TARGET = 15.0; PRODUCT_BUNDLE_IDENTIFIER = {bundle_id}; PRODUCT_NAME = "$(TARGET_NAME)"; SDKROOT = iphoneos; SWIFT_VERSION = 5.0; TARGETED_DEVICE_FAMILY = "1,2"; }}; name = Debug; }};
		131313131313131313131313 /* Release */ = {{isa = XCBuildConfiguration; buildSettings = {{CODE_SIGN_STYLE = Automatic; GENERATE_INFOPLIST_FILE = NO; INFOPLIST_FILE = Info.plist; IPHONEOS_DEPLOYMENT_TARGET = 15.0; PRODUCT_BUNDLE_IDENTIFIER = {bundle_id}; PRODUCT_NAME = "$(TARGET_NAME)"; SDKROOT = iphoneos; SWIFT_VERSION = 5.0; TARGETED_DEVICE_FAMILY = "1,2"; }}; name = Release; }};
		CCCCCCCCCCCCCCCCCCCCCCCC /* Build configuration list for PBXProject "ALEX" */ = {{isa = XCConfigurationList; buildConfigurations = (EEEEEEEEEEEEEEEEEEEEEEEE /* Debug */, FFFFFFFFFFFFFFFFFFFFFFFF /* Release */,); defaultConfigurationIsVisible = 0; defaultConfigurationName = Release; }};
		777777777777777777777777 /* Build configuration list for PBXNativeTarget "ALEX" */ = {{isa = XCConfigurationList; buildConfigurations = (121212121212121212121212 /* Debug */, 131313131313131313131313 /* Release */,); defaultConfigurationIsVisible = 0; defaultConfigurationName = Release; }};
	}};
	rootObject = BBBBBBBBBBBBBBBBBBBBBBBB /* Project object */;
}}
"#
    );
    let export_options = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>method</key><string>development</string>
<key>signingStyle</key><string>automatic</string>
<key>teamID</key><string>{}</string>
</dict></plist>
"#,
        env::var("ALEX_IOS_TEAM_ID").unwrap_or_default()
    );
    let scheme = r#"<?xml version="1.0" encoding="UTF-8"?>
<Scheme LastUpgradeVersion="1600" version="1.7">
  <BuildAction parallelizeBuildables="YES" buildImplicitDependencies="YES">
    <BuildActionEntries>
      <BuildActionEntry buildForTesting="YES" buildForRunning="YES" buildForProfiling="YES" buildForArchiving="YES" buildForAnalyzing="YES">
        <BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="666666666666666666666666" BuildableName="ALEX.app" BlueprintName="ALEX" ReferencedContainer="container:ALEX.xcodeproj"/>
      </BuildActionEntry>
    </BuildActionEntries>
  </BuildAction>
  <TestAction buildConfiguration="Debug" selectedDebuggerIdentifier="Xcode.DebuggerFoundation.Debugger.LLDB" selectedLauncherIdentifier="Xcode.DebuggerFoundation.Launcher.LLDB" shouldUseLaunchSchemeArgsEnv="YES">
    <Testables/>
  </TestAction>
  <LaunchAction buildConfiguration="Debug" selectedDebuggerIdentifier="Xcode.DebuggerFoundation.Debugger.LLDB" selectedLauncherIdentifier="Xcode.DebuggerFoundation.Launcher.LLDB" launchStyle="0" useCustomWorkingDirectory="NO" ignoresPersistentStateOnLaunch="NO" debugDocumentVersioning="YES" debugServiceExtension="internal" allowLocationSimulation="YES">
    <BuildableProductRunnable runnableDebuggingMode="0">
      <BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="666666666666666666666666" BuildableName="ALEX.app" BlueprintName="ALEX" ReferencedContainer="container:ALEX.xcodeproj"/>
    </BuildableProductRunnable>
  </LaunchAction>
  <ProfileAction buildConfiguration="Release" shouldUseLaunchSchemeArgsEnv="YES" savedToolIdentifier="" useCustomWorkingDirectory="NO" debugDocumentVersioning="YES">
    <BuildableProductRunnable runnableDebuggingMode="0">
      <BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="666666666666666666666666" BuildableName="ALEX.app" BlueprintName="ALEX" ReferencedContainer="container:ALEX.xcodeproj"/>
    </BuildableProductRunnable>
  </ProfileAction>
  <AnalyzeAction buildConfiguration="Debug"/>
  <ArchiveAction buildConfiguration="Release" revealArchiveInOrganizer="YES"/>
</Scheme>
"#;

    fs::write(project.join("Info.plist"), plist)
        .await
        .context("could not write iOS Info.plist")?;
    fs::write(project.join("Sources/App.swift"), source)
        .await
        .context("could not write iOS application source")?;
    fs::write(xcode.join("project.pbxproj"), pbxproj)
        .await
        .context("could not write Xcode project configuration")?;
    fs::write(scheme_dir.join("ALEX.xcscheme"), scheme)
        .await
        .context("could not write the shared Xcode scheme")?;
    fs::write(project.join("ExportOptions.plist"), export_options)
        .await
        .context("could not write iOS export configuration")?;
    Ok(())
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

async fn run_xcodebuild(command: Command, failure_context: &str) -> anyhow::Result<()> {
    let status = crate::terminal::run_logged_command(command, "xcodebuild")
        .await
        .with_context(|| format!("could not start Xcode: {failure_context}"))?;
    if !status.success() {
        return Err(anyhow!("{failure_context} (exit status {status})"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[tokio::test]
    async fn generated_xcode_project_contains_site_and_bundle_configuration() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let project = env::temp_dir().join(format!("alex-ios-project-{stamp}"));
        generate_project(
            &project,
            "Example <Site>",
            "com.example.site",
            "https://example.com/path",
        )
        .await
        .unwrap();

        let plist = fs::read_to_string(project.join("Info.plist"))
            .await
            .unwrap();
        let source = fs::read_to_string(project.join("Sources/App.swift"))
            .await
            .unwrap();
        let project_file = fs::read_to_string(project.join("ALEX.xcodeproj/project.pbxproj"))
            .await
            .unwrap();
        let export_options = fs::read_to_string(project.join("ExportOptions.plist"))
            .await
            .unwrap();
        let scheme =
            fs::read_to_string(project.join("ALEX.xcodeproj/xcshareddata/xcschemes/ALEX.xcscheme"))
                .await
                .unwrap();
        assert!(plist.contains("Example &lt;Site&gt;"));
        assert!(plist.contains("com.example.site"));
        assert!(source.contains("https://example.com/path"));
        assert!(project_file.contains("PBXNativeTarget"));
        assert!(scheme.contains("BlueprintIdentifier=\"666666666666666666666666\""));
        let plist_without_doctype = plist
            .lines()
            .filter(|line| !line.trim_start().starts_with("<!DOCTYPE"))
            .collect::<Vec<_>>()
            .join("\n");
        let export_options_without_doctype = export_options
            .lines()
            .filter(|line| !line.trim_start().starts_with("<!DOCTYPE"))
            .collect::<Vec<_>>()
            .join("\n");
        roxmltree::Document::parse(&plist_without_doctype).unwrap();
        roxmltree::Document::parse(&export_options_without_doctype).unwrap();
        roxmltree::Document::parse(&scheme).unwrap();

        fs::remove_dir_all(project).await.unwrap();
    }

    #[tokio::test]
    async fn repeated_ios_builds_clear_only_generated_build_artifacts() {
        let project = env::temp_dir().join(format!(
            "alex-ios-build-cleanup-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let old_file = project.join("build/export/old.ipa");
        fs::create_dir_all(old_file.parent().unwrap())
            .await
            .unwrap();
        fs::write(&old_file, b"stale").await.unwrap();

        let build_dir = prepare_build_directory(&project).await.unwrap();

        assert!(build_dir.is_dir());
        assert!(!fs::try_exists(old_file).await.unwrap());
        fs::remove_dir_all(project).await.unwrap();
    }
}
