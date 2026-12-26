use super::*;
use crate::folder_proxy::MAX_NODES;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

/// One folder per path, read-only as stated.
fn tree(folders: &[(&Path, bool)], reserved: &[&Path], max: usize) -> Tree {
    let roots = folders
        .iter()
        .map(|(p, ro)| (OwnedFd::from(File::open(p).unwrap()), *ro))
        .collect();
    let id = |p: &&Path| sys::stat(File::open(p).unwrap().as_fd()).unwrap().id;
    Tree::new(roots, reserved.iter().map(id).collect(), max).unwrap()
}
/// LOOKUP as `read` does it: walk, admit, remember.
fn look(t: &Tree, parent: u64, name: &str) -> Result<Attr, Errno> {
    let w = t.walk(parent)?;
    let fd = t.admit(&w.object, name.as_bytes())?.ok_or(libc::ENOENT)?;
    t.remember(parent, name.as_bytes(), &fd)
}
/// Swaps the names `a` and `b` on the host.
fn exchange(a: &Path, b: &Path) {
    #[cfg(target_os = "linux")]
    nix::fcntl::renameat2(
        nix::fcntl::AT_FDCWD,
        a,
        nix::fcntl::AT_FDCWD,
        b,
        nix::fcntl::RenameFlags::RENAME_EXCHANGE,
    )
    .unwrap();
    #[cfg(target_os = "macos")]
    {
        let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
        let (a, b) = (c(a), c(b));
        // SAFETY: two C paths; renameatx_np reads them only.
        let r = unsafe {
            libc::renameatx_np(
                libc::AT_FDCWD,
                a.as_ptr(),
                libc::AT_FDCWD,
                b.as_ptr(),
                libc::RENAME_SWAP,
            )
        };
        assert_eq!(r, 0, "{}", std::io::Error::last_os_error());
    }
}

fn id_of(p: &Path) -> Id {
    let m = std::fs::symlink_metadata(p).unwrap();
    use std::os::unix::fs::MetadataExt;
    (m.dev(), m.ino())
}

#[test]
fn nodes_walk_to_their_own_objects_at_any_depth() {
    let d = tempfile::tempdir().unwrap();
    let (a, b) = (d.path().join("a"), d.path().join("b"));
    std::fs::create_dir_all(a.join("x/y")).unwrap();
    std::fs::write(a.join("x/y/f"), b"deep").unwrap();
    std::fs::create_dir(&b).unwrap();
    let t = tree(&[(&a, true), (&b, false)], &[], MAX_NODES);
    assert_eq!(t.folders(), 2);
    let (r0, r1) = (t.root_node(0).unwrap(), t.root_node(1).unwrap());
    assert_eq!((r0, r1, t.root_node(2)), (2, 3, None));
    let x = look(&t, r0, "x").unwrap();
    let y = look(&t, x.node, "y").unwrap();
    let f = look(&t, y.node, "f").unwrap();
    assert!(x.node > r1 && y.node > x.node && f.node > y.node);
    assert_eq!(f.size, 4);
    let w = t.walk(f.node).unwrap();
    assert_eq!(
        w.folder,
        Folder {
            index: 0,
            read_only: true
        }
    );
    assert_eq!(w.name, b"f");
    assert_eq!(
        sys::stat(w.object.as_fd()).unwrap().id,
        id_of(&a.join("x/y/f"))
    );
    let parent = w.parent.unwrap();
    assert_eq!(sys::stat(parent.as_fd()).unwrap().id, id_of(&a.join("x/y")));
    let root = t.walk(r1).unwrap();
    assert!(root.parent.is_none() && root.name.is_empty());
    assert_eq!(
        root.folder,
        Folder {
            index: 1,
            read_only: false
        }
    );
    assert_eq!(t.walk(TOP).err(), Some(errno::ROOT));
    assert_eq!(t.walk(999).err(), Some(errno::STALE));
    // The same name again is the same node, counted twice.
    assert_eq!(look(&t, y.node, "f").unwrap().node, f.node);
}

