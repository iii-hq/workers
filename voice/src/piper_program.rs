//! The program that Piper's voices need.
//!
//! One that somebody installed (`tts.piper.command`) comes first and reads every
//! voice. Where there is none, Voice can bring the last one its authors built
//! for Linux: from their release, after a yes to its size, checked against a
//! hash kept here. It is a separate program that Voice starts and never links,
//! and nothing of it is in Voice's own files: it carries espeak-ng, which is
//! GPL-3.0-or-later (THIRD_PARTY_NOTICES.md).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use crate::address::program_missing;
use crate::config::{PIPER_COMMAND, WorkerConfig};
use crate::memory;
use crate::models::{self, ModelKind, ModelSpec, ProgressSink};
use crate::problem::{Problem, Side, WayOut};

/// Its place among the parts of a download.
pub const PART: &str = "piper-program";
pub const NAME: &str = "Piper, the program that reads";

/// It, for a voice that is here without it.
pub const WHAT: &str = "The program that Piper's voices need";

const MISSING: &str = "Piper is not installed: install piper-tts on the engine's machine, and set tts.piper.command when it is not on the PATH.";
const TOO_NEW: &str = "This voice needs a newer Piper than the one Voice can download. Install piper-tts on the engine's machine, or choose another voice.";
const OLD_LINUX: &str = "The Piper that Voice can download needs a newer Linux than the engine's. Install piper-tts there, or choose another.";
const DOES_NOT_START: &str = "The Piper that Voice downloads does not start on the engine's computer, so it was removed. Install piper-tts there, or choose another.";

/// Voices that the downloaded program can't read: it wants every sound written
/// as one character, and stops at the others in the voice's settings. All of
/// them were made for a later Piper.
const NOT_READ: [&str; 12] = [
    "piper-bn-bd-google-medium",
    "piper-en-us-mike-medium",
    "piper-et-ee-news-medium",
    "piper-he-il-saspeech-medium",
    "piper-ja-ja-hi-fi-captain-medium",
    "piper-ko-kr-kss-medium",
    "piper-mr-in-google-medium",
    "piper-no-no-nvcc-medium",
    "piper-th-th-tsync2-medium",
    "piper-ur-pk-aegis-female-medium",
    "piper-zh-cn-chaowen-medium",
    "piper-zh-cn-xiao-ya-medium",
];

/// One release of the program, as its authors packed it.
#[cfg_attr(
    not(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu")),
    allow(dead_code)
)]
pub struct Build {
    /// Its folder in [`home`].
    folder: &'static str,
    url: &'static str,
    sha256: &'static str,
    /// Of the archive.
    pub size_bytes: u64,
    /// Of what is in it.
    pub disk_bytes: u64,
    pub license: &'static str,
    /// Where it comes from, with its license.
    pub source: &'static str,
    /// What must be there, at its size, for it to be whole.
    pub files: &'static [(&'static str, u64)],
}

/// The last release for Linux of the program that espeak-ng's voices were made
/// for. The Mac's archives of it lack libraries, and nobody has tried the one
/// for Windows.
static LINUX: Build = Build {
    folder: "2023.11.14-2-linux-x86_64",
    url: "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_linux_x86_64.tar.gz",
    sha256: "a50cb45f355b7af1f6d758c1b360717877ba0a398cc8cbe6d2a7a3a26e225992",
    size_bytes: 26_460_462,
    disk_bytes: 52_556_971,
    license: "MIT, with espeak-ng under GPL-3.0-or-later",
    source: "https://github.com/rhasspy/piper/releases/tag/2023.11.14-2",
    files: &[
        ("piper", 4_999_768),
        ("libpiper_phonemize.so.1.2.0", 1_244_560),
        ("libespeak-ng.so.1.52.0.1", 580_648),
        ("libonnxruntime.so.1.14.1", 16_324_080),
        ("libtashkeel_model.ort", 10_261_536),
        ("espeak-ng-data/phondata", 550_424),
        ("espeak-ng-data/phontab", 55_796),
        ("espeak-ng-data/phonindex", 39_074),
        ("espeak-ng-data/intonations", 2_040),
    ],
};

/// The oldest C library it starts with.
const LEAST_GLIBC: (u32, u32) = (2, 29);

/// The folder beside the voices that is the program's alone, also while it
/// comes.
pub(crate) fn home(models_dir: &Path) -> PathBuf {
    models_dir.join(PART)
}

