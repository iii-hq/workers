//! TreeFs v1: the folder proxy's protocol (R7 rev 3). One private stream per
//! run serves every folder of the run. The proxy holds the real directories;
//! the VMM and the jail view hold only this stream.
//!
//! Frames are little-endian. A request is `u32 len | u64 id | u8 op | body`;
//! a reply is `u32 len | u64 id | i32 errno | body` (body only when errno is
//! 0). `len` counts every byte after itself. Many requests may be in flight;
//! replies come in any order. `FORGET` and `ABORT` have no reply. A
//! malformed frame ends the stream. `ABORT` (view to proxy) says the view
//! ends the stream on its own fault: the proxy then ends it as a fault too,
//! never as an orderly close. Node `TOP` is a synthetic 0555 directory: entry `"{j}"` is
//! the root of folder `j`; it has lookup only (no listing).
use std::io::{self, Read, Write};

pub const VERSION: u32 = 1;
/// Node of the synthetic top directory.
pub const TOP: u64 = 1;
/// Most bytes of one `READ` reply or one `WRITE` request.
pub const MAX_DATA: usize = 1 << 20;
/// Most bytes of one `READDIR` page.
pub const MAX_DIR_PAGE: usize = 64 << 10;
pub const MAX_NAME: usize = 255;
/// Most bytes after `len` in any frame.
pub const MAX_FRAME: usize = 8 + 4 + 64 + 2 * MAX_NAME + MAX_DATA;

pub mod op {
    pub const HELLO: u8 = 0;
    pub const LOOKUP: u8 = 1;
    pub const FORGET: u8 = 2;
    pub const GETATTR: u8 = 3;
    pub const SETATTR: u8 = 4;
    pub const OPEN: u8 = 5;
    pub const READ: u8 = 6;
    pub const WRITE: u8 = 7;
    pub const RELEASE: u8 = 8;
    pub const FSYNC: u8 = 9;
    pub const OPENDIR: u8 = 10;
    pub const READDIR: u8 = 11;
    pub const RELEASEDIR: u8 = 12;
    pub const CREATE: u8 = 13;
    pub const MKDIR: u8 = 14;
    pub const UNLINK: u8 = 15;
    pub const RMDIR: u8 = 16;
    pub const RENAME: u8 = 17;
    pub const STATFS: u8 = 18;
    pub const ABORT: u8 = 19;
}

/// `Setattr::valid` bits.
pub mod set {
    pub const MODE: u32 = 1;
    pub const SIZE: u32 = 2;
    pub const ATIME: u32 = 4;
    pub const MTIME: u32 = 8;
    pub const ATIME_NOW: u32 = 16;
    pub const MTIME_NOW: u32 = 32;
}

/// `Rename::flags` (Linux `RENAME_*` values).
pub const RENAME_NOREPLACE: u32 = 1;
pub const RENAME_EXCHANGE: u32 = 2;