#[test]
fn a_host_move_or_replacement_makes_the_node_stale() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("r");
    std::fs::create_dir_all(root.join("dir")).unwrap();
    std::fs::write(root.join("dir/f"), b"1").unwrap();
    std::fs::write(root.join("g"), b"1").unwrap();
    let t = tree(&[(&root, true)], &[], MAX_NODES);
    let dir = look(&t, 2, "dir").unwrap();
    let f = look(&t, dir.node, "f").unwrap();
    let g = look(&t, 2, "g").unwrap();
    // Out of the folder: the node no longer resolves.
    std::fs::rename(root.join("dir"), d.path().join("out")).unwrap();
    assert_eq!(t.walk(f.node).err(), Some(errno::STALE));
    assert_eq!(t.walk(dir.node).err(), Some(errno::STALE));
    // Another object of the same name: not the recorded one.
    std::fs::create_dir(root.join("dir")).unwrap();
    std::fs::write(root.join("dir/f"), b"2").unwrap();
    assert_eq!(t.walk(f.node).err(), Some(errno::STALE));
    // The old `g` stays open: a file system may give its inode number to
    // the new `g` once it is gone. Such a reuse is the same path in the
    // same grant, so it opens nothing outside it.
    let old_g = std::fs::File::open(root.join("g")).unwrap();
    std::fs::remove_file(root.join("g")).unwrap();
    std::fs::write(root.join("g"), b"2").unwrap();
    assert_eq!(t.walk(g.node).err(), Some(errno::STALE));
    // A new LOOKUP gives a new node for the new object.
    let g2 = look(&t, 2, "g").unwrap();
    assert_ne!(g2.node, g.node);
    t.walk(g2.node).unwrap();
    drop(old_g);
    // A symlink in place of a directory on the path is never followed.
    std::fs::remove_dir_all(root.join("dir")).unwrap();
    symlink(d.path().join("out"), root.join("dir")).unwrap();
    assert_eq!(t.walk(f.node).err(), Some(errno::STALE));
}

#[test]
fn lookup_hides_links_special_files_iii_and_reserved_objects() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("r");
    std::fs::create_dir_all(root.join("state")).unwrap();
    std::fs::create_dir_all(root.join("sub/.III")).unwrap();
    std::fs::write(d.path().join("secret"), b"s").unwrap();
    symlink(d.path().join("secret"), root.join("link")).unwrap();
    symlink("sub", root.join("inner")).unwrap();
    nix::unistd::mkfifo(&root.join("fifo"), nix::sys::stat::Mode::S_IRWXU).unwrap();
    std::fs::write(root.join(".iii"), b"x").unwrap();
    let t = tree(&[(&root, false)], &[&root.join("state")], MAX_NODES);
    let w = t.walk(2).unwrap();
    for name in ["link", "inner", "fifo", ".iii", "state"] {
        assert_eq!(
            t.admit(&w.object, name.as_bytes()).err(),
            Some(errno::HIDDEN),
            "{name}"
        );
        assert_eq!(look(&t, 2, name).err(), Some(errno::HIDDEN), "{name}");
    }
    assert!(t.admit(&w.object, b"absent").unwrap().is_none());
    let sub = look(&t, 2, "sub").unwrap();
    assert_eq!(look(&t, sub.node, ".III").err(), Some(errno::HIDDEN));
    assert_eq!(check_name(b".iIi"), Err(errno::RESERVED));
    assert_eq!(check_name(b".iii2"), Ok(()));
    assert_eq!(
        t.walk_parent(sub.node, b".iii").err(),
        Some(errno::RESERVED)
    );
    assert_eq!(t.walk_parent(TOP, b"x").err(), Some(errno::ROOT));
    let (folder, fd) = t.walk_parent(sub.node, b"new").unwrap();
    assert!(!folder.read_only);
    assert_eq!(sys::stat(fd.as_fd()).unwrap().id, id_of(&root.join("sub")));
    // A reserved object is hidden even when the host fd reaches it.
    let state = File::open(root.join("state")).unwrap();
    assert_eq!(
        t.remember(2, b"state", &state.into()).err(),
        Some(errno::HIDDEN)
    );
}

