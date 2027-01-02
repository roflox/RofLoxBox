//! Looking for a newer release on GitHub, in the background: versions are
//! 0.<number of commits>.0 and releases are tagged v0.<n>.0.
//!
//! A click installs the release: download, check the checksum, unpack, swap
//! the program (on a Mac the whole .app) and start it again once this one
//! quits. A Windows copy put there by the installer runs the new installer
//! instead. Where none of that can be done, the project's page opens.

use crate::lang::{Text, data, file_error, fill, tr};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};

/// Where releases are published.
const LATEST: &str = "https://api.github.com/repos/roflox/RofLoxBox/releases/latest";
/// The project's page, with a download button for each system on top.
pub const DOWNLOAD_PAGE: &str = "https://github.com/roflox/RofLoxBox";

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    /// "0.36.0"
    pub version: String,
    /// The download for this copy, if the release has one with its checksums.
    download: Option<Download>,
}

#[derive(Debug, Clone, PartialEq)]
struct Download {
    name: String,
    file: String,
    sums: String,
}

/// How this copy was put on the computer, which decides how it is replaced.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    MacApp,
    WindowsExe,
    WindowsSetup,
    LinuxExe,
}

impl Kind {
    /// How the release's download for it ends.
    fn ending(self) -> &'static str {
        match self {
            Self::MacApp => "-macos.zip",
            Self::WindowsExe => "-windows-x64.zip",
            Self::WindowsSetup => "-windows-x64-setup.exe",
            Self::LinuxExe if cfg!(target_arch = "aarch64") => "-linux-arm64.tar.gz",
            Self::LinuxExe => "-linux-x86_64.tar.gz",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Install {
    kind: Kind,
    /// The .app on a Mac, else the program.
    path: PathBuf,
}

/// What the last check found.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Newer(Release),
    UpToDate(String),
    Failed(Text),
}

#[derive(Default)]
pub struct UpdateCheck {
    running: Option<Receiver<Result<Release, Text>>>,
    pub outcome: Option<Outcome>,
    /// The newer release the top bar offers (until the user dismisses it).
    pub offer: Option<Release>,
    installing: Option<Receiver<Result<Install, Text>>>,
    /// The new version is ready: started once this one quits.
    installed: Option<Install>,
    /// Installing didn't work: offer the project's page instead.
    install_failed: bool,
}

impl UpdateCheck {
    /// Starts a check unless one is running.
    pub fn start(&mut self) {
        if self.running.is_some() {
            return;
        }
        // Windows keeps a running program's file: an update's leftovers go now.
        if self.installing.is_none() && self.installed.is_none()
            && let Some(here) = running_install()
        {
            let _ = std::fs::remove_dir_all(staging(&here));
        }
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(fetch_latest());
        });
        self.running = Some(rx);
    }

    pub fn checking(&self) -> bool {
        self.running.is_some()
    }

    /// Whether a click can install this release itself.
    pub fn can_install(&self, release: &Release) -> bool {
        !self.install_failed && release.download.is_some() && running_install().is_some()
    }

    pub fn install(&mut self, release: &Release) {
        let (Some(download), Some(here)) = (release.download.clone(), running_install()) else { return };
        if self.installing.is_some() {
            return;
        }
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let result = install(&download, &here);
            if result.is_err() {
                let _ = std::fs::remove_dir_all(staging(&here));
            }
            let _ = tx.send(result.map(|()| here));
        });
        self.installing = Some(rx);
    }

    pub fn installing(&self) -> bool {
        self.installing.is_some()
    }

    pub fn installed(&self) -> bool {
        self.installed.is_some()
    }

    /// Whether the install worked, once it finishes (once).
    pub fn poll_install(&mut self) -> Option<Result<(), Text>> {
        let result = self.installing.as_ref()?.try_recv().ok()?;
        self.installing = None;
        Some(match result {
            Ok(here) => {
                self.installed = Some(here);
                Ok(())
            }
            Err(err) => {
                self.install_failed = true;
                Err(err)
            }
        })
    }

    /// Called as the app quits, after an install. Returns the program to start
    /// where that is left to the caller.
    pub fn relaunch(&self) -> Option<PathBuf> {
        let here = self.installed.as_ref()?;
        match here.kind {
            // A helper waits until this process is gone, removes the old app
            // and opens the new one.
            Kind::MacApp => {
                let script = r#"while kill -0 "$0" 2>/dev/null; do sleep 0.2; done; rm -rf "$1"; open "$2""#;
                let _ = Command::new("/bin/sh")
                    .args(["-c", script, &std::process::id().to_string()])
                    .arg(staging(here))
                    .arg(&here.path)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
                None
            }
            // Through `start`, so Windows can ask for the admin rights it needs.
            Kind::WindowsSetup => {
                let _ = crate::stems::no_window(&mut Command::new("cmd"))
                    .args(["/C", "start", ""])
                    .arg(staging(here).join("setup.exe"))
                    .spawn();
                None
            }
            Kind::WindowsExe | Kind::LinuxExe => Some(here.path.clone()),
        }
    }

    /// The outcome once a check finishes (once).
    pub fn poll(&mut self, current: &str) -> Option<&Outcome> {
        let result = self.running.as_ref()?.try_recv().ok()?;
        self.running = None;
        let outcome = match result {
            Ok(release) if is_newer(&release.version, current) => {
                self.offer = Some(release.clone());
                Outcome::Newer(release)
            }
            Ok(release) => Outcome::UpToDate(release.version),
            Err(err) => Outcome::Failed(err),
        };
        self.outcome = Some(outcome);
        self.outcome.as_ref()
    }
}