/// Errors with a fixed meaning; any other errno is the host call's own.
pub mod errno {
    /// Hidden or missing: `.iii` at any depth, symlinks, special files,
    /// inner mounts, reserved identities.
    pub const HIDDEN: i32 = libc::ENOENT;
    /// A `.iii` name as a create, mkdir or rename target.
    pub const RESERVED: i32 = libc::EACCES;
    /// A mutation in a read-only folder.
    pub const READ_ONLY: i32 = libc::EROFS;
    /// The node or handle no longer names the object it named.
    pub const STALE: i32 = libc::ESTALE;
    /// A write to a file with more than one link.
    pub const SHARED_FILE: i32 = libc::EPERM;
    /// A rename between two folders.
    pub const CROSS_FOLDER: i32 = libc::EXDEV;
    /// A rename or removal of a folder root, or of `TOP`.
    pub const ROOT: i32 = libc::EBUSY;
    /// The proxy's node table is full (metadata only).
    pub const NODES: i32 = libc::ENFILE;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Time {
    pub sec: i64,
    pub nsec: u32,
}

/// No owner or group: the view reports 0. `mode` has the file type; the
/// proxy clears set-user-ID and set-group-ID, and every write bit in a
/// read-only folder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attr {
    pub node: u64,
    pub size: u64,
    pub blocks: u64,
    pub atime: Time,
    pub mtime: Time,
    pub ctime: Time,
    pub mode: u32,
    pub nlink: u32,
    pub blksize: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    /// Opaque, nonzero; not a node (only `LOOKUP` makes nodes).
    pub ino: u64,
    /// Cookie of the next entry.
    pub next: u64,
    /// `DT_REG` or `DT_DIR`; nothing else is listed.
    pub kind: u8,
    pub name: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Statfs {
    pub blocks: u64,
    pub bfree: u64,
    pub bavail: u64,
    pub files: u64,
    pub ffree: u64,
    pub bsize: u32,
    pub namelen: u32,
    pub frsize: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Hello {
        version: u32,
    },
    Lookup {
        parent: u64,
        name: Vec<u8>,
    },
    Forget {
        node: u64,
        count: u64,
    },
    Getattr {
        node: u64,
    },
    Setattr {
        node: u64,
        valid: u32,
        mode: u32,
        size: u64,
        atime: Time,
        mtime: Time,
    },
    /// `flags`: `O_ACCMODE`, `O_APPEND`, `O_TRUNC` only.
    Open {
        node: u64,
        flags: u32,
    },
    Read {
        handle: u64,
        offset: u64,
        size: u32,
    },
    Write {
        handle: u64,
        offset: u64,
        data: Vec<u8>,
    },
    Release {
        handle: u64,
    },
    Fsync {
        handle: u64,
        datasync: bool,
    },
    Opendir {
        node: u64,
    },
    Readdir {
        handle: u64,
        cookie: u64,
        max: u32,
    },
    Releasedir {
        handle: u64,
    },
    Create {
        parent: u64,
        mode: u32,
        flags: u32,
        name: Vec<u8>,
    },
    Mkdir {
        parent: u64,
        mode: u32,
        name: Vec<u8>,
    },
    Unlink {
        parent: u64,
        name: Vec<u8>,
    },
    Rmdir {
        parent: u64,
        name: Vec<u8>,
    },
    Rename {
        old_parent: u64,
        new_parent: u64,
        flags: u32,
        old_name: Vec<u8>,
        new_name: Vec<u8>,
    },
    Statfs {
        node: u64,
    },
    /// The view's fault close follows: no reply.
    Abort,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// UNLINK, RMDIR, RENAME, RELEASE, RELEASEDIR, FSYNC.
    Empty,
    /// HELLO: the folder count.
    Hello {
        folders: u64,
    },
    /// LOOKUP, MKDIR.
    Entry(Attr),
    /// GETATTR, SETATTR.
    Attr(Attr),
    /// OPEN, OPENDIR.
    Handle(u64),
    /// CREATE.
    Created(Attr, u64),
    /// READ.
    Data(Vec<u8>),
    /// WRITE.
    Written(u32),
    /// READDIR: an empty page is the end.
    Dir(Vec<DirEntry>),
    Statfs(Statfs),
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("tree protocol: {what}"))
}

/// Frame body. A name over `MAX_NAME` marks it `long_name`, and `body`
/// refuses it: the one-byte length never wraps.
#[derive(Default)]
struct Out {
    buf: Vec<u8>,
    long_name: bool,
}
impl Out {
    fn body(self) -> io::Result<Vec<u8>> {
        if self.long_name {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "tree protocol: name longer than 255 bytes",
            ));
        }
        Ok(self.buf)
    }
    fn u8(&mut self, v: u8) -> &mut Self {
        self.buf.push(v);
        self
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn u64(&mut self, v: u64) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn time(&mut self, t: Time) -> &mut Self {
        self.buf.extend_from_slice(&t.sec.to_le_bytes());
        self.u32(t.nsec)
    }
    fn name(&mut self, n: &[u8]) -> &mut Self {
        if n.len() > MAX_NAME {
            self.long_name = true;
            return self;
        }
        self.u8(n.len() as u8);
        self.buf.extend_from_slice(n);
        self
    }
    fn attr(&mut self, a: &Attr) -> &mut Self {
        self.u64(a.node).u64(a.size).u64(a.blocks);
        self.time(a.atime).time(a.mtime).time(a.ctime);
        self.u32(a.mode).u32(a.nlink).u32(a.blksize)
    }
}

