//! Installing a built-in stems model with one click, nothing from Meta
//! redistributed: the app has the network in its own code (written after
//! Demucs's MIT-licensed code, see [`super::demucs`]), and downloads the
//! weights from Meta's own server when asked, as Demucs itself does. They
//! are downloaded with curl (macOS, Windows 10 and later, and Linux have
//! it) and checked against the hashes below. The model's `model.toml` is
//! written last, so a model shows up only once everything it needs is
//! there.

use crate::lang::{Msg, Text, data, fill, keep, msg, tr};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use super::{MODEL_FILE, no_window};

/// Where Meta publishes the weights (Demucs's own list of them);
/// `ROFLOXBOX_WEIGHTS_URL` names another place, such as a `file://` folder.
const META_URL: &str = "https://dl.fbaipublicfiles.com/demucs/hybrid_transformer";

fn weights_url() -> String {
    std::env::var("ROFLOXBOX_WEIGHTS_URL").unwrap_or_else(|_| META_URL.to_owned())
}

/// A file to download: its name, size and SHA-256.
struct Remote {
    name: &'static str,
    bytes: u64,
    sha256: &'static str,
}

/// A model that runs in the app, ready to download.
pub struct BuiltIn {
    pub id: &'static str,
    /// As its `model.toml` names it.
    pub name: &'static str,
    pub stems: &'static [&'static str],
    /// Shown beside it before it is downloaded.
    pub about: Option<Msg>,
    /// Meta's checkpoints, one per network.
    networks: &'static [Remote],
    toml: &'static str,
}

impl BuiltIn {
    /// Megabytes to download from Meta.
    pub fn megabytes(&self) -> u64 {
        self.networks.iter().map(|n| n.bytes).sum::<u64>() / 1_000_000
    }
}

const fn ft(name: &'static str, sha256: &'static str) -> Remote {
    Remote { name, bytes: 84_141_271, sha256 }
}

pub static BUILT_IN: [BuiltIn; 3] = [
    BuiltIn {
        id: "built-in-htdemucs",
        name: "Demucs htdemucs",
        stems: &["drums", "bass", "other", "vocals"],
        about: None,
        networks: &[Remote {
            name: "955717e8-8726e21a.th",
            bytes: 84_141_911,
            sha256: "8726e21a993978c7ba086d3872e7608d7d5bfca646ca4aca459ffda844faa8b4",
        }],
        toml: r#"name = "Demucs htdemucs"
stems = ["drums", "bass", "other", "vocals"]
engine = "demucs"
networks = [{ file = "955717e8-8726e21a.th" }]
"#,
    },
    BuiltIn {
        id: "built-in-htdemucs-6s",
        name: "Demucs htdemucs_6s",
        stems: &["drums", "bass", "other", "vocals", "guitar", "piano"],
        about: None,
        networks: &[Remote {
            name: "5c90dfd2-34c22ccb.th",
            bytes: 54_996_327,
            sha256: "34c22ccb381c6f9fdbf324f04e1e2fe21aaaf293f5ded163a162697ff9a02ddd",
        }],
        toml: r#"name = "Demucs htdemucs_6s"
stems = ["drums", "bass", "other", "vocals", "guitar", "piano"]
engine = "demucs"
networks = [{ file = "5c90dfd2-34c22ccb.th" }]
"#,
    },
    BuiltIn {
        id: "built-in-htdemucs-ft",
        name: "Demucs htdemucs_ft",
        stems: &["drums", "bass", "other", "vocals"],
        about: Some(msg("better, 4× slower")),
        networks: &[
            ft(
                "f7e0c4bc-ba3fe64a.th",
                "ba3fe64ae8ef66ac9a4857222ce48efbdc5eb3ad375cb79dd13debee5aaa4066",
            ),
            ft(
                "d12395a8-e57c48e6.th",
                "e57c48e6b0e38af4f7118d7bd08c49f0a0c0edf7d09143bdd902ea0d237303e6",
            ),
            ft(
                "92cfc3b6-ef3bcb9c.th",
                "ef3bcb9c8b40d14ae5d51b6db2587339cc12c6b77c0be151ce6d69002e087bf2",
            ),
            ft(
                "04573f0d-f3cf25b2.th",
                "f3cf25b222c4eed7cd49dd8b2c9597d50c18bd154090f7b919cfa5f93cf22c49",
            ),
        ],
        // A bag: each network makes one stem.
        toml: r#"name = "Demucs htdemucs_ft"
stems = ["drums", "bass", "other", "vocals"]
engine = "demucs"
networks = [
    { file = "f7e0c4bc-ba3fe64a.th", weights = [1, 0, 0, 0] },
    { file = "d12395a8-e57c48e6.th", weights = [0, 1, 0, 0] },
    { file = "92cfc3b6-ef3bcb9c.th", weights = [0, 0, 1, 0] },
    { file = "04573f0d-f3cf25b2.th", weights = [0, 0, 0, 1] },
]
"#,
    },
];