/// The latest release, asked of GitHub with curl (macOS, Windows 10 and
/// later, and Linux have it). Only the app's name goes along.
fn fetch_latest() -> Result<Release, Text> {
    let output = crate::stems::no_window(&mut std::process::Command::new("curl"))
        .args(["-fsSL", "--max-time", "10", "-A", crate::APP_NAME])
        .args(["-H", "Accept: application/vnd.github+json", LATEST])
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| fill(tr("needs curl: {}"), &[&crate::lang::file_error(&e)]))?;
    if !output.status.success() {
        return Err(data(String::from_utf8_lossy(&output.stderr).trim().to_owned()));
    }
    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|e| fill(tr("unreadable answer: {}"), &[&data(e.to_string())]))?;
    let tag = json["tag_name"].as_str().ok_or(tr("no release found"))?;
    Ok(Release {
        version: tag.trim_start_matches('v').to_owned(),
        download: running_install().and_then(|here| find_download(&json, here.kind.ending())),
    })
}

/// The download ending in `suffix` and the checksums, listed as
/// `SHA256SUMS.txt` (the release workflow) or `SHA256SUMS-<version>.txt`
/// (publish-release.sh).
fn find_download(json: &serde_json::Value, suffix: &str) -> Option<Download> {
    let find = |wanted: &dyn Fn(&str) -> bool| {
        json["assets"].as_array()?.iter().find_map(|a| {
            let name = a["name"].as_str().filter(|n| wanted(n))?;
            Some((name.to_owned(), a["browser_download_url"].as_str()?.to_owned()))
        })
    };
    let (name, file) = find(&|n| n.ends_with(suffix))?;
    let (_, sums) = find(&|n| n.starts_with("SHA256SUMS") && n.ends_with(".txt"))?;
    Some(Download { name, file, sums })
}

fn running_install() -> Option<Install> {
    let exe = std::env::current_exe().ok()?;
    install_at(&exe, std::env::consts::OS, std::env::var_os("APPIMAGE").is_some())
}

/// What `exe` is part of, if it can be replaced. Not on a Mac's disk image or
/// read-only copy of a fresh download, not in an AppImage, and not a program
/// under another name (a build of one's own).
fn install_at(exe: &Path, os: &str, app_image: bool) -> Option<Install> {
    let name = exe.file_name()?.to_str()?;
    let (kind, path) = match os {
        "macos" => {
            let app = exe.ancestors().nth(3)?;
            let text = app.to_str()?;
            if !text.ends_with(".app") || text.starts_with("/Volumes/") || text.contains("/AppTranslocation/") {
                return None;
            }
            (Kind::MacApp, app)
        }
        "windows" if cfg!(not(target_arch = "aarch64")) && name.eq_ignore_ascii_case("RofLoxBox.exe") => {
            let installed = exe.with_file_name("Uninstall.exe").exists();
            (if installed { Kind::WindowsSetup } else { Kind::WindowsExe }, exe)
        }
        "linux" if !app_image && name == "rofloxbox" => (Kind::LinuxExe, exe),
        _ => return None,
    };
    Some(Install { kind, path: path.to_owned() })
}

