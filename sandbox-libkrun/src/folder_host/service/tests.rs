// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;
use crate::folder_host::store::Owner;
use crate::wire::SealRun;
use std::fs::File;

fn run() -> SealRun {
    SealRun {
        vm_id: "folder-owner".into(),
        instance: 1.try_into().unwrap(),
        seal_id: "00000000000040008000000000000001"
            .to_owned()
            .try_into()
            .unwrap(),
    }
}

#[test]
fn authentic_store_drains_a_transferred_view_on_control_loss() -> io::Result<()> {
    let scratch = tempfile::tempdir()?;
    let owner = Owner::provision(&File::open(scratch.path())?)?;
    let (enrollment, control, _, issuer) = owner.issue(run(), owner.generation()?)?;
    // The provisioned opaque-note enrollment is *not* a VFS directory grant.
    let (_, mut view) = request_view(&control, &enrollment)?;
    drop(control);
    issuer.join().unwrap()?;
    view.set_read_timeout(Some(HANDSHAKE))?;
    assert_eq!(view.read(&mut [0])?, 0);
    Ok(())
}

#[test]
fn failing_to_ack_a_received_view_revokes_it_even_if_the_recipient_keeps_it() -> io::Result<()> {
    let scratch = tempfile::tempdir()?;
    let owner = Owner::provision(&File::open(scratch.path())?)?;
    let (enrollment, control, _, issuer) = owner.issue(run(), owner.generation()?)?;
    let end = Instant::now() + HANDSHAKE;
    frame::write(&control, &enrollment, end)?;
    let offer: ReadOffer = frame::read(&control, end)?;
    offer.check_attempt(&enrollment)?;
    let mut view = transfer::receive(&control)?;
    drop(control);
    assert!(issuer.join().unwrap().is_err());
    view.set_read_timeout(Some(HANDSHAKE))?;
    assert_eq!(view.read(&mut [0])?, 0);
    Ok(())
}
