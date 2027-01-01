use std::os::unix::fs::PermissionsExt;

use tar::{EntryType, Header};

use super::*;

/// One thing in a made-up archive.
enum Item<'a> {
    File(&'a str, &'a [u8]),
    Program(&'a str),
    Folder(&'a str),
    Link(&'a str, &'a str),
    Hard(&'a str, &'a str),
    Other(&'a str, EntryType),
}

/// A tar with names as they are given: the crate refuses to write a bad one.
fn tar_gz(items: &[Item]) -> Vec<u8> {
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gz);
    for item in items {
        let (name, kind, mode, target, data): (_, _, _, &str, &[u8]) = match *item {
            Item::File(name, data) => (name, EntryType::Regular, 0o4644, "", data),
            Item::Program(name) => (name, EntryType::Regular, 0o755, "", b"#!/bin/sh\n"),
            Item::Folder(name) => (name, EntryType::Directory, 0o777, "", b""),
            Item::Link(name, target) => (name, EntryType::Symlink, 0o777, target, b""),
            Item::Hard(name, target) => (name, EntryType::Link, 0o644, target, b""),
            Item::Other(name, kind) => (name, kind, 0o644, "", b""),
        };
        let mut header = Header::new_gnu();
        let fields = header.as_gnu_mut().unwrap();
        fields.name[..name.len()].copy_from_slice(name.as_bytes());
        fields.linkname[..target.len()].copy_from_slice(target.as_bytes());
        header.set_entry_type(kind);
        header.set_mode(mode);
        header.set_size(data.len() as u64);
        header.set_cksum();
        tar.append(&header, data).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

struct Desk {
    dir: tempfile::TempDir,
}

impl Desk {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn root(&self) -> PathBuf {
        self.dir.path().join("files")
    }

    fn unpack(&self, bytes: &[u8], form: Form, limits: Limits) -> Done {
        remove(&self.root()).unwrap();
        fs::create_dir(self.root()).unwrap();
        let archive = self.dir.path().join("download");
        fs::write(&archive, bytes).unwrap();
        unpack(
            &archive,
            form,
            &self.root(),
            "bin/agent",
            limits,
            &AtomicBool::new(false),
        )
    }

    fn tar(&self, items: &[Item]) -> Done {
        self.unpack(&tar_gz(items), Form::TarGz, Limits::default())
    }

    fn mode(&self, at: &str) -> u32 {
        let about = self.root().join(at).metadata().unwrap();
        about.permissions().mode() & 0o7777
    }

    /// Nothing but the download and the folder itself.
    fn nothing_beside(&self) {
        let beside = fs::read_dir(self.dir.path()).unwrap();
        let mut names: Vec<_> = beside.map(|e| e.unwrap().file_name()).collect();
        names.sort();
        assert_eq!(names, ["download", "files"]);
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = remove(&self.root());
    }
}

const AGENT: Item = Item::Program("bin/agent");

#[test]
fn an_archive_lands_in_its_folder_read_only() {
    let desk = Desk::new();
    desk.tar(&[
        Item::Folder("./"),
        Item::Folder("./bin/"),
        Item::Program("./bin/agent"),
        Item::File("lib/deep/data.txt", b"data"),
        Item::Link("lib/current", "deep"),
        Item::Link("bin/tool", "../lib/current/data.txt"),
        Item::Hard("bin/same", "bin/agent"),
    ])
    .unwrap();
    let read = |at: &str| fs::read_to_string(desk.root().join(at)).unwrap();
    assert_eq!(read("bin/tool"), "data");
    assert_eq!(read("bin/same"), "#!/bin/sh\n");
    // Neither the archive's setuid bit nor its open folder is kept.
    assert_eq!(desk.mode("lib/deep/data.txt"), 0o400);
    for at in ["", "bin", "bin/agent", "bin/same", "lib/deep"] {
        assert_eq!(desk.mode(at), 0o500, "{at}");
    }
    remove(&desk.root()).unwrap();
    assert!(!desk.root().exists());
}

#[test]
fn a_name_that_leads_out_is_refused() {
    let desk = Desk::new();
    for name in ["../out", "bin/../../out", "/out", "bin/../agent"] {
        for item in [
            Item::File(name, b"x"),
            Item::Folder(name),
            Item::Link(name, "agent"),
            Item::Hard(name, "bin/agent"),
            Item::Hard("bin/new", name),
        ] {
            desk.tar(&[AGENT, item]).unwrap_err();
            desk.nothing_beside();
        }
    }
}

#[test]
fn a_link_that_could_lead_out_is_refused() {
    let desk = Desk::new();
    for (at, target) in [
        ("out", "/etc"),
        ("out", ".."),
        ("out", "../x"),
        ("bin/out", "../../x"),
        // Up from where `far` leads, which is less deep than it looks.
        ("bin/out", "far/../../x"),
        ("bin/out", "x/.."),
    ] {
        let far = Item::Link("bin/far", "../top");
        desk.tar(&[AGENT, Item::Folder("top"), far, Item::Link(at, target)])
            .unwrap_err();
        desk.nothing_beside();
    }
}

/// The place of a link is where its name says: never behind another link,
/// which can be less deep than the name.
#[test]
fn a_link_behind_a_link_is_refused() {
    let desk = Desk::new();
    let deep = "d0/d1/d2/d3/d4/d5/d6/d7";
    let (first, second) = (format!("{deep}/a"), format!("{deep}/a/x"));
    let up = |n: usize, to: &str| format!("{}{to}", "../".repeat(n));
    let (to_top, out) = (up(8, "top"), up(2, "beside"));
    fs::create_dir(desk.dir.path().join("beside")).unwrap();
    desk.tar(&[
        AGENT,
        Item::Folder("top"),
        Item::Link(&first, &to_top),
        Item::Link(&second, &out),
        Item::Link("top/x/sub/planted", "anything"),
    ])
    .unwrap_err();
    let planted = fs::read_dir(desk.dir.path().join("beside")).unwrap();
    assert_eq!(planted.count(), 0);
}

#[test]
fn removing_takes_a_file_and_a_link_but_not_what_it_leads_to() {
    let desk = Desk::new();
    let own = desk.dir.path().join("own");
    fs::create_dir_all(own.join("inner")).unwrap();
    let open = fs::Permissions::from_mode(0o755);
    fs::set_permissions(own.join("inner"), open).unwrap();
    let (link, file) = (desk.dir.path().join("link"), desk.dir.path().join("file"));
    std::os::unix::fs::symlink(&own, &link).unwrap();
    fs::write(&file, "x").unwrap();
    for at in [&link, &file, &desk.dir.path().join("nothing")] {
        remove(at).unwrap();
        assert!(at.symlink_metadata().is_err());
    }
    let inner = own.join("inner").metadata().unwrap();
    assert_eq!(inner.permissions().mode() & 0o777, 0o755);
}

#[test]
fn an_unpacking_nobody_waits_for_ends() {
    let desk = Desk::new();
    fs::create_dir(desk.root()).unwrap();
    let archive = desk.dir.path().join("download");
    fs::write(&archive, tar_gz(&[AGENT])).unwrap();
    let ended = AtomicBool::new(true);
    let root = desk.root();
    let limits = Limits::default();
    unpack(&archive, Form::TarGz, &root, "bin/agent", limits, &ended).unwrap_err();
}

#[test]
fn nothing_is_written_through_a_link() {
    let desk = Desk::new();
    // `lib` is a link and a folder: one of them is refused.
    desk.tar(&[
        AGENT,
        Item::Link("lib", "bin"),
        Item::File("lib/agent", b"another"),
    ])
    .unwrap_err();
    // A file over one that is there, and a link over a file.
    desk.tar(&[AGENT, Item::File("bin/agent", b"another")])
        .unwrap_err();
    desk.tar(&[AGENT, Item::File("a", b"a"), Item::Link("a", "bin")])
        .unwrap_err();
    desk.nothing_beside();
}

#[test]
fn a_device_or_a_pipe_is_refused() {
    let desk = Desk::new();
    for kind in [EntryType::Fifo, EntryType::Char, EntryType::Block] {
        desk.tar(&[AGENT, Item::Other("it", kind)]).unwrap_err();
    }
}

#[test]
fn an_archive_that_grows_too_far_stops() {
    let desk = Desk::new();
    let big = vec![0; 1 << 20];
    let bytes = tar_gz(&[AGENT, Item::File("big", &big), Item::File("more", b"x")]);
    let with = |limits| desk.unpack(&bytes, Form::TarGz, limits);
    let all = Limits::default();
    with(all).unwrap();
    with(Limits {
        bytes: 1 << 19,
        ..all
    })
    .unwrap_err();
    with(Limits { entries: 2, ..all }).unwrap_err();
    with(Limits {
        time: Duration::ZERO,
        ..all
    })
    .unwrap_err();
}

#[test]
fn a_download_without_its_program_is_refused() {
    let desk = Desk::new();
    desk.tar(&[Item::File("readme", b"x")]).unwrap_err();
    desk.tar(&[Item::Folder("bin/agent")]).unwrap_err();
    desk.tar(&[Item::Link("bin/agent", "nowhere")]).unwrap_err();
    desk.unpack(b"no archive", Form::TarGz, Limits::default())
        .unwrap_err();
    // A program that is a link inside its folder is one.
    desk.tar(&[
        Item::Program("real/agent"),
        Item::Link("bin/agent", "../real/agent"),
    ])
    .unwrap();
    assert_eq!(desk.mode("real/agent"), 0o500);
}

#[test]
fn a_zip_and_a_bare_program_are_held_to_the_same() {
    use zip::write::SimpleFileOptions;
    let zip = |name: &str, link: Option<(&str, &str)>| {
        let mut zip = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        let runs = SimpleFileOptions::default().unix_permissions(0o755);
        zip.start_file(name, runs).unwrap();
        zip.write_all(b"#!/bin/sh\n").unwrap();
        if let Some((at, target)) = link {
            zip.add_symlink(at, target, SimpleFileOptions::default())
                .unwrap();
        }
        zip.finish().unwrap().into_inner()
    };
    let desk = Desk::new();
    let unpack = |bytes: &[u8]| desk.unpack(bytes, Form::Zip, Limits::default());
    unpack(&zip("bin/agent", Some(("bin/same", "agent")))).unwrap();
    assert_eq!(desk.mode("bin/same"), 0o500);
    unpack(&zip("bin\\agent", None)).unwrap();
    unpack(&zip("../agent", None)).unwrap_err();
    unpack(&zip("bin/agent", Some(("bin/out", "../../x")))).unwrap_err();
    unpack(&zip("bin/agent", Some(("out", "/etc")))).unwrap_err();
    desk.nothing_beside();

    // A program alone is put where its command is.
    desk.unpack(b"#!/bin/sh\n", Form::Bare, Limits::default())
        .unwrap();
    assert_eq!(desk.mode("bin/agent"), 0o500);
}

#[test]
fn the_name_tells_how_a_download_is_packed() {
    for (address, form) in [
        ("https://example.com/a-1.2.tar.gz", Some(Form::TarGz)),
        ("https://example.com/a.TGZ?x=.zip", Some(Form::TarGz)),
        ("https://example.com/a.tar.bz2", Some(Form::TarBz2)),
        ("https://example.com/a.zip", Some(Form::Zip)),
        ("https://example.com/a.exe", Some(Form::Bare)),
        ("https://example.com/a-linux-x64", Some(Form::Bare)),
        ("https://example.com/a.tar.xz", None),
        ("https://example.com/a.dmg", None),
    ] {
        assert_eq!(Form::of(address), form, "{address}");
    }
}