/// Beside the program, so that moving it into place is a rename on one disk;
/// an installer only needs somewhere to wait.
fn staging(here: &Install) -> PathBuf {
    match here.kind {
        Kind::WindowsSetup => std::env::temp_dir().join("rofloxbox-update"),
        _ => here.path.with_file_name(".rofloxbox-update"),
    }
}

fn run(command: &mut Command) -> Result<String, Text> {
    let name = command.get_program().to_string_lossy().into_owned();
    let output = crate::stems::no_window(command)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| data(format!("{name}: {e}")))?;
    if !output.status.success() {
        return Err(data(format!("{name}: {}", String::from_utf8_lossy(&output.stderr).trim())));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn download(url: &str, to: &Path) -> Result<(), Text> {
    run(Command::new("curl")
        .args(["-fsSL", "--proto", "=https", "--max-time", "600", "-A", crate::APP_NAME, "-o"])
        .arg(to)
        .arg(url))
    .map(drop)
}

/// The checksum listed for `name` in `shasum`'s "<hash>  <name>" lines.
fn listed_sum<'a>(sums: &'a str, name: &str) -> Option<&'a str> {
    sums.lines().find_map(|line| {
        let (sum, file) = line.split_once(char::is_whitespace)?;
        (file.trim_start().trim_start_matches('*') == name).then_some(sum)
    })
}

/// The SHA-256 in what `shasum`, `sha256sum` or Windows' `certutil` print
/// (older Windows puts spaces between the bytes).
fn printed_sum(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let first = line.split_whitespace().next()?.to_owned();
        let all: String = line.split_whitespace().collect();
        [first, all].into_iter().find(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    })
}

fn sum_of(file: &Path) -> Result<Option<String>, Text> {
    let output = match std::env::consts::OS {
        "windows" => run(Command::new("certutil").arg("-hashfile").arg(file).arg("SHA256"))?,
        "linux" => run(Command::new("sha256sum").arg(file))?,
        _ => run(Command::new("shasum").args(["-a", "256"]).arg(file))?,
    };
    Ok(printed_sum(&output))
}

/// Downloads and checks the release, then makes it ready (until the last step
/// the installed copy is untouched).
fn install(release: &Download, here: &Install) -> Result<(), Text> {
    let dir = staging(here);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| fill(tr("can't write to {}: {}"), &[&dir.display(), &file_error(&e)]))?;
    let setup = here.kind == Kind::WindowsSetup;
    let file = dir.join(if setup { "setup.exe" } else { "update.archive" });
    let sums = dir.join("sums.txt");
    download(&release.file, &file)?;
    download(&release.sums, &sums)?;
    let sums = std::fs::read_to_string(&sums).map_err(|e| file_error(&e))?;
    let hash = sum_of(&file)?.unwrap_or_default();
    if !listed_sum(&sums, &release.name).is_some_and(|sum| sum.eq_ignore_ascii_case(&hash)) {
        return Err(tr("the download doesn't match its checksum"));
    }
    match here.kind {
        Kind::MacApp => replace_app(&file, &dir, &here.path),
        Kind::WindowsExe => replace_program(&file, &dir, &here.path, "RofLoxBox.exe", b"MZ"),
        Kind::LinuxExe => replace_program(&file, &dir, &here.path, "usr/bin/rofloxbox", b"\x7fELF"),
        Kind::WindowsSetup => Ok(()),
    }
}

/// Unpacks `archive` in `dir` and swaps the program named `inside` in it for
/// `program`, if it starts as one for this system does.
fn replace_program(archive: &Path, dir: &Path, program: &Path, inside: &str, start: &[u8]) -> Result<(), Text> {
    // Windows 10's tar reads zip files too.
    run(Command::new("tar").arg("-xf").arg(archive).arg("-C").arg(dir))?;
    let new = dir.join(inside);
    let bytes = std::fs::read(&new).map_err(|_| tr("no app in the download"))?;
    if !bytes.starts_with(start) {
        return Err(tr("the download isn't a program for this system"));
    }
    swap(&new, program, &dir.join("old"))
}

