//! Only the simulator belonging to this job can be addressed. The private
//! device set and fixed app id avoid both user devices and their screenshots.
use crate::images;
use std::{path::Path, process::Stdio, time::Duration};
use tempfile::TempDir;
use tokio::process::Command;
use tokio::sync::Semaphore;
use uuid::Uuid;

const APP: &str = "dev.hotline.projectpreview";
use super::UNAVAILABLE as ERROR;
const INFO: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleDisplayName</key><string>Project Preview</string>
<key>CFBundleIdentifier</key><string>dev.hotline.projectpreview</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleExecutable</key><string>Preview</string>
<key>CFBundleVersion</key><string>1</string>
<key>CFBundleShortVersionString</key><string>1.0</string>
<key>MinimumOSVersion</key><string>17.0</string>
<key>UIDeviceFamily</key><array><integer>1</integer></array>
<key>UILaunchScreen</key><dict/>
<key>UISupportedInterfaceOrientations</key><array><string>UIInterfaceOrientationPortrait</string></array>
</dict></plist>"#;

static SLOT: Semaphore = Semaphore::const_new(1);

fn command(root: &Path, program: &str) -> Command {
    let mut command = crate::process::command(program);
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("HOME", root)
        .env("TMPDIR", root)
        .env("LANG", "en_US.UTF-8")
        .current_dir(root)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    command
}

async fn output(cmd: &mut Command) -> Result<String, String> {
    let out = cmd.output().await.map_err(|_| ERROR)?;
    if !out.status.success() {
        #[cfg(test)]
        eprintln!(
            "Simulator test: {}",
            String::from_utf8_lossy(&out.stderr)
                .chars()
                .take(600)
                .collect::<String>()
        );
        return Err(ERROR.into());
    }
    String::from_utf8(out.stdout)
        .map(|s| s.trim().to_owned())
        .map_err(|_| ERROR.into())
}

fn simctl(root: &Path) -> Command {
    let mut command = command(root, "/usr/bin/xcrun");
    command.args(["simctl", "--set"]).arg(root.join("Devices"));
    command
}

/// On cancellation or timeout the runtime may drop the future right here.
/// The cleanup owns the directory until shutdown has actually completed.
struct Device {
    root: Option<TempDir>,
    id: String,
}

impl Drop for Device {
    fn drop(&mut self) {
        if let Some(root) = self.root.take() {
            let id = self.id.clone();
            let _ = std::thread::Builder::new()
                .name("preview-cleanup".into())
                .spawn(move || {
                    let _ = simctl(root.path())
                        .args(["shutdown", &id])
                        .as_std_mut()
                        .output();
                    let _ = simctl(root.path())
                        .args(["delete", &id])
                        .as_std_mut()
                        .output();
                });
        }
    }
}

async fn compile(root: &Path, code: &str) -> Result<(), String> {
    std::fs::create_dir(root.join("Preview.app")).map_err(|_| ERROR)?;
    std::fs::write(root.join("Preview.app/Info.plist"), INFO).map_err(|_| ERROR)?;
    std::fs::write(root.join("View.swift"), code).map_err(|_| ERROR)?;
    let sdk = output(command(root, "/usr/bin/xcrun").args([
        "--sdk",
        "iphonesimulator",
        "--show-sdk-path",
    ]))
    .await?;
    let target = if cfg!(target_arch = "aarch64") {
        "arm64-apple-ios17.0-simulator"
    } else {
        "x86_64-apple-ios17.0-simulator"
    };
    output(command(root, "/usr/bin/xcrun").args([
        "--sdk",
        "iphonesimulator",
        "swiftc",
        "-sdk",
        &sdk,
        "-target",
        target,
        "-parse-as-library",
        "-module-cache-path",
        "ModuleCache",
        "-j",
        "2",
        "View.swift",
        "-o",
        "Preview.app/Preview",
    ]))
    .await?;
    // Ad hoc only. No signing identity or developer account is involved.
    output(command(root, "/usr/bin/codesign").args(["--force", "--sign", "-", "Preview.app"]))
        .await?;
    Ok(())
}

async fn run(code: &str) -> Result<Vec<u8>, String> {
    let root = tempfile::Builder::new()
        .prefix("HotlinePreview")
        .tempdir()
        .map_err(|_| ERROR)?;
    let path = dunce::canonicalize(root.path()).map_err(|_| ERROR)?;
    std::fs::create_dir(path.join("Devices")).map_err(|_| ERROR)?;
    let allocated = output(simctl(&path).args([
        "create",
        "Hotline Preview",
        "com.apple.CoreSimulator.SimDeviceType.iPhone-16-Pro",
    ]))
    .await?;
    let id = Uuid::parse_str(&allocated)
        .map_err(|_| ERROR)?
        .to_string()
        .to_uppercase();
    let mut device = Device {
        root: Some(root),
        id: id.clone(),
    };
    let mut boot = simctl(&path);
    boot.args(["bootstatus", &id, "-b"]);
    tokio::try_join!(compile(&path, code), output(&mut boot))?;
    output(
        simctl(&path)
            .args(["install", &id])
            .arg(path.join("Preview.app")),
    )
    .await?;
    output(simctl(&path).args(["launch", &id, APP])).await?;
    // The generated app alone writes this marker, after its view appears.
    // A boot screen or SpringBoard is not evidence of a successful preview.
    let directory = output(simctl(&path).args(["get_app_container", &id, APP, "data"])).await?;
    let directory = dunce::canonicalize(directory).map_err(|_| ERROR)?;
    if !directory.starts_with(path.join("Devices").join(&id)) {
        return Err(ERROR.into());
    }
    let ready = directory.join("Documents/rendered");
    tokio::time::timeout(Duration::from_secs(24), async {
        while !ready.is_file() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .map_err(|_| ERROR)?;
    let image = path.join("preview.png");
    output(
        simctl(&path)
            .args(["io", &id, "screenshot", "--type=png"])
            .arg(&image),
    )
    .await?;
    output(simctl(&path).args(["shutdown", &id])).await?;
    output(simctl(&path).args(["delete", &id])).await?;
    let bytes = std::fs::read(image).map_err(|_| ERROR)?;
    drop(device.root.take());
    let permit = images::DECODERS.acquire().await.map_err(|_| ERROR)?;
    let result = tokio::task::spawn_blocking(move || images::shrink(&bytes, 1600, 90))
        .await
        .map_err(|_| ERROR)?
        .map_err(|_| ERROR)?;
    drop(permit);
    if result.len() > 600 * 1024 {
        return Err(ERROR.into());
    }
    Ok(result)
}

pub(super) async fn render(code: &str) -> Result<Vec<u8>, String> {
    let _slot = SLOT
        .try_acquire()
        .map_err(|_| "Another simulator preview is already running.")?;
    tokio::time::timeout(Duration::from_secs(150), run(code))
        .await
        .map_err(|_| ERROR)?
}
