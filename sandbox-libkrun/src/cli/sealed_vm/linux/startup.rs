//! Only the trusted pre-VM helper writes these bytes. An absent or unexpected
//! byte identifies an unconfirmed operation, never a successfully installed VM.
use super::{VmStage, attempting, entry};
use std::io;
use tokio::io::{AsyncRead, AsyncReadExt};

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

/// The root step's VMM copy writes one of these in place of `V` when its
/// entry has inherited capabilities or the kernel refuses its namespace step
/// (`vmm_ns.rs` in iii-init).
fn helper_failure(byte: u8) -> Option<VmStage> {
    match byte {
        b'c' => Some(VmStage::InheritedCapabilities),
        b'u' => Some(VmStage::NamespaceCreation),
        b'm' => Some(VmStage::IdentityMaps),
        _ => None,
    }
}

pub(super) async fn checkpoints(mut status: impl AsyncRead + Unpin) -> io::Result<()> {
    for &(expected, stage) in CHECKPOINTS {
        attempting(stage);
        let byte = status.read_u8().await?;
        if byte != expected {
            let detail = match expected {
                entry::PLACED => entry::failure_stage(byte),
                b'V' => helper_failure(byte),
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
    use crate::sealed::control::{self, StartupFailure};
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
    async fn the_vmm_copy_failure_bytes_name_the_namespace_step() {
        for (byte, stage) in [
            (b'c', VmStage::InheritedCapabilities),
            (b'u', VmStage::NamespaceCreation),
            (b'm', VmStage::IdentityMaps),
            (b'x', VmStage::ChildFrame),
        ] {
            assert_eq!(
                reported(&[byte]).await,
                Some(StartupFailure::VmStage(stage))
            );
        }
        // Only in place of the first byte: later they are not the copy's.
        assert_eq!(
            reported(b"VNUMu").await,
            Some(StartupFailure::VmStage(VmStage::PrivateStageInputs))
        );
    }

    #[tokio::test]
    async fn the_root_step_refusal_is_not_replaced_by_a_stage() {
        let refused = observe_install(async {
            attempting(VmStage::Image);
            Err::<(), _>(StartupFailure::RootStep)
        })
        .await;
        assert_eq!(refused.err(), Some(StartupFailure::RootStep));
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
                let reported = if stage == VmStage::VmmPlacement && tail == b"f" {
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