/// Unpacks `zip` in `dir` and swaps the app in it for `app`, if it is the
/// same app and runs on this Mac.
fn replace_app(zip: &Path, dir: &Path, app: &Path) -> Result<(), Text> {
    run(Command::new("ditto").args(["-x", "-k"]).arg(zip).arg(dir))?;
    let new = std::fs::read_dir(dir)
        .map_err(|e| file_error(&e))?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .find(|path| path.extension().is_some_and(|e| e == "app"))
        .ok_or(tr("no app in the download"))?;
    run(Command::new("codesign").args(["--verify", "--strict"]).arg(&new))?;
    let value = |app: &Path, key: &str| {
        run(Command::new("plutil").args(["-extract", key, "raw"]).arg(app.join("Contents/Info.plist")))
    };
    if value(&new, "CFBundleIdentifier")? != value(app, "CFBundleIdentifier")? {
        return Err(tr("the download is a different app"));
    }
    let program = new.join("Contents/MacOS").join(value(&new, "CFBundleExecutable")?);
    let archs = run(Command::new("lipo").arg("-archs").arg(program))?;
    let mine = if cfg!(target_arch = "aarch64") { "arm64" } else { "x86_64" };
    if !archs.split_whitespace().any(|a| a == mine) {
        return Err(tr("the download doesn't run on this Mac"));
    }
    swap(&new, app, &dir.join("old.app"))
}

/// `new` takes `app`'s place, `app` moves to `old`; on failure `app` stays.
fn swap(new: &Path, app: &Path, old: &Path) -> Result<(), Text> {
    std::fs::rename(app, old).map_err(|e| fill(tr("can't move the old app: {}"), &[&file_error(&e)]))?;
    std::fs::rename(new, app).map_err(|e| {
        let _ = std::fs::rename(old, app);
        fill(tr("can't put the new app in place: {}"), &[&file_error(&e)])
    })
}

/// The commit count in a version: 0.<n>.0, or 0.<n>.0-dev (what an
/// uncommitted build will become).
fn number(version: &str) -> Option<u64> {
    version.trim_start_matches('v').split('.').nth(1)?.parse().ok()
}

