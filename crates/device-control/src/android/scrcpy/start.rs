//! Which server, and what it is told.

/// The server takes only a client that names its own version.
pub const VERSION: &str = "5.2";
pub const ADDRESS: &str =
    "https://github.com/Genymobile/scrcpy/releases/download/v5.2/scrcpy-server-v5.2";
pub const SHA256: &str = "24c077cb675b72adfa759e9d46a561585201a999fba172e196de85c71aae7e56";

/// What the line ends with when the file on the device isn't the server.
pub const WRONG_FILE: i32 = 93;

/// One start of the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    number: u32,
    /// Longest edge of the picture, in pixels.
    pub longest: u16,
    pub fps: u8,
    pub bits_per_second: u32,
}

impl Start {
    /// `random` is new for each start: it names the socket, so that nobody else
    /// on the device finds it, and tells this start from any other scrcpy there.
    pub fn new(random: u32) -> Self {
        Self {
            // scrcpy takes 31 bits.
            number: random & 0x7fff_ffff,
            longest: 1600,
            fps: 60,
            bits_per_second: 8_000_000,
        }
    }

    /// Its word in the device's list of processes.
    pub fn mark(&self) -> String {
        format!("scid={:08x}", self.number)
    }

    /// The abstract socket it listens on.
    pub fn socket(&self) -> String {
        format!("scrcpy_{:08x}", self.number)
    }

    /// Where its file belongs. Never scrcpy's own place, which other programs of
    /// the person use for theirs.
    pub fn file(&self) -> String {
        format!("/data/local/tmp/iii-screen-{:08x}.jar", self.number)
    }

    /// The line for adb's shell: compares the file, deletes a wrong one, and turns
    /// into the server. Nothing in it comes from outside.
    pub fn line(&self) -> String {
        let told = [
            self.mark(),
            "log_level=warn".into(),
            "tunnel_forward=true".into(),
            "send_device_meta=false".into(),
            "video_codec=h264".into(),
            format!("max_size={}", self.longest),
            format!("max_fps={}", self.fps),
            format!("video_bit_rate={}", self.bits_per_second),
            // What it does unless it is told not to: hear along, copy the clipboard
            // both ways, and light the screen up.
            "audio=false".into(),
            "clipboard_autosync=false".into(),
            "power_on=false".into(),
            // Off by themselves, and said all the same: these change the device.
            "stay_awake=false".into(),
            "show_touches=false".into(),
            "power_off_on_close=false".into(),
        ];
        let file = self.file();
        format!(
            "case $(sha256sum {file}) in {SHA256}*) ;; *) rm -f {file}; exit {WRONG_FILE};; esac; \
             export CLASSPATH={file}; exec app_process / com.genymobile.scrcpy.Server {VERSION} {}",
            told.join(" ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_has_a_name_of_its_own_and_changes_nothing_on_the_device() {
        let start = Start::new(0xffff_ff01);
        assert_eq!(start.socket(), "scrcpy_7fffff01");
        assert_eq!(start.file(), "/data/local/tmp/iii-screen-7fffff01.jar");
        assert_ne!(Start::new(1).file(), Start::new(2).file());
        let line = start.line();
        let (check, run) = line.split_once("; export CLASSPATH=").unwrap();
        let file = start.file();
        assert_eq!(
            check,
            format!("case $(sha256sum {file}) in {SHA256}*) ;; *) rm -f {file}; exit 93;; esac")
        );
        let begin =
            format!("{file}; exec app_process / com.genymobile.scrcpy.Server 5.2 scid=7fffff01 ");
        assert!(run.starts_with(&begin), "{line}");
        for off in [
            "audio",
            "clipboard_autosync",
            "power_on",
            "stay_awake",
            "show_touches",
            "power_off_on_close",
        ] {
            assert!(run.contains(&format!(" {off}=false")), "{off}: {line}");
        }
        let plain = |c: char| c.is_ascii_alphanumeric() || " =_./-;".contains(c);
        assert!(run.chars().all(plain), "{line}");
        assert!(ADDRESS.contains(&format!("/v{VERSION}/")));
    }
    /// The check in a shell of this machine, with a stand-in for what it starts.
    #[test]
    fn the_line_starts_nothing_but_the_file_it_knows() {
        let start = Start::new(7);
        let folder = std::env::temp_dir().join(format!("iii-start-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("server.jar");
        std::fs::write(&file, b"another program").unwrap();
        let run = |sum: &str| {
            let line = start
                .line()
                .replace(&start.file(), file.to_str().unwrap())
                .replace(SHA256, sum)
                .replace("app_process", "sh -c 'echo started $CLASSPATH $2' sh");
            let out = std::process::Command::new("sh")
                .args(["-c", &line])
                .output();
            let out = out.unwrap();
            (out.status.code(), String::from_utf8(out.stdout).unwrap())
        };
        // `printf 'another program' | sha256sum`
        let own = "60f787c0cff51e6d575260e89b89f42c99e2dec420fefcd7741146e41ae19939";
        let (code, said) = run(own);
        assert_eq!(code, Some(0));
        let class = "com.genymobile.scrcpy.Server";
        assert_eq!(said.trim(), format!("started {} {class}", file.display()));
        assert_eq!(run(SHA256), (Some(WRONG_FILE), String::new()));
        assert!(!file.exists(), "a wrong file goes");
        assert_eq!(
            run(own),
            (Some(WRONG_FILE), String::new()),
            "no file at all"
        );
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