/// The build for this computer, when there is one.
pub fn build() -> Option<&'static Build> {
    cfg!(all(
        target_os = "linux",
        target_arch = "x86_64",
        target_env = "gnu"
    ))
    .then_some(&LINUX)
}

/// Folders of models where the program came and did not start.
static DID_NOT_START: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);

fn did_not_start() -> std::sync::MutexGuard<'static, HashSet<PathBuf>> {
    let it = DID_NOT_START.lock();
    it.unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What reads for Piper's voices on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Program {
    /// Somebody installed it: it reads every voice.
    Own(PathBuf),
    /// The one Voice downloaded.
    Ours(PathBuf),
    /// None, and a yes brings one.
    Comes,
    /// None, and somebody has to install it by hand: what to say.
    ByHand(String),
}

impl Default for Program {
    fn default() -> Self {
        Self::ByHand(MISSING.into())
    }
}

/// What a voice still needs of the program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lack {
    Nothing,
    /// A download of these bytes.
    Download(u64),
    /// Something by hand: what to say.
    ByHand(String),
}

impl Program {
    pub fn of(cfg: &WorkerConfig) -> Self {
        let command = cfg.tts.piper.command.trim();
        if let Ok(program) = which::which(command) {
            return Self::Own(program);
        }
        // Who named another program wants that one.
        let build = build().filter(|_| command == PIPER_COMMAND);
        let Some(build) = build else {
            return Self::default();
        };
        let models_dir = cfg.models_path();
        if build.is_whole(&models_dir) {
            return Self::Ours(build.program(&models_dir));
        }
        if did_not_start().contains(&models_dir) {
            return Self::ByHand(DOES_NOT_START.into());
        }
        match glibc() {
            Some(version) if version < LEAST_GLIBC => Self::ByHand(OLD_LINUX.into()),
            _ => Self::Comes,
        }
    }

    /// What the one that Voice downloads takes on the disk.
    pub fn disk_bytes(&self) -> u64 {
        match self {
            Self::Ours(_) | Self::Comes => build().map_or(0, |build| build.disk_bytes),
            Self::Own(_) | Self::ByHand(_) => 0,
        }
    }

    /// What is missing for `voice`.
    pub fn lacks(&self, voice: &ModelSpec) -> Lack {
        let too_new = NOT_READ.contains(&voice.id);
        match self {
            _ if voice.kind != ModelKind::PiperOnnx => Lack::Nothing,
            Self::Own(_) => Lack::Nothing,
            Self::Ours(_) | Self::Comes if too_new => Lack::ByHand(TOO_NEW.into()),
            Self::Ours(_) => Lack::Nothing,
            Self::Comes => Lack::Download(build().map_or(0, |build| build.size_bytes)),
            Self::ByHand(says) => Lack::ByHand(says.clone()),
        }
    }
}

/// What a download for `voice` brings of the program, in bytes.
pub fn bytes_for(cfg: &WorkerConfig, voice: &ModelSpec) -> Option<u64> {
    if voice.kind != ModelKind::PiperOnnx {
        return None;
    }
    match Program::of(cfg).lacks(voice) {
        Lack::Download(bytes) => Some(bytes),
        _ => None,
    }
}

/// The refusal of a voice whose program is not here, and one download brings.
pub fn not_here(cfg: &WorkerConfig, voice: &ModelSpec, bytes: u64) -> Problem {
    let installed = voice.is_installed(&cfg.models_path());
    let whole = bytes + if installed { 0 } else { voice.size_bytes() };
    Problem {
        language: voice.languages.first().copied().unwrap_or("en").into(),
        size_bytes: Some(whole),
        model: Some(voice.into()),
        ..Problem::new(
            "model_missing",
            format!(
                "{} is not on this engine yet. It takes a download of {}. {}",
                if installed { WHAT } else { voice.name },
                memory::said(whole),
                crate::language_choice::WHERE,
            ),
            &[WayOut::Download, WayOut::Choose],
        )
    }
}

/// `problem`, of a voice that is not here, with the program: in its size when a
/// download brings both, before the voice when it has to come by hand.
pub fn with_the_program(cfg: &WorkerConfig, mut problem: Problem) -> Problem {
    let voice = problem.model.as_ref().and_then(|it| models::find(&it.id));
    let Some(voice) = voice else {
        return problem;
    };
    match Program::of(cfg).lacks(voice) {
        Lack::Nothing => {}
        Lack::ByHand(says) => return program_missing(Side::Reading, &says),
        Lack::Download(bytes) => {
            let whole = voice.size_bytes() + bytes;
            problem.size_bytes = Some(whole);
            let alone = memory::said(voice.size_bytes());
            problem.message = problem.message.replace(&alone, &memory::said(whole));
        }
    }
    problem
}

