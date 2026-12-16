// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! A private writer connection, never a reader lease. Kernel FUSE framing
//! belongs to `publisher.rs` and mounting to fusermount3, not to this
//! protocol. The publisher cannot enroll a run or select a backing path. No
//! shell, listener or automatic setup.
use super::{Publisher, data::MAX_SIZE};
use iii_filesystem::FlatRead;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    sync::{Arc, atomic::AtomicBool},
};

#[derive(Deserialize)]
#[serde(tag = "op", deny_unknown_fields)]
enum Op {
    Sync,
    List,
    Lookup {
        name: String,
    },
    Size {
        node: u64,
    },
    Read {
        node: u64,
        offset: u64,
        count: u32,
    },
    Create {
        name: String,
    },
    Truncate {
        node: u64,
        size: u64,
    },
    Write {
        node: u64,
        offset: u64,
        bytes: String,
    },
}
fn unhex(s: String, limit: usize) -> io::Result<Vec<u8>> {
    if s.len() > limit * 2 {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    hex::decode(s).map_err(|_| io::ErrorKind::InvalidInput.into())
}
impl Publisher {
    pub(super) fn serve_writer(&self, mut stream: UnixStream) -> io::Result<()> {
        let mut read = self.reader(Arc::new(AtomicBool::new(false)));
        loop {
            let mut header = [0; 4];
            if stream.read(&mut header[..1])? == 0 {
                return Ok(());
            }
            stream.read_exact(&mut header[1..])?;
            let len = u32::from_be_bytes(header) as usize;
            if !(1..=(2 * MAX_SIZE + 512)).contains(&len) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let mut frame = vec![0; len];
            stream.read_exact(&mut frame)?;
            let op: Op = serde_json::from_slice(&frame)?;
            let result: io::Result<Value> = (|| {
                Ok(match op {
                    Op::Sync => {
                        self.durable().map_err(io::Error::other)?;
                        Value::Null
                    }
                    Op::List => json!(
                        read.list()?
                            .into_iter()
                            .map(|(node, name)| (node, hex::encode(name)))
                            .collect::<Vec<_>>()
                    ),
                    Op::Lookup { name } => json!(read.lookup(&unhex(name, 255)?)?),
                    Op::Size { node } => json!(read.size(node)?),
                    Op::Read {
                        node,
                        offset,
                        count,
                    } => json!(hex::encode(read.bytes(node, offset, count)?)),
                    Op::Create { name } => json!(self.create(&unhex(name, 255)?)?),
                    Op::Write {
                        node,
                        offset,
                        bytes,
                    } => {
                        self.write(node, offset, &unhex(bytes, MAX_SIZE)?)?;
                        Value::Null
                    }
                    Op::Truncate { node, size } => {
                        self.truncate(node, size)?;
                        Value::Null
                    }
                })
            })();
            let reply = match result {
                Ok(value) => json!({"ok": value}),
                Err(e) => json!({"errno": match e.kind() {
                    io::ErrorKind::NotFound => libc::ENOENT, io::ErrorKind::AlreadyExists => libc::EEXIST,
                    io::ErrorKind::PermissionDenied => libc::EACCES, io::ErrorKind::FileTooLarge => libc::EFBIG,
                    io::ErrorKind::StorageFull => libc::ENOSPC, _ => libc::EIO }}),
            };
            let bytes = serde_json::to_vec(&reply)?;
            stream.write_all(&(bytes.len() as u32).to_be_bytes())?;
            stream.write_all(&bytes)?;
        }
    }
}
