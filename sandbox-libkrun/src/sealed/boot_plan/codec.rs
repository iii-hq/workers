// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! One same-build frame on the child's private stdin pipe. Neither side logs JSON
//! or wraps a serde error: even an unknown field or enum variant can contain a secret.

use std::io;

#[cfg(any(target_os = "linux", test))]
use tokio::io::{AsyncRead, AsyncReadExt};

use super::BootPlan;

// F7: room for 32 folders and 1024 exact files with 4 KiB paths each.
const LIMIT: usize = 16 * 1024 * 1024;

/// A frame buffer that refuses to grow past one frame.
struct Bounded(Vec<u8>);
impl io::Write for Bounded {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.0.len() + data.len() > 4 + LIMIT {
            return Err(invalid());
        }
        self.0.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid sealed boot plan")
}

impl BootPlan {
    /// Encode before spawning/writing; never send a prefix for a partial plan.
    pub(crate) fn encode_frame(&self) -> io::Result<Vec<u8>> {
        let mut out = Bounded(vec![0; 4]);
        serde_json::to_writer(&mut out, self).map_err(|_| invalid())?;
        let mut frame = out.0;
        let len = (frame.len() - 4) as u32; // bounded by the writer
        frame[..4].copy_from_slice(&len.to_be_bytes());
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

    /// F7: the largest mixed plan fits in one frame and comes back whole.
    #[tokio::test]
    async fn the_largest_mixed_plan_fits_one_frame() {
        use crate::sealed::boot_plan::{ExactSlot, FolderSlot};
        use crate::sealed::caps::{MAX_EXACT_FILES, MAX_FOLDERS};
        let path = |kind: &str, i: usize| format!("/{kind}{i}/{}", "p".repeat(4090));
        let mut big = plan();
        big.folders = (0..MAX_FOLDERS)
            .map(|j| FolderSlot {
                guest_path: path("f", j),
                read_only: j % 2 == 0,
            })
            .collect();
        big.mediated_files = (0..MAX_EXACT_FILES)
            .map(|i| ExactSlot {
                guest_path: path("e", i),
                read_only: i % 2 == 0,
            })
            .collect();
        let frame = big.encode_frame().unwrap();
        assert!(frame.len() > 2 * 1024 * 1024);
        let decoded = BootPlan::read_frame(&frame[..]).await.unwrap();
        assert_eq!(decoded.folders.len(), MAX_FOLDERS);
        assert_eq!(decoded.mediated_files.len(), MAX_EXACT_FILES);
        assert_eq!(decoded.encode_frame().unwrap(), frame);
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
