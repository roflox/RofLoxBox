//! The version, worked out like scripts/version.sh, as `ROFLOXBOX_VERSION`:
//! 0.<commits that change the app>.0 (with uncommitted changes to it:
//! 0.<n + 1>.0-dev). Windows: puts the app icon into the .exe, for
//! Explorer, shortcuts and the taskbar. Needs a resource compiler (Visual
//! Studio's rc.exe, or llvm-rc); without one the .exe builds without it.

#[path = "build/texts.rs"]
mod texts;

use std::path::Path;
use std::process::Command;

fn main() {
    version();
    check_tours();
    check_whats_new();
    texts::check();
    languages();
    default_language();
    let ico = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/icons/RofLoxBox.ico");
    println!("cargo:rerun-if-changed={}", ico.display());
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let ico = ico.canonicalize().expect("packaging/icons/RofLoxBox.ico");
    let rc = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("icon.rc");
    let path = ico.display().to_string().replace('\\', "/");
    std::fs::write(&rc, format!("1 ICON \"{path}\"\n")).expect("writing icon.rc");
    if let Err(err) = embed_resource::compile(&rc, embed_resource::NONE).manifest_optional() {
        println!("cargo:warning=no icon in the .exe: {err}");
    }
}

/// The commits made before docs-only ones kept the version, all counted
/// (as in scripts/version.sh).
const EARLIER_DOCS_ONLY: u64 = 3;

/// A new commit moves the branch's ref (or packed-refs), so the count is
/// worked out again then; a changed source or staging (the index) can make
/// the build -dev or not. Documentation and repository settings
/// (scripts/not-the-app.txt) count for neither.
fn version() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let git = root.join(".git");
    println!("cargo:rerun-if-changed={}", git.join("HEAD").display());
    println!("cargo:rerun-if-changed={}", git.join("packed-refs").display());
    println!("cargo:rerun-if-changed={}", git.join("index").display());
    for watched in ["crates", "scripts", "packaging", "Cargo.toml", "Cargo.lock"] {
        println!("cargo:rerun-if-changed={}", root.join(watched).display());
    }
    if let Ok(head) = std::fs::read_to_string(git.join("HEAD"))
        && let Some(branch) = head.trim().strip_prefix("ref: ")
    {
        println!("cargo:rerun-if-changed={}", git.join(branch).display());
    }
    // The app's paths: everything but those listed.
    let listed = std::fs::read_to_string(root.join("scripts/not-the-app.txt")).unwrap_or_default();
    let mut paths = vec![".".to_owned()];
    paths.extend(
        listed
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| format!(":(exclude){l}")),
    );
    let count = Command::new("git")
        .args(["rev-list", "--count", "HEAD", "--"])
        .args(&paths)
        .current_dir(&root)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    // Changes to tracked files not committed yet: the version to come.
    let dirty = Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=no", "--"])
        .args(&paths)
        .current_dir(&root)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .is_some_and(|o| !o.stdout.is_empty());
    let count = count.and_then(|c| c.parse::<u64>().ok()).map(|c| c + EARLIER_DOCS_ONLY);
    let version = match count {
        Some(count) if dirty => format!("0.{}.0-dev", count + 1),
        Some(count) => format!("0.{count}.0"),
        None => env!("CARGO_PKG_VERSION").to_owned(),
    };
    println!("cargo:rustc-env=ROFLOXBOX_VERSION={version}");
}

/// Lists the files for each language for the app to build in: its texts
/// (`languages/*.toml`, for `lang.rs`) and What's new (`whats-new/*.toml`,
/// for `whats_new.rs`). A file added there is a language added.
fn languages() {
    for (folder, list_name) in [("languages", "languages.rs"), ("whats-new", "whats-new.rs")] {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(folder);
        println!("cargo:rerun-if-changed={}", dir.display());
        let mut list = String::from("&[\n");
        for (code, path) in language_files(&dir) {
            list.push_str(&format!("({code:?}, include_str!({:?})),\n", path.display().to_string()));
        }
        list.push_str("]\n");
        let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join(list_name);
        std::fs::write(out, list).unwrap_or_else(|e| panic!("writing {list_name}: {e}"));
    }
}

/// The `.toml` files in `dir`, each with the language it is named by.
fn language_files(dir: &Path) -> Vec<(String, std::path::PathBuf)> {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    let mut files: Vec<_> = files
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .map(|p| (p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), p))
        .collect();
    files.sort();
    files
}