struct In<'a>(&'a [u8]);
impl In<'_> {
    fn take(&mut self, n: usize) -> io::Result<&[u8]> {
        if self.0.len() < n {
            return Err(invalid("short body"));
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn time(&mut self) -> io::Result<Time> {
        let sec = i64::from_le_bytes(self.take(8)?.try_into().unwrap());
        let nsec = self.u32()?;
        if nsec >= 1_000_000_000 {
            return Err(invalid("time"));
        }
        Ok(Time { sec, nsec })
    }
    /// 1 to `MAX_NAME` bytes, no `/` or NUL, not `.` or `..`. Policy names
    /// (`.iii`) are the proxy's to refuse, not a frame error.
    fn name(&mut self) -> io::Result<Vec<u8>> {
        let n = self.u8()? as usize;
        let name = self.take(n)?.to_vec();
        if name.is_empty()
            || name == b"."
            || name == b".."
            || name.iter().any(|b| *b == b'/' || *b == 0)
        {
            return Err(invalid("name"));
        }
        Ok(name)
    }
    fn attr(&mut self) -> io::Result<Attr> {
        Ok(Attr {
            node: self.u64()?,
            size: self.u64()?,
            blocks: self.u64()?,
            atime: self.time()?,
            mtime: self.time()?,
            ctime: self.time()?,
            mode: self.u32()?,
            nlink: self.u32()?,
            blksize: self.u32()?,
        })
    }
    fn rest(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.0).to_vec()
    }
    fn end(&self) -> io::Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(invalid("trailing bytes"))
        }
    }
}

impl Request {
    pub fn op(&self) -> u8 {
        match self {
            Self::Hello { .. } => op::HELLO,
            Self::Lookup { .. } => op::LOOKUP,
            Self::Forget { .. } => op::FORGET,
            Self::Getattr { .. } => op::GETATTR,
            Self::Setattr { .. } => op::SETATTR,
            Self::Open { .. } => op::OPEN,
            Self::Read { .. } => op::READ,
            Self::Write { .. } => op::WRITE,
            Self::Release { .. } => op::RELEASE,
            Self::Fsync { .. } => op::FSYNC,
            Self::Opendir { .. } => op::OPENDIR,
            Self::Readdir { .. } => op::READDIR,
            Self::Releasedir { .. } => op::RELEASEDIR,
            Self::Create { .. } => op::CREATE,
            Self::Mkdir { .. } => op::MKDIR,
            Self::Unlink { .. } => op::UNLINK,
            Self::Rmdir { .. } => op::RMDIR,
            Self::Rename { .. } => op::RENAME,
            Self::Statfs { .. } => op::STATFS,
            Self::Abort => op::ABORT,
        }
    }

    fn body(&self, o: &mut Out) {
        match self {
            Self::Hello { version } => {
                o.u32(*version);
            }
            Self::Lookup { parent, name }
            | Self::Unlink { parent, name }
            | Self::Rmdir { parent, name } => {
                o.u64(*parent).name(name);
            }
            Self::Forget { node, count } => {
                o.u64(*node).u64(*count);
            }
            Self::Getattr { node } | Self::Opendir { node } | Self::Statfs { node } => {
                o.u64(*node);
            }
            Self::Abort => {}
            Self::Setattr {
                node,
                valid,
                mode,
                size,
                atime,
                mtime,
            } => {
                o.u64(*node)
                    .u32(*valid)
                    .u32(*mode)
                    .u64(*size)
                    .time(*atime)
                    .time(*mtime);
            }
            Self::Open { node, flags } => {
                o.u64(*node).u32(*flags);
            }
            Self::Read {
                handle,
                offset,
                size,
            } => {
                o.u64(*handle).u64(*offset).u32(*size);
            }
            Self::Write {
                handle,
                offset,
                data,
            } => {
                o.u64(*handle).u64(*offset);
                o.buf.extend_from_slice(data);
            }
            Self::Release { handle } | Self::Releasedir { handle } => {
                o.u64(*handle);
            }
            Self::Fsync { handle, datasync } => {
                o.u64(*handle).u8(u8::from(*datasync));
            }
            Self::Readdir {
                handle,
                cookie,
                max,
            } => {
                o.u64(*handle).u64(*cookie).u32(*max);
            }
            Self::Create {
                parent,
                mode,
                flags,
                name,
            } => {
                o.u64(*parent).u32(*mode).u32(*flags).name(name);
            }
            Self::Mkdir { parent, mode, name } => {
                o.u64(*parent).u32(*mode).name(name);
            }
            Self::Rename {
                old_parent,
                new_parent,
                flags,
                old_name,
                new_name,
            } => {
                o.u64(*old_parent)
                    .u64(*new_parent)
                    .u32(*flags)
                    .name(old_name)
                    .name(new_name);
            }
        }
    }