impl Build {
    pub fn dir(&self, models_dir: &Path) -> PathBuf {
        home(models_dir).join(self.folder)
    }

    fn program(&self, models_dir: &Path) -> PathBuf {
        self.dir(models_dir).join("piper")
    }

    /// Everything it needs is there. Its folder comes whole or not at all;
    /// this is for a disk that lost a part of it.
    pub fn is_whole(&self, models_dir: &Path) -> bool {
        self.is_whole_in(&self.dir(models_dir))
    }

    fn is_whole_in(&self, dir: &Path) -> bool {
        self.files.iter().all(|(name, size)| {
            let meta = std::fs::metadata(dir.join(name));
            meta.is_ok_and(|it| it.is_file() && it.len() == *size)
        })
    }

    /// Deletes it. `false`: it was not there.
    pub fn remove(&self, models_dir: &Path) -> std::io::Result<bool> {
        let dir = self.dir(models_dir);
        if !dir.exists() {
            return Ok(false);
        }
        // Gone at once: what is left of it never looks whole.
        let going = tempfile::tempdir_in(home(models_dir))?;
        std::fs::rename(&dir, going.path().join("piper"))?;
        going.close()?;
        let _ = std::fs::remove_dir(home(models_dir));
        Ok(true)
    }
}

/// The version of this computer's C library.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn glibc() -> Option<(u32, u32)> {
    // SAFETY: a string of the C library, for as long as the process lives.
    let version = unsafe { std::ffi::CStr::from_ptr(libc::gnu_get_libc_version()) };
    version_of(version.to_str().ok()?)
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn glibc() -> Option<(u32, u32)> {
    None
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn version_of(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.split('.').map(|part| part.parse().ok());
    Some((parts.next()??, parts.next()??))
}

/// Bring the program that `voice` needs, when it needs one that a download
/// brings: only after a yes to its size.
pub async fn bring(
    cfg: &WorkerConfig,
    voice: &ModelSpec,
    progress: &ProgressSink,
) -> Result<(), String> {
    static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = ONE_AT_A_TIME.lock().await;
    let (Some(build), Some(_)) = (build(), bytes_for(cfg, voice)) else {
        return Ok(());
    };
    let models_dir = cfg.models_path();
    let come = install::install(build, &models_dir, voice.id, progress).await;
    if come.is_err() {
        // Only when nothing is in it.
        let _ = std::fs::remove_dir(home(&models_dir));
    }
    come
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
mod install {
    use std::io::{ErrorKind, Read};
    use std::os::unix::fs::{OpenOptionsExt, symlink};
    use std::path::Component;
    use std::time::Duration;

    use anyhow::{Context, Result, bail, ensure};

    use super::*;
    use crate::models::ModelFile;

    /// Everything happens in a folder of its own, and the program moves out of
    /// it whole. Stopped at any point, what is left of it is that folder, which
    /// goes with this or with the next sweep.
    pub(super) async fn install(
        build: &'static Build,
        models_dir: &Path,
        voice: &str,
        progress: &ProgressSink,
    ) -> Result<(), String> {
        let away = |error: std::io::Error| format!("the program of Piper: {error}");
        let home = home(models_dir);
        tokio::fs::create_dir_all(&home).await.map_err(away)?;
        let staging = tempfile::tempdir_in(&home).map_err(away)?;
        let archive = ModelFile {
            name: PART,
            url: build.url,
            sha256: build.sha256,
            size_bytes: build.size_bytes,
        };
        let packed = staging.path().join("archive");
        models::download_file(voice, &archive, &packed, progress).await?;
        // The folder goes along, so that it is not deleted under this.
        let unpacked = tokio::task::spawn_blocking(move || {
            let to = staging.path().join("piper");
            unpack(std::fs::File::open(&packed)?, &to, build.disk_bytes)?;
            ensure!(build.is_whole_in(&to), "its archive lacks a part of it");
            anyhow::Ok((staging, to))
        });
        let (staging, unpacked) = unpacked
            .await
            .map_err(|error| error.to_string())?
            .map_err(|error| format!("the program of Piper: {error:#}"))?;
        if let Err(error) = starts(&unpacked.join("piper")).await {
            tracing::warn!(%error, "the program of Piper does not start here");
            did_not_start().insert(models_dir.to_path_buf());
            return Err(program_missing(Side::Reading, DOES_NOT_START).into());
        }
        let dest = build.dir(models_dir);
        // What a disk lost a part of.
        if dest.exists() && !build.is_whole(models_dir) {
            std::fs::rename(&dest, staging.path().join("broken")).map_err(away)?;
        }
        match std::fs::rename(&unpacked, &dest) {
            // Another worker that shares the folder was first.
            Err(_) if build.is_whole(models_dir) => Ok(()),
            moved => moved.map_err(away),
        }
    }

    /// Loads all its libraries, and reads nothing.
    async fn starts(program: &Path) -> Result<()> {
        let mut command = tokio::process::Command::new(program);
        command.arg("--version");
        crate::tts::seal(&mut command);
        let mut tries = 0;
        let output = loop {
            let output = tokio::time::timeout(Duration::from_secs(20), command.output()).await;
            match output.context("it does not answer")? {
                // Another program started while this one was written, and has
                // not let go of its file yet.
                Err(error) if error.kind() == ErrorKind::ExecutableFileBusy && tries < 50 => {
                    tries += 1;
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                output => break output?,
            }
        };
        ensure!(
            output.status.success(),
            "{}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
                .lines()
                .next()
                .unwrap_or_default()
        );
        Ok(())
    }

    /// What is in the folder `piper` of `archive` into `to`, at most `most`
    /// bytes of it. An entry that would be outside it, or a link that leads
    /// anywhere but to a neighbour, refuses all of it.
    pub(super) fn unpack(archive: impl Read, to: &Path, most: u64) -> Result<()> {
        let mut left = most;
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(archive));
        for entry in archive.entries()? {
            let mut entry = entry?;
            let path = entry.path()?.into_owned();
            let plain = |path: &Path| {
                let mut parts = path.components();
                parts.all(|part| matches!(part, Component::Normal(_)))
            };
            let inside = path.strip_prefix("piper").ok().filter(|path| plain(path));
            let Some(inside) = inside else {
                bail!("an entry of its archive is outside its folder");
            };
            let dest = to.join(inside);
            let kind = entry.header().entry_type();
            if kind.is_dir() {
                std::fs::create_dir_all(&dest)?;
                continue;
            }
            std::fs::create_dir_all(dest.parent().context("a file without a folder")?)?;
            if kind.is_symlink() {
                let target = entry.link_name()?.context("a link to nothing")?;
                ensure!(
                    plain(&target) && target.components().count() == 1,
                    "a link of its archive leads out of its folder"
                );
                symlink(&target, &dest)?;
                continue;
            }
            ensure!(
                kind.is_file(),
                "its archive has something that is not a file"
            );
            left = left
                .checked_sub(entry.size())
                .context("its archive holds more than it should")?;
            let runs = entry.header().mode()? & 0o111 != 0;
            // Never one that is there, or through a link.
            let mut file = std::fs::File::options()
                .write(true)
                .create_new(true)
                .mode(if runs { 0o755 } else { 0o644 })
                .open(&dest)?;
            std::io::copy(&mut entry, &mut file)?;
        }
        Ok(())
    }
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu")))]
mod install {
    use super::*;

    pub(super) async fn install(
        _: &'static Build,
        _: &Path,
        _: &str,
        _: &ProgressSink,
    ) -> Result<(), String> {
        Err(MISSING.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_voices_it_does_not_read_are_in_the_catalogue() {
        let here = tempfile::tempdir().unwrap();
        for id in NOT_READ {
            let voice = models::find(id).unwrap_or_else(|| panic!("{id}"));
            assert_eq!(voice.kind, ModelKind::PiperOnnx, "{id}");
            for program in [Program::Ours(here.path().into()), Program::Comes] {
                assert_eq!(program.lacks(voice), Lack::ByHand(TOO_NEW.into()), "{id}");
            }
            let own = Program::Own(here.path().into());
            assert_eq!(own.lacks(voice), Lack::Nothing, "{id}");
        }
    }

    #[test]
    fn the_program_a_person_named_is_never_replaced() {
        let here = tempfile::tempdir().unwrap();
        let mut cfg = WorkerConfig {
            models_dir: here.path().to_string_lossy().into_owned(),
            ..WorkerConfig::default()
        };
        for named in ["/missing/piper", "piper-of-mine"] {
            cfg.tts.piper.command = named.into();
            assert_eq!(Program::of(&cfg), Program::ByHand(MISSING.into()));
        }
        cfg.tts.piper.command = std::env::current_exe().unwrap().display().to_string();
        assert!(matches!(Program::of(&cfg), Program::Own(_)));
    }

    #[test]
    fn a_c_library_is_older_by_its_numbers() {
        assert_eq!(version_of("2.35"), Some((2, 35)));
        assert!(version_of("2.4").unwrap() < LEAST_GLIBC);
        assert!(version_of("2.28.9000").unwrap() < LEAST_GLIBC);
        assert!(version_of("2.29").unwrap() >= LEAST_GLIBC);
        assert_eq!(version_of("of mine"), None);
    }
}

#[cfg(all(test, target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
mod installing {
    use std::sync::Arc;

    use flate2::Compression;
    use flate2::write::GzEncoder;
    use sha2::{Digest, Sha256};
    use tar::{EntryType, Header};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    /// One entry as it is in an archive, also one that no tool writes.
    struct Entry(EntryType, &'static str, &'static str);

    fn file(name: &'static str, holds: &'static str) -> Entry {
        Entry(EntryType::Regular, name, holds)
    }

    fn packed(entries: &[Entry]) -> Vec<u8> {
        let mut archive = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        for Entry(kind, name, holds) in entries {
            let mut header = Header::new_gnu();
            header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            header.set_entry_type(*kind);
            header.set_mode(0o755);
            let mut body = holds.as_bytes();
            if !kind.is_file() {
                header.as_old_mut().linkname[..body.len()].copy_from_slice(body);
                body = &[];
            }
            header.set_size(body.len() as u64);
            header.set_cksum();
            archive.append(&header, body).unwrap();
        }
        archive.into_inner().unwrap().finish().unwrap()
    }

    /// Serves `body`, of which `sent` bytes come before the connection ends.
    async fn served(body: Vec<u8>, sent: usize) -> &'static str {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/piper.tar.gz", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut tcp, _) = listener.accept().await.unwrap();
            let _ = tcp.read(&mut [0; 4096]).await.unwrap();
            let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n", body.len());
            tcp.write_all(head.as_bytes()).await.unwrap();
            tcp.write_all(&body[..sent]).await.unwrap();
        });
        url.leak()
    }

    fn build_of(url: &'static str, archive: &[u8], files: &[(&'static str, &str)]) -> Build {
        let files: Vec<_> = files.iter().map(|it| (it.0, it.1.len() as u64)).collect();
        Build {
            folder: "of-a-test",
            url,
            sha256: format!("{:x}", Sha256::digest(archive)).leak(),
            size_bytes: archive.len() as u64,
            disk_bytes: 1_000,
            license: "",
            source: "",
            files: files.leak(),
        }
    }

    async fn install(build: Build, models_dir: &Path) -> Result<(), String> {
        let build = Box::leak(Box::new(build));
        let quiet: ProgressSink = Arc::new(|_| {});
        super::install::install(build, models_dir, "piper-en-us-amy-medium", &quiet).await
    }

    fn names(dir: &Path) -> Vec<String> {
        let entries = std::fs::read_dir(dir).unwrap();
        let name = |it: std::fs::DirEntry| it.file_name().into_string().unwrap();
        entries.map(|it| name(it.unwrap())).collect()
    }

    const TELLS: &str = "#!/bin/sh\nenv > \"$0.env\"\n";

    #[tokio::test]
    async fn it_comes_whole_and_starts_with_nothing_of_this_worker() {
        let here = tempfile::tempdir().unwrap();
        let archive = packed(&[
            Entry(EntryType::Directory, "piper/", ""),
            file("piper/piper", TELLS),
            file("piper/data/sounds", "sounds"),
            Entry(EntryType::Symlink, "piper/lib.so", "lib.so.1"),
        ]);
        let url = served(archive.clone(), archive.len()).await;
        let files = [("piper", TELLS), ("data/sounds", "sounds")];
        let build = build_of(url, &archive, &files);
        install(build, here.path()).await.unwrap();
        assert_eq!(names(here.path()), [PART]);
        assert_eq!(names(&home(here.path())), ["of-a-test"], "and nothing else");

        let dir = home(here.path()).join("of-a-test");
        let link = std::fs::read_link(dir.join("lib.so")).unwrap();
        assert_eq!(link, Path::new("lib.so.1"));
        let got = std::fs::read_to_string(dir.join("piper.env")).unwrap();
        assert!(std::env::var_os("CARGO_PKG_NAME").is_some());
        for name in ["CARGO", "HOME", "USER"] {
            assert!(!got.contains(name), "{got}");
        }

        // Taken out it leaves nothing, and there is nothing to take out twice.
        let build = build_of("", &archive, &files);
        assert!(build.is_whole(here.path()));
        assert!(build.remove(here.path()).unwrap());
        assert_eq!(names(here.path()), [] as [String; 0]);
        assert!(!build.remove(here.path()).unwrap());
    }

    #[tokio::test]
    async fn half_of_it_or_another_file_leaves_nothing() {
        let archive = packed(&[file("piper/piper", TELLS)]);
        let files = [("piper", TELLS)];
        let whole = archive.len();
        for (sent, change) in [(whole / 2, 0), (whole, 1), (whole, 2), (whole, 3)] {
            let here = tempfile::tempdir().unwrap();
            let url = served(archive.clone(), sent).await;
            let mut build = build_of(url, &archive, &files);
            match change {
                0 => {}
                1 => build.sha256 = "00",
                2 => build.size_bytes -= 1,
                // It came as it should, and is not what is known here.
                _ => build.files = &[("piper", 1)],
            }
            let error = install(build, here.path()).await.unwrap_err();
            let left = names(&home(here.path()));
            assert_eq!(left, [] as [String; 0], "{change}: {error}");
        }
    }

    #[tokio::test]
    async fn one_that_does_not_start_is_removed_and_said() {
        const FAILS: &str = "#!/bin/sh\necho 'version GLIBC_2.29 not found' >&2\nexit 1\n";
        let here = tempfile::tempdir().unwrap();
        let archive = packed(&[file("piper/piper", FAILS)]);
        let url = served(archive.clone(), archive.len()).await;
        let build = build_of(url, &archive, &[("piper", FAILS)]);
        let error = install(build, here.path()).await.unwrap_err();
        let problem = Problem::of(&error).unwrap_or_else(|| panic!("{error}"));
        assert_eq!(problem.code, "program_missing");
        assert!(problem.message.contains("does not start"), "{error}");
        assert_eq!(names(&home(here.path())), [] as [String; 0]);
        // It is not offered again for a second try of the same.
        let mut cfg = WorkerConfig {
            models_dir: here.path().to_string_lossy().into_owned(),
            ..WorkerConfig::default()
        };
        assert_eq!(Program::of(&cfg), Program::ByHand(DOES_NOT_START.into()));
        cfg.models_dir = here.path().join("other").to_string_lossy().into_owned();
        assert_eq!(Program::of(&cfg), Program::Comes);
    }

    #[test]
    fn nothing_leaves_its_folder() {
        const LINK: EntryType = EntryType::Symlink;
        for (entry, why) in [
            (file("piper/../../out", "x"), "outside"),
            (file("/tmp/iii-voice-test-out", "x"), "outside"),
            (file("out", "x"), "outside"),
            (file("piper-2/out", "x"), "outside"),
            (Entry(LINK, "piper/lib.so", "../../out"), "leads out"),
            (Entry(LINK, "piper/lib.so", "/etc/passwd"), "leads out"),
            (Entry(LINK, "piper/lib.so", "data/x"), "leads out"),
            (
                Entry(EntryType::Link, "piper/hard", "piper/piper"),
                "not a file",
            ),
            (Entry(EntryType::Fifo, "piper/pipe", ""), "not a file"),
        ] {
            let here = tempfile::tempdir().unwrap();
            let archive = packed(&[file("piper/piper", "x"), entry]);
            let to = here.path().join("piper");
            let error = super::install::unpack(&archive[..], &to, 1_000).unwrap_err();
            assert!(error.to_string().contains(why), "{error}");
            assert_eq!(names(here.path()), ["piper"], "{why}");
        }
        // Through a link of its own, or over a file that is there.
        for second in ["piper/a", "piper/b"] {
            let here = tempfile::tempdir().unwrap();
            let archive = packed(&[
                Entry(LINK, "piper/a", "b"),
                file("piper/b", "first"),
                file(second, "second"),
            ]);
            let to = here.path().join("piper");
            assert!(super::install::unpack(&archive[..], &to, 1_000).is_err());
            assert_eq!(std::fs::read_to_string(to.join("b")).unwrap(), "first");
        }
        // More than it says it holds.
        let here = tempfile::tempdir().unwrap();
        let archive = packed(&[file("piper/a", "1234"), file("piper/b", "5678")]);
        let error = super::install::unpack(&archive[..], &here.path().join("piper"), 7);
        assert!(error.unwrap_err().to_string().contains("more than"));
    }
}