/// Whether `latest` is newer than `current`.
pub fn is_newer(latest: &str, current: &str) -> bool {
    match (number(latest), number(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_commit_count() {
        assert!(is_newer("0.36.0", "0.35.0"));
        assert!(is_newer("v0.100.0", "0.99.0"));
        assert!(!is_newer("0.35.0", "0.35.0"));
        // A -dev build is the version it will become.
        assert!(!is_newer("0.36.0", "0.36.0-dev"));
        assert!(is_newer("0.37.0", "0.36.0-dev"));
        assert!(!is_newer("garbage", "0.1.0"));
    }

    #[test]
    fn finds_the_download_and_its_checksum() {
        let asset = |n: &str| serde_json::json!({"name": n, "browser_download_url": format!("https://x/{n}")});
        let mut json = serde_json::json!({"assets": [
            asset("RofLoxBox-0.47.0-macos.dmg"), asset("RofLoxBox-0.47.0-macos.zip")]});
        // Without checksums there is nothing to install.
        assert_eq!(find_download(&json, "-macos.zip"), None);
        json["assets"].as_array_mut().unwrap().push(asset("SHA256SUMS-0.47.0.txt"));
        assert_eq!(find_download(&json, "-macos.zip").unwrap().name, "RofLoxBox-0.47.0-macos.zip");
        assert_eq!(find_download(&json, "-windows-x64.zip"), None);
        let sums = "aaa  RofLoxBox-0.47.0-macos.dmg\nbbb  RofLoxBox-0.47.0-macos.zip\n";
        assert_eq!(listed_sum(sums, "RofLoxBox-0.47.0-macos.zip"), Some("bbb"));
        assert_eq!(listed_sum(sums, "other.zip"), None);
    }

    #[test]
    fn a_failed_swap_keeps_the_app() {
        let dir = std::env::temp_dir().join(format!("rofloxbox-swap-{}", std::process::id()));
        let (app, new, old) = (dir.join("a.app"), dir.join("new.app"), dir.join("old.app"));
        std::fs::create_dir_all(&app).unwrap();
        assert!(swap(&new, &app, &old).is_err());
        assert!(app.is_dir() && !old.exists());
        std::fs::create_dir(&new).unwrap();
        swap(&new, &app, &old).unwrap();
        assert!(app.is_dir() && old.is_dir() && !new.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The whole unpack, check and swap on throwaway apps (no download).
    #[cfg(target_os = "macos")]
    #[test]
    fn replaces_an_app_from_a_zip() {
        let dir = std::env::temp_dir().join(format!("rofloxbox-replace-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let make = |at: &Path, id: &str, version: &str| {
            let macos = at.join("Contents/MacOS");
            std::fs::create_dir_all(&macos).unwrap();
            // This test program: built for this Mac (system tools are arm64e).
            std::fs::copy(std::env::current_exe().unwrap(), macos.join("x")).unwrap();
            let plist = format!(
                "<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{id}</string>\
                 <key>CFBundleExecutable</key><string>x</string>\
                 <key>CFBundleVersion</key><string>{version}</string></dict></plist>"
            );
            std::fs::write(at.join("Contents/Info.plist"), plist).unwrap();
            run(Command::new("codesign").args(["--force", "--sign", "-"]).arg(at)).unwrap();
        };
        let app = dir.join("Test.app");
        make(&app, "test.app", "1");
        for (id, works) in [("other.app", false), ("test.app", true)] {
            let case = dir.join(if works { "good" } else { "bad" });
            let new = case.join("Test.app");
            make(&new, id, "2");
            let zip = case.join("new.zip");
            run(Command::new("ditto").args(["-c", "-k", "--keepParent"]).arg(&new).arg(&zip)).unwrap();
            let staging = case.join("staging");
            std::fs::create_dir_all(&staging).unwrap();
            let done = replace_app(&zip, &staging, &app); assert_eq!(done.is_ok(), works, "{done:?}");
            let plist = std::fs::read_to_string(app.join("Contents/Info.plist")).unwrap();
            assert_eq!(plist.contains("<string>2</string>"), works);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn knows_how_this_copy_was_installed() {
        let kind = |exe: &str, os, app_image| install_at(Path::new(exe), os, app_image).map(|i| i.kind);
        assert_eq!(kind("/Applications/RofLoxBox.app/Contents/MacOS/RofLoxBox", "macos", false), Some(Kind::MacApp));
        assert_eq!(kind("/Volumes/x/RofLoxBox.app/Contents/MacOS/RofLoxBox", "macos", false), None);
        assert_eq!(kind("/home/dj/bin/rofloxbox", "linux", false), Some(Kind::LinuxExe));
        assert_eq!(kind("/tmp/.mount/usr/bin/rofloxbox", "linux", true), None);
        // One's own build is left alone.
        assert_eq!(kind("/src/target/release/rofloxbox-app", "linux", false), None);

        if cfg!(not(target_arch = "aarch64")) {
            assert_eq!(kind("/dj/RofLoxBox.exe", "windows", false), Some(Kind::WindowsExe));
        }
    }

    #[test]
    fn reads_the_checksum_each_system_prints() {
        let sum = "ab".repeat(32);
        assert_eq!(printed_sum(&format!("{sum}  file")), Some(sum.clone()));
        let spaced = "ab ".repeat(32);
        let certutil = format!("SHA256 hash of C:\\file:\r\n{spaced}\r\nCertUtil: done");
        assert_eq!(printed_sum(&certutil), Some(sum));
        assert_eq!(printed_sum("no such file"), None);
    }

    /// The Windows and Linux unpack and swap, on a pretend program (the Mac's
    /// tar reads both kinds of archive, as the ones there do for theirs).
    #[cfg(target_os = "macos")]
    #[test]
    fn replaces_a_program_from_an_archive() {
        let dir = std::env::temp_dir().join(format!("rofloxbox-program-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (case, name, inside, start, archive) in [
            ("win", "RofLoxBox.exe", "RofLoxBox.exe", &b"MZ"[..], "new.zip"),
            ("linux", "rofloxbox", "usr/bin/rofloxbox", &b"\x7fELF"[..], "new.tar.gz"),
        ] {
            let (from, staging) = (dir.join(case).join("from"), dir.join(case).join("staging"));
            let program = dir.join(case).join(name);
            std::fs::create_dir_all(from.join(inside).parent().unwrap()).unwrap();
            std::fs::create_dir_all(&staging).unwrap();
            std::fs::write(&program, "old").unwrap();
            let pack = |contents: &[u8]| {
                std::fs::write(from.join(inside), contents).unwrap();
                let archive = dir.join(case).join(archive);
                run(Command::new("tar").arg("-a").arg("-cf").arg(&archive).arg("-C").arg(&from).arg(inside)).unwrap();
                archive
            };
            let wrong = replace_program(&pack(b"a web page"), &staging, &program, inside, start);
            assert!(wrong.is_err());
            assert_eq!(std::fs::read(&program).unwrap(), b"old");
            let new = [start, b" new"].concat();
            replace_program(&pack(&new), &staging, &program, inside, start).unwrap();
            assert_eq!(std::fs::read(&program).unwrap(), new);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