    fn decode(op: u8, body: &[u8]) -> io::Result<Self> {
        let mut i = In(body);
        let r = match op {
            op::HELLO => Self::Hello { version: i.u32()? },
            op::LOOKUP => Self::Lookup {
                parent: i.u64()?,
                name: i.name()?,
            },
            op::FORGET => Self::Forget {
                node: i.u64()?,
                count: i.u64()?,
            },
            op::GETATTR => Self::Getattr { node: i.u64()? },
            op::SETATTR => Self::Setattr {
                node: i.u64()?,
                valid: i.u32()?,
                mode: i.u32()?,
                size: i.u64()?,
                atime: i.time()?,
                mtime: i.time()?,
            },
            op::OPEN => Self::Open {
                node: i.u64()?,
                flags: i.u32()?,
            },
            op::READ => {
                let (handle, offset, size) = (i.u64()?, i.u64()?, i.u32()?);
                if size as usize > MAX_DATA {
                    return Err(invalid("read size"));
                }
                Self::Read {
                    handle,
                    offset,
                    size,
                }
            }
            op::WRITE => {
                let (handle, offset) = (i.u64()?, i.u64()?);
                let data = i.rest();
                if data.len() > MAX_DATA {
                    return Err(invalid("write size"));
                }
                Self::Write {
                    handle,
                    offset,
                    data,
                }
            }
            op::RELEASE => Self::Release { handle: i.u64()? },
            op::FSYNC => Self::Fsync {
                handle: i.u64()?,
                datasync: i.u8()? != 0,
            },
            op::OPENDIR => Self::Opendir { node: i.u64()? },
            op::READDIR => {
                let (handle, cookie, max) = (i.u64()?, i.u64()?, i.u32()?);
                if max as usize > MAX_DIR_PAGE {
                    return Err(invalid("directory page"));
                }
                Self::Readdir {
                    handle,
                    cookie,
                    max,
                }
            }
            op::RELEASEDIR => Self::Releasedir { handle: i.u64()? },
            op::CREATE => Self::Create {
                parent: i.u64()?,
                mode: i.u32()?,
                flags: i.u32()?,
                name: i.name()?,
            },
            op::MKDIR => Self::Mkdir {
                parent: i.u64()?,
                mode: i.u32()?,
                name: i.name()?,
            },
            op::UNLINK => Self::Unlink {
                parent: i.u64()?,
                name: i.name()?,
            },
            op::RMDIR => Self::Rmdir {
                parent: i.u64()?,
                name: i.name()?,
            },
            op::RENAME => Self::Rename {
                old_parent: i.u64()?,
                new_parent: i.u64()?,
                flags: i.u32()?,
                old_name: i.name()?,
                new_name: i.name()?,
            },
            op::STATFS => Self::Statfs { node: i.u64()? },
            op::ABORT => Self::Abort,
            _ => return Err(invalid("unknown op")),
        };
        i.end()?;
        Ok(r)
    }
}