/// A download in progress, on a thread of its own.
pub struct Download {
    pub id: &'static str,
    done: Arc<AtomicU64>,
    total: u64,
    stop: Arc<AtomicBool>,
    result: Arc<Mutex<Option<Result<(), Text>>>>,
}

impl Download {
    /// Starts installing `model` into the models folder `models`.
    pub fn start(model: &'static BuiltIn, models: PathBuf) -> Self {
        let total = model.networks.iter().map(|n| n.bytes).sum::<u64>();
        let done = Arc::new(AtomicU64::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let result = Arc::new(Mutex::new(None));
        let (d, s, r) = (done.clone(), stop.clone(), result.clone());
        std::thread::Builder::new()
            .name("stems download".into())
            .spawn(move || {
                let outcome = install(model, &models, &d, &s).map_err(|e| crate::lang::why(&e));
                if let Ok(mut r) = r.lock() {
                    *r = Some(outcome);
                }
            })
            .expect("starting the download thread");
        Self { id: model.id, done, total, stop, result }
    }

    /// The share downloaded, 0 to 1.
    pub fn progress(&self) -> f32 {
        (self.done.load(Ordering::Relaxed) as f64 / self.total.max(1) as f64).min(1.0) as f32
    }

    /// `Some` once finished: done, or why not.
    pub fn finished(&self) -> Option<Result<(), Text>> {
        self.result.lock().ok()?.clone()
    }

    pub fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn install(model: &BuiltIn, models: &Path, done: &AtomicU64, stop: &AtomicBool) -> Result<()> {
    let dir = models.join(model.id);
    std::fs::create_dir_all(&dir).with_context(|| fill(tr("creating {}"), &[&dir.display()]))?;
    for network in model.networks {
        let file = dir.join(network.name);
        let before = done.load(Ordering::Relaxed);
        if !(file.is_file() && sha256_file(&file)? == network.sha256) {
            let url = format!("{}/{}", weights_url(), network.name);
            fetch(&url, network, &file, done, stop)?;
        }
        done.store(before + network.bytes, Ordering::Relaxed);
    }
    let toml = dir.join(MODEL_FILE);
    std::fs::write(&toml, model.toml).with_context(|| fill(tr("writing {}"), &[&toml.display()]))
}

/// Downloads `url` to `to` (by way of a `.part` file), counting its bytes
/// into `done`, and checks it is the file expected.
fn fetch(url: &str, remote: &Remote, to: &Path, done: &AtomicU64, stop: &AtomicBool) -> Result<()> {
    let part = to.with_extension("part");
    let _ = std::fs::remove_file(&part);
    let start = done.load(Ordering::Relaxed);
    let mut child: Child = no_window(&mut Command::new("curl"))
        .args(["-fsSL", "--retry", "3", "-A", crate::APP_NAME, "-o"])
        .arg(&part)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context(tr("downloading needs curl"))?;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(&part);
            bail!(keep!("stopped"));
        }
        let bytes = std::fs::metadata(&part).map_or(0, |m| m.len());
        done.store(start + bytes.min(remote.bytes), Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(200));
    };
    if !status.success() {
        let mut error = String::new();
        if let Some(mut stderr) = child.stderr.take() {
            use std::io::Read;
            let _ = stderr.read_to_string(&mut error);
        }
        let _ = std::fs::remove_file(&part);
        if error.contains("404") {
            bail!(fill(tr("{} is no longer where it was published ({})"), &[&keep!("{}", remote.name), &data(url.to_owned())]));
        }
        bail!(fill(tr("downloading {}: {}"), &[&keep!("{}", remote.name), &data(error.trim().to_owned())]));
    }
    let hash = sha256_file(&part)?;
    if hash != remote.sha256 {
        let _ = std::fs::remove_file(&part);
        bail!(fill(tr("{} did not arrive whole (its checksum is wrong); try again"), &[&keep!("{}", remote.name)]));
    }
    std::fs::rename(&part, to).with_context(|| fill(tr("keeping {}"), &[&to.display()]))?;
    done.store(start + remote.bytes, Ordering::Relaxed);
    Ok(())
}