fn default_language() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    println!("cargo:rerun-if-env-changed=GITHUB_REPOSITORY");
    println!("cargo:rerun-if-changed={}", root.join(".git/config").display());
    let origin = std::env::var("GITHUB_REPOSITORY").ok().or_else(|| {
        let git = Command::new("git").args(["remote", "get-url", "origin"]).current_dir(&root).output().ok()?;
        git.status.success().then(|| String::from_utf8_lossy(&git.stdout).into_owned())
    });
    let home = origin.is_none_or(|o| o.trim().is_empty() || o.to_lowercase().contains("roflox/"));
    println!("cargo:rustc-env=ROFLOXBOX_LANGUAGE={}", if home { "en" } else { "cs" });
}

/// Fails the build when a guided tour (`tours/*.toml`) would not work: a
/// step pointing at a target no widget carries (`.tour(Target::…)`), an
/// unknown condition or Settings page, a tour not shipped (missing from
/// `tour.rs`'s list), no steps, or two tours with one id.
fn check_tours() {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let tours = crate_dir.join("tours");
    let src = crate_dir.join("src");
    println!("cargo:rerun-if-changed={}", tours.display());
    println!("cargo:rerun-if-changed={}", src.display());
    let read = |path: &Path| std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let tour_rs = read(&src.join("tour.rs"));
    let prefs_rs = read(&src.join("prefs_view.rs"));
    let targets = enum_variants(&tour_rs, "pub enum Target");
    let conditions = enum_variants(&tour_rs, "pub enum Condition");
    let pages = enum_variants(&prefs_rs, "pub enum PrefsTab");
    // Targets some widget carries: named outside tour.rs; the Settings
    // tabs all through `Target::prefs_tab`.
    let mut placed = std::collections::HashSet::new();
    let mut files = vec![src.clone()];
    while let Some(path) = files.pop() {
        if path.is_dir() {
            files.extend(std::fs::read_dir(&path).into_iter().flatten().flatten().map(|e| e.path()));
        } else if path.extension().is_some_and(|x| x == "rs") && path.file_name() != Some("tour.rs".as_ref()) {
            let text = read(&path);
            let mut rest = text.as_str();
            while let Some(at) = rest.find("Target::") {
                let before = rest[..at].chars().next_back();
                let name: String = rest[at + 8..].chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                if before.is_none_or(|c| !(c.is_alphanumeric() || c == '_')) {
                    if name == "prefs_tab" {
                        placed.extend(pages.iter().map(|p| format!("Prefs{p}")));
                    } else {
                        placed.insert(name);
                    }
                }
                rest = &rest[at + 8..];
            }
        }
    }
    let mut problems = Vec::new();
    let mut ids = std::collections::HashMap::new();
    let mut names: Vec<_> = std::fs::read_dir(&tours)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    names.sort();
    for path in names {
        let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let mut problem = |what: String| problems.push(format!("tours/{file}: {what}"));
        if !tour_rs.contains(&format!("\"{file}\"")) {
            problem("not in tour.rs's BUILT_IN list, so it would not ship".into());
        }
        let tour: toml::Table = match read(&path).parse() {
            Ok(t) => t,
            Err(e) => {
                problem(e.to_string());
                continue;
            }
        };
        match tour.get("id").and_then(|v| v.as_str()) {
            Some(id) => {
                if let Some(other) = ids.insert(id.to_owned(), file.clone()) {
                    problem(format!("id \"{id}\" is also {other}'s"));
                }
            }
            None => problem("no id".into()),
        }
        if tour.get("name").and_then(|v| v.as_str()).is_none() {
            problem("no name".into());
        }
        let check_conditions = |list: Option<&toml::Value>, key: &str, problem: &mut dyn FnMut(String)| {
            for condition in list.and_then(|v| v.as_array()).into_iter().flatten() {
                let (name, page) = match condition {
                    toml::Value::String(name) => (name.clone(), None),
                    toml::Value::Table(t) => match t.iter().next() {
                        Some((name, page)) => (name.clone(), page.as_str().map(str::to_owned)),
                        None => (String::new(), None),
                    },
                    _ => (String::new(), None),
                };
                if !conditions.contains(&pascal(&name)) {
                    problem(format!("{key}: no condition \"{name}\""));
                }
                if let Some(page) = page
                    && !pages.contains(&pascal(&page))
                {
                    problem(format!("{key}: no Settings page \"{page}\""));
                }
            }
        };
        check_conditions(tour.get("start-when"), "start-when", &mut problem);
        let steps = tour.get("step").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        if steps.is_empty() {
            problem("no [[step]]".into());
        }
        for (i, step) in steps.iter().enumerate() {
            let n = i + 1;
            let target = step.get("target").and_then(|v| v.as_str()).unwrap_or_default();
            let variant = pascal(target);
            if !targets.contains(&variant) {
                problem(format!("step {n}: no target \"{target}\""));
            } else if !placed.contains(&variant) {
                problem(format!("step {n}: no widget carries the target \"{target}\" (.tour(Target::{variant}))"));
            }
            check_conditions(step.get("when"), &format!("step {n} when"), &mut problem);
            check_conditions(step.get("wait"), &format!("step {n} wait"), &mut problem);
            if let Some(page) = step.get("action").and_then(|a| a.get("open-prefs")).and_then(|v| v.as_str())
                && !pages.contains(&pascal(page))
            {
                problem(format!("step {n}: no Settings page \"{page}\" to open"));
            }
        }
    }
    if !problems.is_empty() {
        panic!("guided tours that would not work:\n  {}", problems.join("\n  "));
    }
}

