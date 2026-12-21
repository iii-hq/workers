// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! One same-build frame on the child's private stdin pipe. Neither side logs JSON
//! or wraps a serde error: even an unknown field or enum variant can contain a secret.

use std::io;

#[cfg(any(target_os = "linux", sealed_hvf, test))]
use tokio::io::{AsyncRead, AsyncReadExt};

use super::BootPlan;

// R2: no count cap. The frame states its entry count (folders and exact
// files) after its length, and the bound follows from it: the fixed part of
// the plan, plus one JSON-escaped PATH_MAX slot per entry.
const FIXED: u64 = 2 * 1024 * 1024;
const PER_ENTRY: u64 = 6 * 4096 + 64;

/// The most bytes after the length field: the count field and the JSON.
fn limit(entries: u32) -> u64 {
    4 + FIXED + u64::from(entries) * PER_ENTRY
}

/// A frame buffer that refuses to grow past one frame.
struct Bounded {
    frame: Vec<u8>,
    max: u64,
}
impl io::Write for Bounded {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if (self.frame.len() + data.len()) as u64 > self.max {
            return Err(invalid());
        }
        self.frame.extend_from_slice(data);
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
    fn entries(&self) -> io::Result<u32> {
        u32::try_from(self.folders.len() + self.mediated_files.len()).map_err(|_| invalid())
    }
    /// `u32 len | u32 entries | json`, big-endian; `len` counts what follows
    /// it. Encode before spawning/writing; never send a prefix of a plan.
    pub(crate) fn encode_frame(&self) -> io::Result<Vec<u8>> {
        let entries = self.entries()?;
        let max = (4 + limit(entries)).min(4 + u64::from(u32::MAX));
        let mut out = Bounded {
            frame: vec![0; 8],
            max,
        };
        serde_json::to_writer(&mut out, self).map_err(|_| invalid())?;
        let mut frame = out.frame;
        let len = (frame.len() - 4) as u32; // bounded by the writer
        frame[..4].copy_from_slice(&len.to_be_bytes());
        frame[4..8].copy_from_slice(&entries.to_be_bytes());
        Ok(frame)
    }

    #[cfg(any(target_os = "linux", sealed_hvf, test))]
    pub(crate) async fn read_frame(mut input: impl AsyncRead + Unpin) -> io::Result<Self> {
        let len = input.read_u32().await?;
        if len < 5 {
            return Err(invalid());
        }
        let entries = input.read_u32().await?;
        if u64::from(len) > limit(entries) {
            return Err(invalid());
        }
        let mut data = vec![0; len as usize - 4];
        input.read_exact(&mut data).await?;
        let plan: Self = serde_json::from_slice(&data).map_err(|_| invalid())?;
        if plan.entries()? != entries {
            return Err(invalid());
        }
        Ok(plan)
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
        let over = |entries| (limit(entries) + 1) as u32;
        for (len, entries) in [(0, 0), (4, 0), (over(0), 0), (over(3), 3), (u32::MAX, 0)] {
            let header = [len.to_be_bytes(), u32::to_be_bytes(entries)].concat();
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
        oversized.workload.argv.push("x".repeat(FIXED as usize));
        assert_eq!(
            oversized.encode_frame().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    /// R2: a plan of any size fits one frame, whose bound its own entry
    /// count gives, and comes back whole. A frame that states another count
    /// is refused.
    #[tokio::test]
    async fn a_plan_of_any_size_fits_its_derived_bound() {
        use crate::sealed::boot_plan::{ExactSlot, FolderSlot};
        const FOLDERS: usize = 300;
        const FILES: usize = 5000;
        let path = |kind: &str, i: usize| format!("/{kind}{i}/{}", "p".repeat(4080));
        let mut big = plan();
        big.folders = (0..FOLDERS)
            .map(|j| FolderSlot {
                guest_path: path("f", j),
                read_only: j % 2 == 0,
            })
            .collect();
        big.mediated_files = (0..FILES)
            .map(|i| ExactSlot {
                guest_path: path("e", i),
                read_only: i % 2 == 0,
            })
            .collect();
        let frame = big.encode_frame().unwrap();
        assert!(frame.len() > 16 * 1024 * 1024);
        let decoded = BootPlan::read_frame(&frame[..]).await.unwrap();
        assert_eq!(decoded.folders.len(), FOLDERS);
        assert_eq!(decoded.mediated_files.len(), FILES);
        assert_eq!(decoded.encode_frame().unwrap(), frame);
        let mut lying = frame.clone();
        lying[4..8].copy_from_slice(&((FOLDERS + FILES + 1) as u32).to_be_bytes());
        assert!(BootPlan::read_frame(&lying[..]).await.is_err());
        // Fewer stated entries: the same bytes exceed the smaller bound.
        lying[4..8].copy_from_slice(&0u32.to_be_bytes());
        assert!(BootPlan::read_frame(&lying[..]).await.is_err());
    }

    #[tokio::test]
    async fn decoder_errors_do_not_quote_payload() {
        let payload = br#"{"private field with credentials":0}"#;
        let mut frame = (4 + payload.len() as u32).to_be_bytes().to_vec();
        frame.extend_from_slice(&0u32.to_be_bytes());
        frame.extend_from_slice(payload);
        let error = BootPlan::read_frame(&frame[..]).await.err().unwrap();
        assert_eq!(error.to_string(), "invalid sealed boot plan");
        assert!(std::error::Error::source(&error).is_none());
    }
}
