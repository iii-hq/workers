// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::{
    Lease, PinId, ReadAttempt, ReadOffer, SealRun, denied, lease, lock,
    persistent::Persistent,
    placement::Project,
    session::{Proof, Session},
};
use std::{
    fs::File,
    io,
    num::NonZeroU64,
    sync::{Arc, Mutex, Weak, mpsc},
    thread::{self, JoinHandle},
    time::Duration,
};
use uuid::Uuid;

struct Live {
    store: Persistent,
    proof: Arc<Proof>,
    folder: PinId,
    generation: NonZeroU64,
}
impl Live {
    fn check(&self) -> io::Result<()> {
        self.proof.check()?;
        if self.store.owner.generation()? != self.generation {
            return Err(denied("retired publisher"));
        }
        self.store.owner.checkpoint()?;
        Ok(())
    }
    /// Shutdown is serialized with authorization. Advance closes and joins an
    /// already handed-out view before the monitor may change any mount placement.
    fn retire(&self) -> io::Result<()> {
        let result = self.store.owner.advance(self.generation);
        lock(&self.store.owner.policy)?.retired = true;
        result.map(|_| ())
    }
}

pub(in crate::folder_host) struct MountedOwner {
    live: Arc<Live>,
    enrolled: bool,
    shutdown_failed: bool,
    stop: Option<mpsc::Sender<()>>,
    task: Option<JoinHandle<io::Result<()>>>,
}
impl MountedOwner {
    pub(in crate::folder_host) fn provision(project: &File) -> io::Result<Self> {
        // Fail before touching persistent state or starting even a helper process.
        let project = Project::verify(project)?;
        let store = Persistent::open()?;
        let (mut session, folder) = Session::start(project, store.owner.publisher())?;
        let proof = Arc::new(session.proof()?);
        let generation = store.owner.generation()?;
        let live = Arc::new(Live {
            store,
            proof,
            folder,
            generation,
        });
        live.check()?;
        let watch = live.clone();
        let (stop, rx) = mpsc::channel();
        let task = thread::Builder::new()
            .name("iii-note-mount".into())
            .spawn(move || {
                session.armed();
                let result = loop {
                    match rx.recv_timeout(Duration::from_millis(200)) {
                        Ok(_) | Err(mpsc::RecvTimeoutError::Disconnected) => break Ok(()),
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if let Err(e) = session.active().and_then(|_| watch.check()) {
                                break Err(e);
                            }
                        }
                    }
                };
                let drain = watch.retire();
                if drain.is_ok() {
                    session.drained();
                }
                let cleanup = session.stop();
                drain?;
                cleanup?;
                result
            })?;
        Ok(Self {
            live,
            enrolled: false,
            shutdown_failed: false,
            stop: Some(stop),
            task: Some(task),
        })
    }
    pub(in crate::folder_host) fn placement(
        &self,
    ) -> io::Result<(String, PinId, PinId, NonZeroU64)> {
        self.live.check()?;
        let placement = &self.live.proof.placement;
        Ok((
            placement.name.clone(),
            placement.project.id,
            self.live.folder,
            self.live.generation,
        ))
    }
    pub(in crate::folder_host) fn enroll(
        &mut self,
        run: SealRun,
        generation: NonZeroU64,
    ) -> io::Result<MountedGrant> {
        self.live.check()?;
        if self.enrolled || generation != self.live.generation {
            return Err(denied("stale or consumed mount reservation"));
        }
        self.enrolled = true;
        Ok(MountedGrant {
            live: Arc::downgrade(&self.live),
            reserved: Mutex::new(Some(run)),
        })
    }
    pub(in crate::folder_host) fn initiate_revocation(&mut self) -> io::Result<()> {
        drop(self.stop.take());
        if let Some(task) = self.task.take() {
            self.shutdown_failed = true;
            task.join()
                .map_err(|_| io::Error::other("publisher supervisor panicked"))??;
            self.shutdown_failed = false;
        }
        if self.shutdown_failed {
            return Err(denied("publisher teardown was not confirmed"));
        }
        Ok(())
    }
}
impl Drop for MountedOwner {
    fn drop(&mut self) {
        let _ = self.initiate_revocation();
    }
}