impl Reply {
    fn body(&self, o: &mut Out) {
        match self {
            Self::Empty => (),
            Self::Hello { folders } => {
                o.u64(*folders);
            }
            Self::Entry(a) | Self::Attr(a) => {
                o.attr(a);
            }
            Self::Handle(h) => {
                o.u64(*h);
            }
            Self::Created(a, h) => {
                o.attr(a).u64(*h);
            }
            Self::Data(d) => o.buf.extend_from_slice(d),
            Self::Written(n) => {
                o.u32(*n);
            }
            Self::Dir(entries) => {
                for e in entries {
                    o.u64(e.ino).u64(e.next).u8(e.kind).name(&e.name);
                }
            }
            Self::Statfs(s) => {
                o.u64(s.blocks)
                    .u64(s.bfree)
                    .u64(s.bavail)
                    .u64(s.files)
                    .u64(s.ffree);
                o.u32(s.bsize).u32(s.namelen).u32(s.frsize);
            }
        }
    }

    /// The reply body of a successful request with operation `op`.
    pub fn decode(op: u8, body: &[u8]) -> io::Result<Self> {
        let mut i = In(body);
        let r = match op {
            op::HELLO => Self::Hello { folders: i.u64()? },
            op::LOOKUP | op::MKDIR => Self::Entry(i.attr()?),
            op::GETATTR | op::SETATTR => Self::Attr(i.attr()?),
            op::OPEN | op::OPENDIR => Self::Handle(i.u64()?),
            op::CREATE => Self::Created(i.attr()?, i.u64()?),
            op::READ => {
                let data = i.rest();
                if data.len() > MAX_DATA {
                    return Err(invalid("read reply"));
                }
                Self::Data(data)
            }
            op::WRITE => Self::Written(i.u32()?),
            op::READDIR => {
                if body.len() > MAX_DIR_PAGE {
                    return Err(invalid("directory page"));
                }
                let mut entries = Vec::new();
                while !i.0.is_empty() {
                    entries.push(DirEntry {
                        ino: i.u64()?,
                        next: i.u64()?,
                        kind: i.u8()?,
                        name: i.name()?,
                    });
                }
                Self::Dir(entries)
            }
            op::STATFS => Self::Statfs(Statfs {
                blocks: i.u64()?,
                bfree: i.u64()?,
                bavail: i.u64()?,
                files: i.u64()?,
                ffree: i.u64()?,
                bsize: i.u32()?,
                namelen: i.u32()?,
                frsize: i.u32()?,
            }),
            op::UNLINK | op::RMDIR | op::RENAME | op::RELEASE | op::RELEASEDIR | op::FSYNC => {
                Self::Empty
            }
            _ => return Err(invalid("no reply for this op")),
        };
        i.end()?;
        Ok(r)
    }
}

/// A reply body, or its errno.
pub type RawReply = Result<Vec<u8>, i32>;

fn frame(w: &mut impl Write, id: u64, head: &[u8], body: &[u8]) -> io::Result<()> {
    let len = 8 + head.len() + body.len();
    if len > MAX_FRAME {
        return Err(invalid("frame too large"));
    }
    let mut buf = Vec::with_capacity(4 + len);
    buf.extend_from_slice(&(len as u32).to_le_bytes());
    buf.extend_from_slice(&id.to_le_bytes());
    buf.extend_from_slice(head);
    buf.extend_from_slice(body);
    w.write_all(&buf)
}

/// Reads one frame: `(id, head, body)` with a head of `head_len` bytes.
/// `Ok(None)` on a clean end of stream before a frame.
fn read_frame(r: &mut impl Read, head_len: usize) -> io::Result<Option<(u64, Vec<u8>)>> {
    let mut len = [0; 4];
    match r.read_exact(&mut len) {
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        other => other?,
    }
    let len = u32::from_le_bytes(len) as usize;
    if !(8 + head_len..=MAX_FRAME).contains(&len) {
        return Err(invalid("frame length"));
    }
    let mut buf = vec![0; len];
    r.read_exact(&mut buf)?;
    let id = u64::from_le_bytes(buf[..8].try_into().unwrap());
    Ok(Some((id, buf.split_off(8))))
}

