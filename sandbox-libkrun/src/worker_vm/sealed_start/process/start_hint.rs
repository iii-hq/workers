// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::Process;
use crate::sealed::{control, start_failure::StartCode, supervisor};
use std::sync::atomic::Ordering;

impl Process {
    // Only the launch path writes this byte. It publishes no other state and is
    // never consulted by admission, readiness or teardown.
    pub(in crate::worker_vm::sealed_start) fn mark_start(&self, code: StartCode) {
        self.start_hint.store(code.into(), Ordering::Relaxed);
    }

    pub(crate) fn start_hint(&self) -> StartCode {
        self.start_hint
            .load(Ordering::Relaxed)
            .try_into()
            .unwrap_or(StartCode::Unclassified)
    }

    pub(in crate::worker_vm::sealed_start) fn record_supervisor_error(
        &self,
        e: &supervisor::Error,
    ) {
        self.mark_start(classify(e));
    }
}

fn classify(e: &supervisor::Error) -> StartCode {
    use control::{Error as E, StartupFailure as F, VmStage as V};
    use supervisor::Error as S;
    match e {
        S::Mismatch => StartCode::ReceiptMismatch,
        S::Control(E::Installation) => StartCode::BackendInstall,
        S::Control(E::Startup(failure)) => match failure {
            F::ReleaseUnconfirmed => StartCode::Release,
            F::MountAdmission => StartCode::FileGrant,
            // The same cause and code as the manager's refusal before launch.
            F::ExactFilesNeedVm | F::GroupsDrop => StartCode::BoundarySelection,
            F::GuestCommandLine => StartCode::VmmSetup,
            F::Network | F::Destination { .. } => StartCode::NetworkSetup,
            // An adapter fault is no host setup: the door was not started.
            F::RootStep(reason) if reason.is_adapter_fault() => StartCode::ProcessSpawn,
            F::RootStep(_) => StartCode::NamespaceSetup,
            F::Unsupported | F::Preparation | F::JailUnsupported => StartCode::Unclassified,
            F::VmStage(stage) => match stage {
                V::BootAssets | V::BootIdentity => StartCode::BootAssets,
                V::GrantPlan => StartCode::FileGrant,
                V::StagedObjects => StartCode::Staging,
                V::CgroupDelegation | V::CgroupLimits | V::CgroupMembership => {
                    StartCode::CgroupPlacement
                }
                V::NamespaceCreation | V::IdentityMaps => StartCode::NamespaceSetup,
                V::PrivateMountTree
                | V::KvmBind
                | V::KvmMountFlags
                | V::ProcFdBind
                | V::LowerBind
                | V::WorkspaceBind
                | V::ExportBinds
                | V::ReadOnlyBootstrap => StartCode::PrivateMounts,
                V::SealedNetwork | V::GuestNetwork => StartCode::NetworkSetup,
                V::KvmAccess
                | V::MachineConfig
                | V::VmmBuild
                | V::VmmPlacement
                | V::VmmFirmware
                | V::VmmMemory
                | V::VmmDevices
                | V::VmmMachineSetup
                | V::VmmMachineBuild
                | V::VmmConfiguration
                | V::VmmEntry => StartCode::VmmSetup,
                V::GuestInstallGate
                | V::GuestMount
                | V::GuestWorkspace
                | V::GuestCommand
                | V::GuestResources => StartCode::GuestInstall,
                _ => StartCode::Unclassified,
            },
        },
        // In particular, a control disconnect does not establish lifeline loss.
        _ => StartCode::Unclassified,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use control::{StartupFailure as F, VmStage as V};

    #[test]
    fn interrupted_start_distinguishes_observed_loss_from_external_stop() {
        for lost in [true, false] {
            let (p, _) = Process::new();
            let (_tx, rx) = tokio::sync::watch::channel(lost);
            p.exact_failure.set(rx).unwrap();
            p.mark_start(StartCode::Staging);
            if !lost {
                p.stop();
            }
            assert!(p.check_start().is_err());
            assert_eq!(
                p.start_hint(),
                if lost {
                    StartCode::LifelineLoss
                } else {
                    StartCode::Unclassified
                }
            );
        }
    }

    /// A door check that did not run is the adapter's fault, not the host's
    /// namespace setup; a refusal of the door itself stays NamespaceSetup.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_adapter_fault_is_no_namespace_setup() {
        use control::{DoorToken, RootStepReason as R};
        let code = |reason| {
            classify(&supervisor::Error::Control(control::Error::Startup(
                F::RootStep(reason),
            )))
        };
        for &token in crate::sealed::door::ADAPTER_FAULT_TOKENS {
            assert_eq!(
                code(R::Refused(DoorToken(token))),
                StartCode::ProcessSpawn,
                "{token}"
            );
        }
        assert_eq!(code(R::PayloadTooLarge(464)), StartCode::ProcessSpawn);
        assert_eq!(
            code(R::Refused(DoorToken("payload-size"))),
            StartCode::ProcessSpawn
        );
        assert_eq!(
            code(R::Refused(DoorToken("traced"))),
            StartCode::NamespaceSetup
        );
        assert_eq!(code(R::KeyNotTrusted), StartCode::NamespaceSetup);
    }

    #[test]
    fn typed_refusals_survive_teardown_without_affecting_other_attempts() {
        let (p, _) = Process::new();
        let (other, _) = Process::new();
        for (failure, code) in [
            (F::VmStage(V::CgroupMembership), StartCode::CgroupPlacement),
            (F::VmStage(V::NamespaceCreation), StartCode::NamespaceSetup),
            (
                F::RootStep(control::RootStepReason::Absent),
                StartCode::NamespaceSetup,
            ),
            (F::VmStage(V::LowerBind), StartCode::PrivateMounts),
            (F::VmStage(V::VmmEntry), StartCode::VmmSetup),
            (F::VmStage(V::GuestCommand), StartCode::GuestInstall),
            (F::VmStage(V::BootAssets), StartCode::BootAssets),
            (F::VmStage(V::Pidfd), StartCode::Unclassified),
            // A cause of its own, never the root step's NamespaceSetup.
            (
                F::VmStage(V::InheritedCapabilities),
                StartCode::Unclassified,
            ),
            (F::Preparation, StartCode::Unclassified),
            (F::Network, StartCode::NetworkSetup),
            (F::MountAdmission, StartCode::FileGrant),
            (F::ExactFilesNeedVm, StartCode::BoundarySelection),
            // The same code as the manager's group refusal before launch.
            (F::GroupsDrop, StartCode::BoundarySelection),
            (F::ReleaseUnconfirmed, StartCode::Release),
        ] {
            p.record_supervisor_error(&control::Error::Startup(failure).into());
            assert_eq!(p.start_hint(), code);
        }
        p.stop();
        assert_eq!(p.start_hint(), StartCode::Release);
        assert_eq!(other.start_hint(), StartCode::Unclassified);
        assert_eq!(
            classify(&supervisor::Error::Mismatch),
            StartCode::ReceiptMismatch
        );
        assert_eq!(
            classify(&control::Error::Installation.into()),
            StartCode::BackendInstall
        );
        assert_eq!(
            classify(&control::Error::Disconnected.into()),
            StartCode::Unclassified
        );
    }
}
