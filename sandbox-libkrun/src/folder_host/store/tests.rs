// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! These are store-domain credentials, NOT proof of a host mount or kernel
//! provisioning. The positive path uses the production issuer and real socket
//! handoff. The negative test supplies actual directory pins.
use super::super::service;
use super::*;
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    net::Shutdown,
    thread,
};

fn run() -> SealRun {
    SealRun {
        vm_id: "notebook".into(),
        instance: 1.try_into().unwrap(),
        seal_id: "a".repeat(32).try_into().unwrap(),
    }
}
fn setup() -> (tempfile::TempDir, File, Owner) {
    let dir = tempfile::tempdir().unwrap();
    let fd = File::open(dir.path()).unwrap();
    let owner = Owner::provision(&fd).unwrap();
    (dir, fd, owner)
}
fn request(s: &mut UnixStream, op: Value) -> Value {
    let bytes = serde_json::to_vec(&op).unwrap();
    s.write_all(&(bytes.len() as u32).to_be_bytes()).unwrap();
    s.write_all(&bytes).unwrap();
    let mut header = [0; 4];
    s.read_exact(&mut header).unwrap();
    let mut reply = vec![0; u32::from_be_bytes(header) as usize];
    s.read_exact(&mut reply).unwrap();
    serde_json::from_slice(&reply).unwrap()
}
pub(super) fn read_note(view: &mut UnixStream, name: &[u8]) -> io::Result<Vec<u8>> {
    view.write_all(&[2, name.len() as u8])?;
    view.write_all(name)?;
    let mut status = [0];
    view.read_exact(&mut status)?;
    if status != [0] {
        return Err(io::ErrorKind::NotFound.into());
    }
    let mut attr = [0; 16];
    view.read_exact(&mut attr)?;
    view.write_all(&[4])?;
    view.write_all(&attr[..8])?;
    view.write_all(&0u64.to_be_bytes())?;
    view.write_all(&65536u32.to_be_bytes())?;
    view.read_exact(&mut status)?;
    if status != [0] {
        return Err(io::ErrorKind::NotFound.into());
    }
    let mut header = [0; 4];
    view.read_exact(&mut header)?;
    let mut out = vec![0; u32::from_be_bytes(header) as usize];
    view.read_exact(&mut out)?;
    Ok(out)
}

#[test]
fn publisher_to_private_issuer_view_sees_notes_until_control_disconnect() {
    let (_dir, _fd, owner) = setup();
    let (mut host, server) = UnixStream::pair().unwrap();
    let publisher = owner.publisher();
    let writer = thread::spawn(move || publisher.serve_writer(server));
    let create = |name: &str| json!({"op":"Create","name":hex::encode(name)});
    let write = |node: u64, data: &str| json!({"op":"Write","node":node,"offset":0,"bytes":hex::encode(data)});
    let jan = request(&mut host, create("jan.csv"))["ok"]
        .as_u64()
        .unwrap();
    assert_eq!(
        request(&mut host, write(jan, "January")),
        json!({"ok":null})
    );
    let (attempt, control, _, issuer) = owner.issue(run(), owner.generation().unwrap()).unwrap();
    let (offer, mut view) = service::request_view(&control, &attempt).unwrap();
    assert_eq!(offer.generation, owner.generation().unwrap());
    assert_eq!(read_note(&mut view, b"jan.csv").unwrap(), b"January");
    assert!(read_note(&mut view, b"feb.csv").is_err());
    let feb = request(&mut host, create("feb.csv"))["ok"]
        .as_u64()
        .unwrap();
    assert_eq!(
        request(&mut host, write(feb, "February")),
        json!({"ok":null})
    );
    assert_eq!(read_note(&mut view, b"feb.csv").unwrap(), b"February");
    assert_eq!(
        request(&mut host, json!({"op":"Truncate","node":jan,"size":0})),
        json!({"ok":null})
    );
    assert_eq!(request(&mut host, write(jan, "edited")), json!({"ok":null}));
    assert_eq!(read_note(&mut view, b"jan.csv").unwrap(), b"edited");
    for name in [".IiI", "x/y", "..", ".", "bad\0name"] {
        assert_eq!(request(&mut host, create(name))["errno"], libc::EACCES);
        assert!(read_note(&mut view, name.as_bytes()).is_err());
    }
    drop(control);
    issuer.join().unwrap().unwrap();
    assert!(read_note(&mut view, b"jan.csv").is_err());
    drop(host);
    writer.join().unwrap().unwrap();
}

#[test]
fn directory_pins_wrong_run_new_challenge_and_stale_generation_never_enroll() {
    let (dir, project, owner) = setup();
    let folder = dir.path().join("operator");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("untouched"), b"private").unwrap();
    for which in 0..4 {
        let expected = owner.generation().unwrap();
        let (mut a, c, _, task) = owner.issue(run(), expected).unwrap();
        match which {
            0 => {
                a.project = PinId::from_pin(&project).unwrap();
                a.folder = PinId::from_pin(&File::open(&folder).unwrap()).unwrap();
            }
            1 => {
                a.run.instance = 2.try_into().unwrap();
            }
            2 => {
                a = ReadAttempt::fresh(a.run, a.project, a.folder);
            }
            _ => {
                owner.advance(owner.generation().unwrap()).unwrap();
            }
        }
        assert!(service::request_view(&c, &a).is_err());
        assert!(task.join().unwrap().is_err());
        assert!(owner.issue(run(), expected).is_err());
    }
    assert_eq!(fs::read(folder.join("untouched")).unwrap(), b"private");
}

