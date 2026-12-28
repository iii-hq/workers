//! Only the trusted pre-VM helper writes these bytes. An absent or unexpected
//! byte identifies an unconfirmed operation, never a successfully installed VM.
use super::{VmStage, attempting, entry};
use std::io;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const CHECKPOINTS: &[(u8, VmStage)] = &[
    (b'V', VmStage::ChildFrame),
    (b'N', VmStage::DescriptorInventory),
    (b'U', VmStage::NamespaceCreation),
    (b'M', VmStage::IdentityMaps),
    (b'R', VmStage::PrivateStageInputs),
    (b'T', VmStage::PrivateMountTree),
    (b'P', VmStage::KvmLocalPin),
    (b'K', VmStage::KvmBind),
    (b'A', VmStage::KvmMountFlags),
    (b'Q', VmStage::ProcFdBind),
    (b'I', VmStage::LowerBind),
    (b'W', VmStage::WorkspaceBind),
    (b'C', VmStage::ReadOnlyBootstrap),
    (b'L', VmStage::PrivilegeDrop),
    (b'S', VmStage::ConfinedExports),
    (b'F', VmStage::Seccomp),
    (b'H', VmStage::FilteredRoot),
    (b'B', VmStage::VmmBuild),
    (entry::PLACED, VmStage::VmmPlacement),
];

/// The VMM writes this in place of `V` when its entry has inheritable or
/// ambient capabilities (`confined::enter`). A refused namespace step or map
/// write is the missing `U` or `M` that follows.
fn helper_failure(byte: u8) -> Option<VmStage> {
    match byte {
        b'c' => Some(VmStage::InheritedCapabilities),
        _ => None,
    }
}

/// Send the setup frame, then follow the progress bytes. The signed door
/// can refuse and exit before the VMM reads the frame, so the write can fail
/// with EPIPE: a failure byte, if any, still names the stage.
pub(in crate::cli::sealed_vm) async fn deliver(
    mut input: impl AsyncWrite + Unpin,
    frame: &[u8],
    mut status: impl AsyncRead + Unpin,
) -> io::Result<()> {
    let sent = async {
        input.write_u32(frame.len() as u32).await?;
        input.write_all(frame).await
    }
    .await;
    drop(input);
    match sent {
        Ok(()) => checkpoints(status).await,
        Err(e) => {
            if e.kind() == io::ErrorKind::BrokenPipe
                && let Ok(byte) = status.read_u8().await
                && let Some(stage) = helper_failure(byte)
            {
                attempting(stage);
            }
            Err(e)
        }
    }
}

