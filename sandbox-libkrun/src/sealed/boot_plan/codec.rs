// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! One same-build frame on the child's private stdin pipe. Neither side logs JSON
//! or wraps a serde error: even an unknown field or enum variant can contain a secret.

use std::io::{self, Cursor};

#[cfg(any(target_os = "linux", test))]
use tokio::io::{AsyncRead, AsyncReadExt};

use super::BootPlan;

const LIMIT: usize = 2 * 1024 * 1024;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid sealed boot plan")
}

impl BootPlan {
    /// Encode before spawning/writing; never send a prefix for a partial plan.
    pub(crate) fn encode_frame(&self) -> io::Result<Vec<u8>> {
        let mut frame = vec![0; 4 + LIMIT];
        let mut out = Cursor::new(&mut frame[4..]);
        serde_json::to_writer(&mut out, self).map_err(|_| invalid())?;
        let len = out.position() as u32; // bounded by the fixed slice
        frame[..4].copy_from_slice(&len.to_be_bytes());
        frame.truncate(4 + len as usize);
        Ok(frame)
    }

    #[cfg(any(target_os = "linux", test))]
    pub(crate) async fn read_frame(mut input: impl AsyncRead + Unpin) -> io::Result<Self> {
        let len = input.read_u32().await? as usize;
        if !(1..=LIMIT).contains(&len) {
            return Err(invalid());
        }
        let mut data = vec![0; len];
        input.read_exact(&mut data).await?;
        serde_json::from_slice(&data).map_err(|_| invalid())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn plan() -> BootPlan {
        serde_json::from_value(json!({
            "run": {"vm_id":"local", "instance":1, "seal_id":"a".repeat(32)},
            "selected":"vm", "network":[{"host":"example.test", "port":443}],
            "hidden_dirs":[[3,5]], "workload":{
                "scratch":"/stage", "lower":{"erofs":"/image"}, "workspace":null,
                "argv":["inert"], "workdir":"/", "env":{"VALUE":"private\nλ"},
                "memory_mib":128, "vcpus":1
            }
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn plan_round_trips_exactly_one_big_endian_frame() {
        let expected = plan();
        let mut frame = expected.encode_frame().unwrap();
        assert_eq!(frame[..4], ((frame.len() - 4) as u32).to_be_bytes());
        frame.extend_from_slice(b"next");
        let mut reader = frame.as_slice();
        let decoded = BootPlan::read_frame(&mut reader).await.unwrap();
        assert_eq!(
            decoded.encode_frame().unwrap(),
            expected.encode_frame().unwrap()
        );
        assert_eq!(reader, b"next");
    }

    #[tokio::test]
    async fn plan_rejects_bad_lengths_and_truncation() {
        for len in [0, LIMIT as u32 + 1, u32::MAX] {
            let header = len.to_be_bytes();
            assert_eq!(
                BootPlan::read_frame(&header[..])
                    .await
                    .err()
                    .unwrap()
                    .kind(),
                io::ErrorKind::InvalidData
            );
        }
        let frame = plan().encode_frame().unwrap();
        assert_eq!(
            BootPlan::read_frame(&frame[..frame.len() - 1])
                .await
                .err()
                .unwrap()
                .kind(),
            io::ErrorKind::UnexpectedEof
        );
        let mut oversized = plan();
        oversized.workload.argv.push("x".repeat(LIMIT));
        assert_eq!(
            oversized.encode_frame().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[tokio::test]
    async fn decoder_errors_do_not_quote_payload() {
        let payload = br#"{"private field with credentials":0}"#;
        let mut frame = (payload.len() as u32).to_be_bytes().to_vec();
        frame.extend_from_slice(payload);
        let error = BootPlan::read_frame(&frame[..]).await.err().unwrap();
        assert_eq!(error.to_string(), "invalid sealed boot plan");
        assert!(std::error::Error::source(&error).is_none());
    }
}