#[test]
fn durable_checkpoint_is_data_only_and_modified_backing_is_never_adopted() {
    let (dir, fd, owner) = setup();
    owner.persist_new(&fd, "checkpoint".as_ref()).unwrap();
    let old = owner.checkpoint().unwrap();
    let notes = owner.publisher();
    let id = notes.create(b"note").unwrap();
    notes.write(id, 0, b"one").unwrap();
    let image = dir.path().join("checkpoint");
    let anchor = owner.checkpoint().unwrap();
    assert!(owner.persist_new(&fd, "checkpoint".as_ref()).is_err());
    let image_fd = File::open(&image).unwrap();
    assert!(Owner::recover(&fd, &image_fd, old).is_err());
    let recovered = Owner::recover(&fd, &image_fd, anchor).unwrap();
    let (a, c, _, t) = recovered
        .issue(run(), recovered.generation().unwrap())
        .unwrap();
    let (_, mut view) = service::request_view(&c, &a).unwrap();
    assert_eq!(read_note(&mut view, b"note").unwrap(), b"one");
    fs::write(image, b"iiiNote1").unwrap();
    assert!(Owner::recover(&fd, &image_fd, anchor).is_err());
    assert_eq!(read_note(&mut view, b"note").unwrap(), b"one");
    drop(recovered);
    assert!(read_note(&mut view, b"note").is_err());
    drop(c);
    t.join().unwrap().unwrap();
}

#[test]
fn terminal_generation_drains_without_reauthorizing() {
    let (_dir, _fd, owner) = setup();
    let last = NonZeroU64::MAX;
    owner.policy.lock().unwrap().generation = last;
    let serving = lease::Serving::start(owner.publisher()).unwrap();
    owner.policy.lock().unwrap().active = Some(serving);
    owner.retire(last).unwrap().unwrap();
    assert_eq!(owner.generation().unwrap(), last);
    assert!(owner.issue(run(), last).is_err());
}

#[test]
fn sync_rpc_declines_failed_checkpoint() {
    let (dir, fd, owner) = setup();
    owner.persist_new(&fd, "image".as_ref()).unwrap();
    let checkpoint = owner.checkpoint().unwrap();
    let path = dir.path().join("receipt");
    checkpoint.save(&File::create(&path).unwrap()).unwrap();
    owner
        .resume_writes(
            File::options()
                .write(true)
                .open(dir.path().join("image"))
                .unwrap(),
            File::open(path).unwrap(),
            checkpoint,
        )
        .unwrap();
    let (mut peer, server) = UnixStream::pair().unwrap();
    let publisher = owner.publisher();
    let task = thread::spawn(move || publisher.serve_writer(server));
    assert_eq!(request(&mut peer, json!({"op":"Sync"})), json!({"ok":null}));
    assert!(owner.publisher().create(b"note").is_err());
    assert_eq!(
        request(&mut peer, json!({"op":"Sync"})),
        json!({"errno":libc::EIO})
    );
    drop(peer);
    task.join().unwrap().unwrap();
}

#[test]
fn retiring_a_partial_operation_interrupts_the_endpoint_and_it_never_revives() {
    let (_dir, _fd, owner) = setup();
    let id = owner.publisher().create(b"note").unwrap();
    owner.publisher().write(id, 0, b"data").unwrap();
    let (a, c, _, task) = owner.issue(run(), owner.generation().unwrap()).unwrap();
    let (_, mut old) = service::request_view(&c, &a).unwrap();
    old.write_all(&[4, 0]).unwrap();
    owner.advance(owner.generation().unwrap()).unwrap();
    drop(c);
    task.join().unwrap().unwrap();
    let (b, control, _, task) = owner.issue(run(), owner.generation().unwrap()).unwrap();
    let (_, mut new) = service::request_view(&control, &b).unwrap();
    assert_eq!(read_note(&mut new, b"note").unwrap(), b"data");
    assert!(read_note(&mut old, b"note").is_err());
    control.shutdown(Shutdown::Both).unwrap();
    task.join().unwrap().unwrap();
}

#[test]
fn an_enrolled_authority_and_its_filtered_endpoint_are_both_single_use() {
    let (_dir, _fd, owner) = setup();
    let (attempt, control, _, issuer) = owner.issue(run(), owner.generation().unwrap()).unwrap();
    // The in-process administrator is the trusted caller in this ordered test.
    // A remote peer cannot acquire the authority object from either socket.
    let authority = owner.policy.lock().unwrap().issuer.upgrade().unwrap();
    let lease = authority.authorize(&attempt).unwrap();
    let mut view = lease.open_view().unwrap();
    assert!(lease.open_view().is_err());
    assert!(authority.authorize(&attempt).is_err());
    let g = owner.generation().unwrap();
    assert!(owner.issue(run(), g).is_err());
    assert_eq!(owner.generation().unwrap(), g);
    lease.revoke().unwrap();
    lease.revoke().unwrap();
    assert!(lease.open_view().is_err());
    assert!(read_note(&mut view, b"note").is_err());
    assert!(authority.authorize(&attempt).is_err());
    drop(control);
    assert!(issuer.join().unwrap().is_err());
}