/// A file's SHA-256, as lowercase hex.
fn sha256_file(path: &Path) -> Result<String> {
    use std::io::Read;
    let mut file =
        std::fs::File::open(path).with_context(|| fill(tr("opening {}"), &[&path.display()]))?;
    let mut hasher = Sha256::default();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hasher.finish().iter().map(|b| format!("{b:02x}")).collect())
}

/// SHA-256 (FIPS 180-4), for checking downloads.
struct Sha256 {
    state: [u32; 8],
    block: [u8; 64],
    filled: usize,
    length: u64,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            block: [0; 64],
            filled: 0,
            length: 0,
        }
    }
}

impl Sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    fn update(&mut self, mut data: &[u8]) {
        self.length += data.len() as u64;
        while !data.is_empty() {
            let take = (64 - self.filled).min(data.len());
            self.block[self.filled..self.filled + take].copy_from_slice(&data[..take]);
            self.filled += take;
            data = &data[take..];
            if self.filled == 64 {
                self.compress();
                self.filled = 0;
            }
        }
    }

    fn finish(mut self) -> [u8; 32] {
        let bits = self.length.wrapping_mul(8);
        self.update(&[0x80]);
        while self.filled != 56 {
            self.update(&[0]);
        }
        self.update(&bits.to_be_bytes());
        let mut out = [0u8; 32];
        for (chunk, word) in out.chunks_mut(4).zip(self.state) {
            chunk.copy_from_slice(&word.to_be_bytes());
        }
        out
    }

    fn compress(&mut self) {
        let mut w = [0u32; 64];
        for (i, word) in self.block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for (k, w) in Self::K.iter().zip(w) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(*k).wrapping_add(w);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            (h, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(t2));
        }
        for (s, v) in self.state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *s = s.wrapping_add(v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(data: &[u8]) -> String {
        let mut h = Sha256::default();
        h.update(data);
        h.finish().iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn sha256_matches_the_standard_vectors() {
        assert_eq!(hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(
            hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            hex(&vec![b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    /// Installs htdemucs, its weights from `ROFLOXBOX_WEIGHTS_URL` (else
    /// Meta), into `ROFLOXBOX_DATA_DIR`, then separates
    /// `ROFLOXBOX_TEST_WAV` with it as the app would.
    #[test]
    #[ignore = "downloads a model"]
    fn installs_and_runs_a_model() -> Result<()> {
        let models = crate::stems::models_dir();
        let download = Download::start(&BUILT_IN[0], models.clone());
        let outcome = loop {
            if let Some(outcome) = download.finished() {
                break outcome;
            }
            std::thread::sleep(Duration::from_millis(500));
        };
        outcome.map_err(|e| anyhow::anyhow!(e))?;
        let (found, errors) = crate::stems::load_models(&models);
        assert!(errors.is_empty(), "{errors:?}");
        let model = found.iter().find(|m| m.id == BUILT_IN[0].id).expect("installed");
        assert!(model.built_in());
        let wav = PathBuf::from(std::env::var("ROFLOXBOX_TEST_WAV")?);
        let out = models.join("test-output");
        let stems = super::super::run_built_in(model, &wav, &out, &|_| {})?;
        assert_eq!(stems.len(), 4);
        Ok(())
    }

    #[test]
    fn every_built_in_model_reads() {
        for model in &BUILT_IN {
            let file: super::super::ModelFile = toml::from_str(model.toml).expect(model.id);
            assert_eq!(file.networks.len(), model.networks.len(), "{}", model.id);
            assert_eq!(file.name, model.name);
            assert_eq!(file.stems, model.stems);
        }
    }
}