#[test]
fn forget_drops_unused_records_and_keeps_the_parents_of_held_nodes() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("a/b")).unwrap();
    std::fs::write(d.path().join("a/b/f"), b"").unwrap();
    let t = tree(&[(d.path(), true)], &[], MAX_NODES);
    let a = look(&t, 2, "a").unwrap();
    let b = look(&t, a.node, "b").unwrap();
    let f = look(&t, b.node, "f").unwrap();
    assert_eq!(t.recorded(), 3);
    t.forget(a.node, 1);
    t.forget(b.node, 1);
    // `f` is held: its parents stay and it still walks.
    assert_eq!(t.recorded(), 3);
    t.walk(f.node).unwrap();
    t.forget(f.node, 5);
    assert_eq!(t.recorded(), 0);
    // Roots and TOP are permanent.
    t.forget(2, 1);
    t.forget(TOP, 1);
    t.walk(2).unwrap();
}

#[test]
fn a_full_node_table_is_enfile_and_frees_on_forget() {
    let d = tempfile::tempdir().unwrap();
    for n in ["a", "b", "c"] {
        std::fs::write(d.path().join(n), b"").unwrap();
    }
    let t = tree(&[(d.path(), true)], &[], 2);
    let a = look(&t, 2, "a").unwrap();
    look(&t, 2, "b").unwrap();
    assert_eq!(look(&t, 2, "c").err(), Some(errno::NODES));
    // A known node is counted, not added.
    look(&t, 2, "a").unwrap();
    t.forget(a.node, 2);
    look(&t, 2, "c").unwrap();
}

#[test]
fn renamed_nodes_follow_their_objects() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    std::fs::create_dir_all(r.join("p/q")).unwrap();
    std::fs::write(r.join("p/q/f"), b"f").unwrap();
    std::fs::write(r.join("g"), b"g").unwrap();
    std::fs::write(r.join("h"), b"h").unwrap();
    let t = tree(&[(r, false)], &[], MAX_NODES);
    let p = look(&t, 2, "p").unwrap();
    let q = look(&t, p.node, "q").unwrap();
    let f = look(&t, q.node, "f").unwrap();
    // A directory moves to another parent: its subtree follows.
    std::fs::rename(r.join("p/q"), r.join("q2")).unwrap();
    t.renamed((p.node, b"q"), (2, b"q2"), false);
    assert_eq!(t.walk(f.node).unwrap().name, b"f");
    assert_eq!(t.walk(q.node).unwrap().name, b"q2");
    // `p` lost its last recorded child; it goes once forgotten.
    t.forget(p.node, 1);
    assert_eq!(t.recorded(), 2);
    // Exchange swaps both names.
    let g = look(&t, 2, "g").unwrap();
    let h = look(&t, 2, "h").unwrap();
    exchange(&r.join("g"), &r.join("h"));
    t.renamed((2, b"g"), (2, b"h"), true);
    assert_eq!(t.walk(g.node).unwrap().name, b"h");
    assert_eq!(t.walk(h.node).unwrap().name, b"g");
    // A plain rename over `h`: the old `h` node is stale, `g` follows.
    std::fs::rename(r.join("h"), r.join("g")).unwrap();
    t.renamed((2, b"h"), (2, b"g"), false);
    assert_eq!(t.walk(g.node).unwrap().name, b"g");
    assert_eq!(t.walk(h.node).err(), Some(errno::STALE));
    // An unlinked name keeps its node until FORGET; the walk is stale.
    std::fs::remove_file(r.join("g")).unwrap();
    t.removed(2, b"g");
    assert_eq!(t.walk(g.node).err(), Some(errno::STALE));
}