/// Keeps What's new (`whats-new/*.toml`, a file for each language) short, so
/// that it gets read.
fn check_whats_new() {
    const RELEASES: usize = 6;
    const ITEMS: usize = 5;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("whats-new");
    let mut problems = Vec::new();
    let mut numbers = std::collections::BTreeMap::new();
    for (code, path) in language_files(&dir) {
        // Other languages take more room than English.
        let longest = if code == "en" { 90 } else { 120 };
        let mut problem = |what: String| problems.push(format!("{code}.toml: {what}"));
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let file: toml::Table = text.parse().unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let releases = file.get("version").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        if releases.len() > RELEASES {
            problem(format!("{} releases: keep the {RELEASES} newest", releases.len()));
        }
        let (mut before, mut all) = (i64::MAX, 0);
        for release in &releases {
            let number = release.get("number").and_then(|n| n.as_integer()).unwrap_or(0);
            if number <= 0 || number >= before {
                problem(format!("number {number}: each release needs one, newest first"));
            }
            before = number;
            numbers.entry(code.clone()).or_insert_with(Vec::new).push(number);
            let items = release.get("items").and_then(|i| i.as_array()).cloned().unwrap_or_default();
            if items.is_empty() || items.len() > ITEMS {
                problem(format!("{number} has {} items: 1 to {ITEMS}, join or drop some", items.len()));
            }
            all += items.len();
            for item in items.iter().filter_map(|i| i.as_str()) {
                if item.contains('→') {
                    problem(format!("{number}: the font has no →, use >: {item:?}"));
                }
                let length = item.chars().count();
                if length > longest {
                    problem(format!("{number}: {length} characters, {longest} at most: {item:?}"));
                }
            }
        }
        // scripts/whats-new.sh reads it line by line.
        if text.lines().filter(|l| l.starts_with("    \"")).count() != all {
            problem("each item goes on a line of its own, after four spaces".into());
        }
    }
    let english = numbers.get("en").cloned().unwrap_or_default();
    for (code, own) in &numbers {
        for number in own.iter().filter(|n| !english.contains(n)) {
            problems.push(format!("{code}.toml: {number} is not in en.toml"));
        }
    }
    if !problems.is_empty() {
        panic!("whats-new:\n  {}", problems.join("\n  "));
    }
}

/// The variants of the enum starting `header` in `source`.
fn enum_variants(source: &str, header: &str) -> Vec<String> {
    let start = source.find(header).unwrap_or_else(|| panic!("no `{header}`"));
    let body = &source[start..];
    let body = &body[body.find('{').expect("enum body") + 1..body.find("\n}").expect("enum end")];
    body.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("//") && !l.starts_with('#'))
        .map(|l| l.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect::<String>())
        .filter(|name| !name.is_empty())
        .collect()
}

/// "prefs-audio" → "PrefsAudio".
fn pascal(kebab: &str) -> String {
    kebab
        .split('-')
        .map(|part| {
            let mut chars = part.chars();
            chars.next().map(|c| c.to_uppercase().chain(chars).collect::<String>()).unwrap_or_default()
        })
        .collect()
}
