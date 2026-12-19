// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;
use crate::sealed::door::DoorUnready;

/// Every door reason crosses the private channel and comes back the same.
#[test]
fn every_door_reason_round_trips_on_the_wire() {
    for unready in [
        DoorUnready::NoDoorInBuild,
        DoorUnready::Absent,
        DoorUnready::UnsafeInstall,
        DoorUnready::V1Leftovers,
        DoorUnready::DoorTooOld,
        DoorUnready::AdapterRevoked,
        DoorUnready::KeyNotTrusted,
        DoorUnready::PinnedBuildDiffers,
        DoorUnready::SignatureMissing,
        DoorUnready::MemfdNoexec,
        DoorUnready::SuidDumpable,
        DoorUnready::Seccomp,
        DoorUnready::PayloadTooLarge(463),
        DoorUnready::Refused("traced"),
        DoorUnready::Refused("unknown"),
    ] {
        let failure = StartupFailure::RootStep(unready.into());
        let json = serde_json::to_string(&failure).unwrap();
        let back: StartupFailure = serde_json::from_str(&json).unwrap();
        assert_eq!(back, failure, "{json}");
        let StartupFailure::RootStep(reason) = back else {
            unreachable!()
        };
        assert_eq!(DoorUnready::from(reason), unready);
    }
}

/// A token the door does not print never comes off the channel as text.
#[test]
fn a_door_token_from_the_channel_is_a_known_token_or_unknown() {
    let read = |json: &str| serde_json::from_str::<StartupFailure>(json).unwrap();
    assert_eq!(
        read(r#"{"root_step":{"refused":"traced"}}"#),
        StartupFailure::RootStep(RootStepReason::Refused(DoorToken("traced")))
    );
    for odd in ["/home/someone/secret", "TRACED", "", "traced "] {
        let json =
            serde_json::to_string(&serde_json::json!({ "root_step": { "refused": odd } })).unwrap();
        assert_eq!(
            read(&json),
            StartupFailure::RootStep(RootStepReason::Refused(DoorToken::UNKNOWN)),
            "{odd:?}"
        );
    }
    // Every token the door or the adapter's check prints comes back as itself.
    for &token in crate::sealed::door::KNOWN_TOKENS {
        let json = serde_json::to_string(&serde_json::json!({ "root_step": { "refused": token } }))
            .unwrap();
        assert_eq!(
            read(&json),
            StartupFailure::RootStep(RootStepReason::Refused(DoorToken(token))),
            "{token:?}"
        );
    }
    assert_eq!(
        read(r#"{"root_step":"absent"}"#),
        StartupFailure::RootStep(RootStepReason::Absent)
    );
}

/// The S300 text is the reason `adapter::info` gives, after the cause.
#[test]
fn the_refusal_text_is_the_door_reason() {
    let text = StartupFailure::RootStep(RootStepReason::Absent).to_string();
    let reason = text
        .strip_prefix("this host restricts unprivileged user namespaces: ")
        .expect(&text);
    assert!(reason.starts_with("root step needed: sudo "), "{text}");
    assert!(reason.contains("/iii-door install"), "{text}");
}

/// A fault in this adapter reads as the adapter's, names no root step and
/// says to restart the adapter; a refusal of the door names the host.
#[test]
fn an_adapter_fault_does_not_read_as_the_hosts_setup() {
    for &token in crate::sealed::door::ADAPTER_FAULT_TOKENS {
        let reason = RootStepReason::Refused(DoorToken(token));
        assert!(reason.is_adapter_fault(), "{token}");
        let text = StartupFailure::RootStep(reason).to_string();
        assert!(
            text.starts_with("the adapter could not use the signed door: "),
            "{text}"
        );
        assert!(text.ends_with("restart the adapter"), "{text}");
        assert!(!text.contains("iii-door install"), "{text}");
        assert!(!text.contains("restricts"), "{text}");
    }
    for reason in [
        RootStepReason::PayloadTooLarge(464),
        RootStepReason::Refused(DoorToken("payload-size")),
    ] {
        assert!(reason.is_adapter_fault(), "{reason:?}");
        let text = StartupFailure::RootStep(reason).to_string();
        assert!(
            text.starts_with("the adapter could not use the signed door: "),
            "{text}"
        );
        assert!(text.contains("256 MiB"), "{text}");
        assert!(!text.contains("iii-door install"), "{text}");
    }
    for reason in [
        RootStepReason::Refused(DoorToken("traced")),
        RootStepReason::Refused(DoorToken::UNKNOWN),
        RootStepReason::KeyNotTrusted,
    ] {
        assert!(!reason.is_adapter_fault(), "{reason:?}");
        let text = StartupFailure::RootStep(reason).to_string();
        assert!(
            text.starts_with("this host restricts unprivileged user namespaces: "),
            "{text}"
        );
    }
}
