// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Format constraints of the adapter's own writer. ErofsReader's walk visits
//! the children, not the root; bound the root before walking and preserve its
//! attributes when materializing a jail lower. Never guess at another layout.

use super::linux::{Result, unsupported};
use crate::cli::erofs::{crc32c::crc32c_raw, format::*};
use std::fs::File;
use std::os::unix::fs::FileExt;

pub(super) struct Header {
    file: File,
    metadata: u64,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub mtime: filetime::FileTime,
}

fn field<const N: usize>(bytes: &[u8], offset: usize) -> Result<[u8; N]> {
    bytes
        .get(offset..offset + N)
        .and_then(|b| b.try_into().ok())
        .ok_or_else(unsupported)
}

impl Header {
    pub(super) fn read(file: &File) -> Result<Self> {
        let mut sb = [0; (EROFS_BLKSIZ as u64 - EROFS_SUPER_OFFSET) as usize];
        file.read_exact_at(&mut sb, EROFS_SUPER_OFFSET)
            .map_err(|_| unsupported())?;
        let checksum = u32::from_le_bytes(field(&sb, 4)?);
        sb[4..8].fill(0);
        if u32::from_le_bytes(field(&sb, 0)?) != EROFS_SUPER_MAGIC
            || crc32c_raw(!0, &sb) != checksum
            || u32::from_le_bytes(field(&sb, 8)?) != EROFS_FEATURE_COMPAT_SB_CHKSUM
            || sb[12] != EROFS_BLKSIZ_BITS
            || sb[13] != 0
            || u32::from_le_bytes(field(&sb, 0x50)?) != 0
            || u64::from(u32::from_le_bytes(field(&sb, 0x24)?)) * u64::from(EROFS_BLKSIZ)
                != file.metadata().map_err(|_| unsupported())?.len()
        {
            return Err(unsupported());
        }
        let nid = u16::from_le_bytes(field(&sb, 14)?);
        let metadata = u64::from(u32::from_le_bytes(field(&sb, 0x28)?)) * u64::from(EROFS_BLKSIZ);
        let mut inode = [0; EROFS_INODE_EXTENDED_SIZE as usize];
        file.read_exact_at(
            &mut inode,
            metadata + u64::from(nid) * u64::from(EROFS_ISLOT_SIZE),
        )
        .map_err(|_| unsupported())?;
        let mode = u16::from_le_bytes(field(&inode, 4)?);
        let nanos = u32::from_le_bytes(field(&inode, 40)?);
        if mode & S_IFMT != S_IFDIR
            || u16::from_le_bytes(field(&inode, 2)?) != 0
            || u64::from_le_bytes(field(&inode, 8)?) > 8 << 20
            || nanos >= 1_000_000_000
        {
            return Err(unsupported());
        }
        let s = Self {
            file: file.try_clone().map_err(|_| unsupported())?,
            metadata,
            mode: u32::from(mode & 0o7777),
            uid: u32::from_le_bytes(field(&inode, 24)?),
            gid: u32::from_le_bytes(field(&inode, 28)?),
            mtime: filetime::FileTime::from_unix_time(
                i64::try_from(u64::from_le_bytes(field(&inode, 32)?)).map_err(|_| unsupported())?,
                nanos,
            ),
        };
        s.check_inode(u32::from(nid))?;
        Ok(s)
    }
    pub(super) fn check_inode(&self, nid: u32) -> Result<()> {
        let mut format = [0; 2];
        self.file
            .read_exact_at(
                &mut format,
                self.metadata + u64::from(nid) * u64::from(EROFS_ISLOT_SIZE),
            )
            .map_err(|_| unsupported())?;
        // Extended inodes with flat plain (1) or flat inline data (5).
        if matches!(u16::from_le_bytes(format), 1 | 5) {
            Ok(())
        } else {
            Err(unsupported())
        }
    }
}