/// A name over `MAX_NAME` is refused (`InvalidInput`); nothing is written.
pub fn write_request(w: &mut impl Write, id: u64, req: &Request) -> io::Result<()> {
    let mut o = Out::default();
    req.body(&mut o);
    frame(w, id, &[req.op()], &o.body()?)
}

/// `Ok(None)` when the peer closed the stream between frames.
pub fn read_request(r: &mut impl Read) -> io::Result<Option<(u64, Request)>> {
    let Some((id, rest)) = read_frame(r, 1)? else {
        return Ok(None);
    };
    Ok(Some((id, Request::decode(rest[0], &rest[1..])?)))
}

/// `Err(errno)` sends the errno with no body. A 0 errno is invalid. A
/// name over `MAX_NAME` is refused (`InvalidInput`); nothing is written.
pub fn write_reply(w: &mut impl Write, id: u64, reply: Result<&Reply, i32>) -> io::Result<()> {
    match reply {
        Ok(reply) => {
            let mut o = Out::default();
            reply.body(&mut o);
            frame(w, id, &0i32.to_le_bytes(), &o.body()?)
        }
        Err(0) => Err(invalid("zero errno")),
        Err(errno) => frame(w, id, &errno.to_le_bytes(), &[]),
    }
}

/// `(id, Ok(body))` or `(id, Err(errno))`; decode the body with
/// `Reply::decode` and the op of the request `id`.
pub fn read_reply(r: &mut impl Read) -> io::Result<Option<(u64, RawReply)>> {
    let Some((id, rest)) = read_frame(r, 4)? else {
        return Ok(None);
    };
    let errno = i32::from_le_bytes(rest[..4].try_into().unwrap());
    let body = rest[4..].to_vec();
    match errno {
        0 => Ok(Some((id, Ok(body)))),
        e if e > 0 && body.is_empty() => Ok(Some((id, Err(e)))),
        _ => Err(invalid("reply status")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(req: Request) {
        let mut buf = Vec::new();
        write_request(&mut buf, 7, &req).unwrap();
        let (id, back) = read_request(&mut buf.as_slice()).unwrap().unwrap();
        assert_eq!((id, back), (7, req));
    }

    #[test]
    fn every_request_round_trips() {
        let t = Time { sec: -3, nsec: 9 };
        for req in [
            Request::Hello { version: VERSION },
            Request::Lookup {
                parent: TOP,
                name: b"0".to_vec(),
            },
            Request::Forget { node: 9, count: 2 },
            Request::Getattr { node: 9 },
            Request::Setattr {
                node: 9,
                valid: set::MODE | set::SIZE,
                mode: 0o644,
                size: 5,
                atime: t,
                mtime: t,
            },
            Request::Open {
                node: 9,
                flags: libc::O_RDWR as u32,
            },
            Request::Read {
                handle: 3,
                offset: u64::MAX - 1,
                size: MAX_DATA as u32,
            },
            Request::Write {
                handle: 3,
                offset: 1 << 40,
                data: vec![7; MAX_DATA],
            },
            Request::Release { handle: 3 },
            Request::Fsync {
                handle: 3,
                datasync: true,
            },
            Request::Opendir { node: 9 },
            Request::Readdir {
                handle: 4,
                cookie: 0,
                max: MAX_DIR_PAGE as u32,
            },
            Request::Releasedir { handle: 4 },
            Request::Create {
                parent: 9,
                mode: 0o600,
                flags: 2,
                name: b"n".to_vec(),
            },
            Request::Mkdir {
                parent: 9,
                mode: 0o700,
                name: vec![b'd'; MAX_NAME],
            },
            Request::Unlink {
                parent: 9,
                name: b"n".to_vec(),
            },
            Request::Rmdir {
                parent: 9,
                name: b"d".to_vec(),
            },
            Request::Rename {
                old_parent: 9,
                new_parent: 10,
                flags: RENAME_NOREPLACE,
                old_name: b"a".to_vec(),
                new_name: b"b".to_vec(),
            },
            Request::Statfs { node: 9 },
            Request::Abort,
        ] {
            round(req);
        }
    }

    #[test]
    fn replies_round_trip_and_errors_carry_no_body() {
        let a = Attr {
            node: 5,
            size: 1 << 33,
            // S_IFREG | 0o644; libc's S_IFREG is u16 on macOS.
            mode: 0o100_644,
            nlink: 1,
            ..Attr::default()
        };
        let cases = [
            (op::LOOKUP, Reply::Entry(a)),
            (op::CREATE, Reply::Created(a, 8)),
            (op::READ, Reply::Data(vec![1; 9])),
            (op::WRITE, Reply::Written(9)),
            (
                op::READDIR,
                Reply::Dir(vec![DirEntry {
                    ino: 3,
                    next: 1,
                    kind: libc::DT_DIR,
                    name: b"x".to_vec(),
                }]),
            ),
            (op::RENAME, Reply::Empty),
            (op::HELLO, Reply::Hello { folders: 40 }),
        ];
        for (op, reply) in cases {
            let mut buf = Vec::new();
            write_reply(&mut buf, 1, Ok(&reply)).unwrap();
            let (id, body) = read_reply(&mut buf.as_slice()).unwrap().unwrap();
            assert_eq!((id, Reply::decode(op, &body.unwrap()).unwrap()), (1, reply));
        }
        let mut buf = Vec::new();
        write_reply(&mut buf, 2, Err(errno::STALE)).unwrap();
        assert_eq!(
            read_reply(&mut buf.as_slice()).unwrap(),
            Some((2, Err(libc::ESTALE)))
        );
        assert!(write_reply(&mut Vec::new(), 2, Err(0)).is_err());
    }

    #[test]
    fn bad_frames_end_the_stream() {
        // Bad names, oversize data, unknown ops and trailing bytes.
        for (op, body) in [
            (
                op::LOOKUP,
                [&1u64.to_le_bytes()[..], &[2, b'.', b'.']].concat(),
            ),
            (op::LOOKUP, [&1u64.to_le_bytes()[..], &[1, b'/']].concat()),
            (op::GETATTR, [&1u64.to_le_bytes()[..], &[0]].concat()),
            (99, vec![]),
        ] {
            let mut buf = Vec::new();
            frame(&mut buf, 1, &[op], &body).unwrap();
            assert!(read_request(&mut buf.as_slice()).is_err());
        }
        let mut huge = (MAX_FRAME as u32 + 1).to_le_bytes().to_vec();
        huge.extend_from_slice(&[0; 16]);
        assert!(read_request(&mut huge.as_slice()).is_err());
        assert!(read_request(&mut [].as_slice()).unwrap().is_none());
    }

    #[test]
    fn a_name_over_255_bytes_is_refused_and_never_wraps() {
        let long = vec![b'a'; MAX_NAME + 1];
        let max = vec![b'a'; MAX_NAME];
        let requests = [
            Request::Lookup {
                parent: 1,
                name: long.clone(),
            },
            Request::Rename {
                old_parent: 2,
                new_parent: 2,
                flags: 0,
                old_name: b"a".to_vec(),
                new_name: long.clone(),
            },
        ];
        for req in requests {
            let mut buf = Vec::new();
            let e = write_request(&mut buf, 1, &req).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
            assert!(buf.is_empty(), "nothing is written");
        }
        let page = |name: &[u8]| {
            Reply::Dir(vec![DirEntry {
                ino: 3,
                next: 1,
                kind: libc::DT_REG,
                name: name.to_vec(),
            }])
        };
        let mut buf = Vec::new();
        let e = write_reply(&mut buf, 1, Ok(&page(&long))).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        assert!(buf.is_empty());

        // 255 bytes is the last length that fits.
        round(Request::Lookup {
            parent: 1,
            name: max.clone(),
        });
        write_reply(&mut buf, 1, Ok(&page(&max))).unwrap();
        let (_, body) = read_reply(&mut buf.as_slice()).unwrap().unwrap();
        assert_eq!(
            Reply::decode(op::READDIR, &body.unwrap()).unwrap(),
            page(&max)
        );
    }
}
