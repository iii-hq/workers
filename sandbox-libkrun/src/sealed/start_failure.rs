// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Negative hints for the private host manager and qualification harness only.
//! Never accept these as readiness, authority, ownership or cleanup evidence.

use serde::{Deserialize, Serialize};

macro_rules! startup_codes {
    ($($name:ident = $id:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(try_from = "u8", into = "u8")]
        #[repr(u8)]
        pub(crate) enum StartCode { $($name = $id),+ }

        impl From<StartCode> for u8 {
            fn from(code: StartCode) -> Self { code as u8 }
        }
        impl TryFrom<u8> for StartCode {
            type Error = &'static str;
            fn try_from(value: u8) -> Result<Self, Self::Error> {
                match value { $($id => Ok(Self::$name),)+ _ => Err("unknown private startup refusal") }
            }
        }
    };
}

// Keep wire numbers stable; the trusted base supplies every displayed label.
startup_codes! {
    ManagerRequest = 1, Authorization = 2, SourceAdmission = 3, FileGrant = 4,
    FolderEnrollment = 5, BoundarySelection = 6, GenerationReservation = 7,
    BuildAdmission = 8, Staging = 9, PrivateHandoff = 10, ProcessSpawn = 11,
    BackendInstall = 12, Release = 13, ManagerTransport = 14, ReceiptMismatch = 15,
    BootAssets = 16, CgroupPlacement = 17, NamespaceSetup = 18, PrivateMounts = 19,
    NetworkSetup = 20, VmmSetup = 21, GuestInstall = 22, LifelineLoss = 23,
    Unclassified = 24,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum StartRefusal {
    StartFailed { code: StartCode },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_report_is_only_a_tag_and_known_integer() {
        for n in 1..=24u8 {
            let msg = StartRefusal::StartFailed {
                code: StartCode::try_from(n).unwrap(),
            };
            let value = serde_json::json!({"stage":"start-failed", "code":n});
            assert_eq!(serde_json::to_value(msg).unwrap(), value);
            assert_eq!(serde_json::from_value::<StartRefusal>(value).unwrap(), msg);
        }
        for raw in [
            r#"{"stage":"started","code":1}"#,
            r#"{"stage":"start-failed","code":0}"#,
            r#"{"stage":"start-failed","code":25}"#,
            r#"{"stage":"start-failed","code":"1"}"#,
            r#"{"stage":"start-failed","code":true}"#,
            r#"{"stage":"start-failed","code":1.0}"#,
            r#"{"stage":"start-failed","code":1,"detail":"private"}"#,
            r#"{"stage":"start-failed","code":1,"code":2}"#,
        ] {
            assert!(serde_json::from_str::<StartRefusal>(raw).is_err());
        }
    }
}