#[test]
fn handles_check_their_file_at_every_use() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    std::fs::write(r.join("f"), b"f").unwrap();
    std::fs::create_dir(r.join("dir")).unwrap();
    let t = tree(&[(r, true)], &[], MAX_NODES);
    let f = look(&t, 2, "f").unwrap();
    let h = t
        .open_handle(f.node, File::open(r.join("f")).unwrap(), false)
        .unwrap();
    let (folder, file) = t.handle(h).unwrap();
    assert!(folder.read_only);
    assert_eq!(sys::stat(file.as_fd()).unwrap().id, id_of(&r.join("f")));
    // A handle on another object than its node's: refused.
    let wrong = t
        .open_handle(f.node, File::open(r.join("dir")).unwrap(), false)
        .unwrap();
    assert_eq!(t.handle(wrong).err(), Some(errno::STALE));
    std::fs::rename(r.join("f"), r.join("moved")).unwrap();
    assert_eq!(t.handle(h).err(), Some(errno::STALE));
    t.release(h).unwrap();
    assert_eq!(t.release(h), Err(libc::EBADF));
    assert_eq!(t.handle(h).err(), Some(libc::EBADF));
    let dir = look(&t, 2, "dir").unwrap();
    let dh = t
        .open_dir(dir.node, File::open(r.join("dir")).unwrap().into())
        .unwrap();
    t.dir(dh).unwrap();
    t.close_all();
    assert_eq!(t.dir(dh).err(), Some(libc::EBADF));
}

/// The host mode shows: set-ID bits (rev 3.5: a chmod sends them back to
/// keep them) and, in a read-only folder, the write bits (rev 3.6b).
#[test]
fn attributes_show_the_host_mode() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("f");
    std::fs::write(&f, b"").unwrap();
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o6775)).unwrap();
    for (read_only, mode) in [(true, 0o6775), (false, 0o6775)] {
        let t = tree(&[(d.path(), read_only)], &[], MAX_NODES);
        let a = look(&t, 2, "f").unwrap();
        assert_eq!(a.mode, crate::folder_proxy::sys::mode::S_IFREG | mode);
        let w = t.walk(a.node).unwrap();
        assert_eq!(t.attr(a.node, &w.object).unwrap().mode, a.mode);
    }
}

#[test]
fn names_that_strip_to_iii_are_reserved_and_hidden() {
    let d = tempfile::tempdir().unwrap();
    let names = [".iii.", ".III ", ".iii..", ".iIi. ."];
    for n in names.iter().chain(&["x.iii.", ".iii2."]) {
        std::fs::write(d.path().join(n), b"").unwrap();
    }
    let t = tree(&[(d.path(), false)], &[], MAX_NODES);
    let root = t.root_node(0).unwrap();
    for n in names {
        assert_eq!(check_name(n.as_bytes()), Err(errno::RESERVED), "{n:?}");
        assert_eq!(look(&t, root, n).err(), Some(errno::HIDDEN), "{n:?}");
    }
    for n in ["x.iii.", ".iii2.", "iii.", ". .iii"] {
        assert_eq!(check_name(n.as_bytes()), Ok(()), "{n:?}");
    }
    assert!(look(&t, root, "x.iii.").is_ok());
    assert!(look(&t, root, ".iii2.").is_ok());
}

#[test]
fn every_folder_root_is_known_by_its_identity() {
    let d = tempfile::tempdir().unwrap();
    let (a, b) = (d.path().join("a"), d.path().join("b"));
    std::fs::create_dir_all(a.join("sub")).unwrap();
    std::fs::create_dir(&b).unwrap();
    let t = tree(&[(&a, true), (&b, false)], &[], MAX_NODES);
    assert!(t.is_root(id_of(&a)) && t.is_root(id_of(&b)));
    assert!(!t.is_root(id_of(&a.join("sub"))) && !t.is_root(id_of(d.path())));
}