pub(in crate::cli::sealed_vm) async fn checkpoints(
    mut status: impl AsyncRead + Unpin,
) -> io::Result<()> {
    for &(expected, stage) in CHECKPOINTS {
        attempting(stage);
        let byte = status.read_u8().await?;
        if byte != expected {
            let detail = match expected {
                entry::PLACED => entry::failure_stage(byte),
                b'V' => helper_failure(byte),
                // A failed build: the macOS VMM builds before this step
                // (Seatbelt), so it writes a VMM byte here.
                #[cfg(sealed_hvf)]
                b'F' => entry::failure_stage(byte),
                _ => None,
            };
            if let Some(detail) = detail {
                attempting(detail);
            }
            return Err(io::Error::other("invalid private VMM checkpoint"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::sealed_vm::observe_install;
    use crate::sealed::control::{self, RootStepReason, StartupFailure};
    use iii_network::seal::SealRun;

    async fn reported(transcript: &[u8]) -> Option<StartupFailure> {
        observe_install(async {
            checkpoints(transcript)
                .await
                .map_err(|_| StartupFailure::Preparation)
        })
        .await
        .err()
    }

    #[tokio::test]
    async fn the_vmm_failure_bytes_name_the_entry_and_namespace_steps() {
        for (transcript, stage) in [
            (&b"c"[..], VmStage::InheritedCapabilities),
            (b"VN", VmStage::NamespaceCreation),
            (b"VNU", VmStage::IdentityMaps),
            // The v1 copy's bytes name nothing now.
            (b"u", VmStage::ChildFrame),
            (b"m", VmStage::ChildFrame),
            (b"x", VmStage::ChildFrame),
        ] {
            assert_eq!(
                reported(transcript).await,
                Some(StartupFailure::VmStage(stage))
            );
        }
        // Only in place of the first byte.
        assert_eq!(
            reported(b"VNUMc").await,
            Some(StartupFailure::VmStage(VmStage::PrivateStageInputs))
        );
    }

    /// macOS builds the VM before Seatbelt: a build failure's byte in the
    /// `F` slot names the build's stage; a Seatbelt failure (no byte) stays
    /// the `F` stage.
    #[cfg(sealed_hvf)]
    #[tokio::test]
    async fn a_build_failure_in_the_seatbelt_slot_names_its_stage() {
        let before_f = b"VNUMRTPKAQIWCLS";
        for (byte, stage) in [(b'f', VmStage::VmmFirmware), (b'd', VmStage::VmmDevices)] {
            let built = [&before_f[..], &[byte]].concat();
            assert_eq!(reported(&built).await, Some(StartupFailure::VmStage(stage)));
        }
        assert_eq!(
            reported(before_f).await,
            Some(StartupFailure::VmStage(VmStage::Seccomp))
        );
        // Anywhere else it names nothing more.
        let early = [&before_f[..3], b"f"].concat();
        assert_eq!(
            reported(&early).await,
            Some(StartupFailure::VmStage(VmStage::IdentityMaps))
        );
    }

    #[tokio::test]
    async fn a_child_that_exits_before_the_frame_still_names_its_stage() {
        use std::process::{Command, Stdio};
        use tokio::net::unix::pipe::{Receiver, Sender};
        // `held`: another process still holds the read end. A spawn in a
        // parallel test (or in the adapter) can hold a copy of every
        // descriptor until its exec. Then the write succeeds, and the
        // progress bytes name the stage: the same failure byte, or no byte
        // at all (the frame was not confirmed).
        for held in [false, true] {
            for (script, stage) in [
                ("printf c; exit 1", VmStage::InheritedCapabilities),
                // The door's refusal: no byte, exit 2 to 6.
                ("exit 2", VmStage::SetupPipe),
                ("exit 5", VmStage::SetupPipe),
            ] {
                let (reader, input) = std::io::pipe().unwrap();
                let copy = held.then(|| reader.try_clone().unwrap());
                let mut child = Command::new("/bin/sh")
                    .args(["-c", script])
                    .env_clear()
                    .stdin(Stdio::from(reader))
                    .stdout(Stdio::piped())
                    .spawn()
                    .unwrap();
                let status = child.stdout.take().unwrap();
                // The copy is gone before the frame.
                child.wait().unwrap();
                let input = Sender::from_owned_fd(std::os::fd::OwnedFd::from(input)).unwrap();
                let status = Receiver::from_owned_fd(status.into()).unwrap();
                let mut raced = false;
                let reported = observe_install(async {
                    attempting(VmStage::SetupPipe);
                    let sent = deliver(input, b"{}", status).await;
                    let error = sent.expect_err("frame write after exit");
                    raced = error.kind() != io::ErrorKind::BrokenPipe;
                    if raced {
                        assert!(matches!(
                            error.kind(),
                            io::ErrorKind::Other | io::ErrorKind::UnexpectedEof
                        ));
                    }
                    Err::<(), _>(StartupFailure::Preparation)
                })
                .await;
                // Unheld, only a parallel spawn can make the write succeed.
                assert!(raced || !held, "{script}: a held read end gives no EPIPE");
                let stage = match (raced, stage) {
                    (true, VmStage::SetupPipe) => VmStage::ChildFrame,
                    (_, stage) => stage,
                };
                assert_eq!(reported.err(), Some(StartupFailure::VmStage(stage)));
                drop(copy);
            }
        }
    }

    #[tokio::test]
    async fn a_typed_refusal_is_not_replaced_by_a_stage() {
        for typed in [
            StartupFailure::RootStep(RootStepReason::Absent),
            StartupFailure::Destination {
                index: 1,
                fault: iii_network::seal::DestinationFault::Temporary,
            },
        ] {
            let refused = observe_install(async {
                attempting(VmStage::SealedNetwork);
                Err::<(), _>(typed)
            })
            .await;
            assert_eq!(refused.err(), Some(typed));
        }
        let other = observe_install(async {
            attempting(VmStage::Image);
            Err::<(), _>(StartupFailure::Preparation)
        })
        .await;
        assert_eq!(other.err(), Some(StartupFailure::VmStage(VmStage::Image)));
    }

    #[tokio::test]
    async fn incomplete_or_invalid_progress_returns_only_the_expected_stage() {
        // A fixed child transcript, not a real process or a filter installation.
        let transcript = b"VNUMRTPKAQIWCLSFHBX";
        checkpoints(transcript.as_slice()).await.unwrap();
        for (n, &(_, stage)) in CHECKPOINTS.iter().enumerate() {
            let prefix = &transcript[..n];
            for tail in [b"".as_slice(), b"private fixture text", b"f"] {
                let input = [prefix, tail].concat();
                let run = SealRun {
                    vm_id: "fixture".into(),
                    instance: 1,
                    seal_id: "a".repeat(32),
                };
                let (boot, manager) = tokio::io::duplex(128);
                let install = control::install_and_wait(boot, run.clone(), |_| async {
                    observe_install(async {
                        checkpoints(input.as_slice())
                            .await
                            .map_err(|_| StartupFailure::Preparation)?;
                        panic!("incomplete transcript accepted")
                    })
                    .await
                    .map_err(Into::into)
                });
                let (result, reply) = tokio::join!(install, control::await_install(manager, run));
                // macOS: a failed build's byte in the `F` slot too.
                let failed_build = stage == VmStage::VmmPlacement
                    || (cfg!(sealed_hvf) && stage == VmStage::Seccomp);
                let reported = if failed_build && tail == b"f" {
                    VmStage::VmmFirmware
                } else {
                    stage
                };
                let expected = || Some(control::Error::Startup(StartupFailure::VmStage(reported)));
                assert_eq!(result.err(), expected());
                assert_eq!(reply.err(), expected());
            }
        }
    }
}