/// No public fields, from_parts, logical-store conversion or constructor taking
/// externally chosen directory pins. One failure also consumes the reservation.
pub(in crate::folder_host) struct MountedGrant {
    live: Weak<Live>,
    reserved: Mutex<Option<SealRun>>,
}
fn consume(
    slot: &Mutex<Option<SealRun>>,
    attempt: &ReadAttempt,
    project: PinId,
    folder: PinId,
) -> io::Result<()> {
    let run = lock(slot)?
        .take()
        .ok_or_else(|| denied("consumed mount enrollment"))?;
    if run != attempt.run
        || project != attempt.project
        || folder != attempt.folder
        || attempt.challenge.get_version_num() != 4
        || attempt.challenge.get_variant() != uuid::Variant::RFC4122
    {
        return Err(denied(
            "attempt is not for the reserved run and mounted pins",
        ));
    }
    Ok(())
}
impl MountedGrant {
    pub(in crate::folder_host) fn authorize(&self, attempt: &ReadAttempt) -> io::Result<Lease> {
        let live = self
            .live
            .upgrade()
            .ok_or_else(|| denied("publisher has retired"))?;
        let owner = &live.store.owner;
        let mut policy = lock(&owner.policy)?;
        consume(
            &self.reserved,
            attempt,
            live.proof.placement.project.id,
            live.folder,
        )?;
        if policy.retired || policy.generation != live.generation || policy.active.is_some() {
            return Err(denied("inactive mount enrollment"));
        }
        live.proof.check()?;
        owner.checkpoint()?;
        let serving = lease::Serving::with_proof(owner.publisher(), Some(live.proof.clone()))?;
        policy.active = Some(serving.clone());
        Ok(Lease::new(
            ReadOffer {
                attempt: attempt.clone(),
                generation: live.generation,
                lease: Uuid::new_v4(),
            },
            serving,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run() -> SealRun {
        SealRun {
            vm_id: "notes".into(),
            instance: 1.try_into().unwrap(),
            seal_id: "a".repeat(32).try_into().unwrap(),
        }
    }
    #[test]
    fn ordinary_project_refused_without_mutation() {
        let dir = tempfile::tempdir().unwrap();
        assert!(MountedOwner::provision(&File::open(dir.path()).unwrap()).is_err());
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }
    // This test is intentionally never an ordinary developer or CI test. A
    // separately provisioned, disposable host must provide the real profile.
    #[test]
    #[ignore = "requires dedicated host project, state, FUSE and publisher group"]
    fn qualified_host_serves_edits_and_retires_before_recovering() -> io::Result<()> {
        if std::env::var_os("III_TEST_DISPOSABLE_NOTE_MOUNT").as_deref()
            != Some(std::ffi::OsStr::new("yes"))
        {
            return Err(denied("qualification fixture was not selected"));
        }
        let path = std::path::Path::new(super::super::placement::PROJECT);
        let project = File::open(path)?;
        let name = Uuid::new_v4().simple().to_string();
        let mut previous = None;
        for expected in [b"one", b"two"] {
            let mut owner = MountedOwner::provision(&project)?;
            let (folder, _, _, generation) = owner.placement()?;
            let folder = path.join(folder);
            let note = folder.join(&name);
            if previous.is_none() {
                std::fs::write(&note, b"one")?;
            }
            if let Some(old) = previous {
                assert!(generation > old);
            }
            previous = Some(generation);
            let mut run = run();
            run.seal_id = Uuid::new_v4().simple().to_string().try_into().unwrap();
            let grant = owner.enroll(run.clone(), generation)?;
            assert!(owner.enroll(run.clone(), generation).is_err());
            let attempt = ReadAttempt::fresh(
                run,
                PinId::from_pin(&File::open(path)?)?,
                PinId::from_pin(&File::open(&folder)?)?,
            );
            let lease = grant.authorize(&attempt)?;
            lease.offer().check_attempt(&attempt)?;
            assert!(grant.authorize(&attempt).is_err());
            let mut view = lease.open_view()?;
            assert_eq!(
                super::super::tests::read_note(&mut view, name.as_bytes())?,
                expected
            );
            std::fs::write(&note, b"two")?;
            assert_eq!(
                super::super::tests::read_note(&mut view, name.as_bytes())?,
                b"two"
            );
            owner.initiate_revocation()?;
            assert!(super::super::tests::read_note(&mut view, name.as_bytes()).is_err());
            assert!(!note.try_exists()?);
        }
        Ok(())
    }
    #[test]
    fn binding_is_exact_and_a_mismatch_consumes_the_slot() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let pin = |p| PinId::from_pin(&File::open(p).unwrap()).unwrap();
        let project = pin(a.path());
        let folder = pin(b.path());
        for index in 0..5 {
            let slot = Mutex::new(Some(run()));
            let exact = ReadAttempt::fresh(run(), project, folder);
            let mut attempt = exact.clone();
            match index {
                0 => attempt.folder = project,
                1 => attempt.project = folder,
                2 => attempt.run.vm_id.push('x'),
                3 => attempt.challenge = Uuid::nil(),
                _ => (),
            }
            assert_eq!(
                consume(&slot, &attempt, project, folder).is_ok(),
                index == 4
            );
            assert!(consume(&slot, &exact, project, folder).is_err());
        }
    }
}
