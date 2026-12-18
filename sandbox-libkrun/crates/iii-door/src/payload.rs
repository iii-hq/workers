//! The payload descriptor (design sections 4.2, 12; review M1, H2).
//!
//! ```text
//! payload-fd ── check_sealed: memfd, regular, seals ⊇ WRITE|GROW|SHRINK|SEAL, 64 B <= size <= 256 MiB, owner x bit
//!   role vmm  ── hash(payload-fd)  ───────────────────────────────┐
//!   role jail ── private_copy ── hash(copy) ──────────────────────┤  pread [0, st_size), ELF header from the same pass
//!                                                                 └─> sha256 → verify::admit → exec that fd
//! ```
//!
//! - The size is `fstat.st_size` taken once after the seal check (the seals
//!   fix it); the hash reads `[0, size)` with `pread` only, never the shared
//!   file offset; a short read is [`DoorError::PayloadRead`].
//! - `F_SEAL_FUTURE_WRITE` alone is not enough: `F_SEAL_WRITE` is required.
//! - Role `jail`: the door copies into its own memfd
//!   (`MFD_CLOEXEC|MFD_ALLOW_SEALING|MFD_EXEC`, name [`COPY_NAME`]), seals it
//!   with [`REQUIRED_SEALS`], sets mode [`COPY_MODE`], drops every writable
//!   descriptor of it, then hashes and execs THAT copy (never the caller's
//!   descriptor): unreadable at exec, so the payload stays non-dumpable.
//! - Role `vmm`: no copy (132 MiB, pages shared through the adapter's one
//!   memfd); the payload sets `PR_SET_DUMPABLE 0` first (accepted residual).
//! - `check` and exec call the same [`crate::exec::admit`].

use crate::{
    arch::{Arch, ELF_HEADER_LEN},
    error::DoorError,
};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};

/// The largest payload.
pub const PAYLOAD_MAX: u64 = 256 * 1024 * 1024;
/// The seals the payload (and the jail copy) must hold.
pub const REQUIRED_SEALS: i32 =
    libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;
/// The mode of the jail copy: execute only for its owner.
pub const COPY_MODE: u32 = 0o100;
/// The memfd name of the jail copy (`/proc/<pid>/exe` shows `/memfd:iii-jail (deleted)`).
pub const COPY_NAME: &std::ffi::CStr = c"iii-jail";

/// The smallest payload: one ELF64 header.
pub const PAYLOAD_MIN: u64 = crate::arch::ELF_HEADER_LEN as u64;
/// The chunk of each `pread`.
const CHUNK: usize = 1 << 20;
/// `TMPFS_MAGIC`: memfds live on the kernel's internal shmem mount.
const TMPFS_MAGIC: i64 = 0x0102_1994;
/// `MFD_EXEC` (Linux 6.3): an executable memfd even when
/// `vm.memfd_noexec` is 1.
const MFD_EXEC: libc::c_uint = 0x10;

/// Refuse when `/proc/sys/vm/memfd_noexec` is 2 ([`DoorError::MemfdNoexec`]).
/// A missing file (Linux before 6.3) or any other value passes: the kernel
/// still enforces its own rule at the exec.
pub fn check_memfd_exec_allowed() -> Result<(), DoorError> {
    memfd_noexec_decision(std::fs::read(crate::paths::MEMFD_NOEXEC).ok().as_deref())
}

fn memfd_noexec_decision(value: Option<&[u8]>) -> Result<(), DoorError> {
    match value {
        Some(v) if v.trim_ascii() == b"2" => Err(DoorError::MemfdNoexec),
        _ => Ok(()),
    }
}

/// The seal, type, mode and size checks; returns the size.
///
/// ```text
/// fstat: regular file            ─┐
/// fstatfs: tmpfs (pattern-filled) ├─ else NotSealedMemfd
/// F_GET_SEALS ⊇ REQUIRED_SEALS   ─┘   (a plain tmpfs file keeps F_SEAL_SEAL alone)
/// fstat again: PAYLOAD_MIN <= st_size <= PAYLOAD_MAX ── else PayloadSize
///              owner execute bit                     ── else PayloadNotExecutable
/// ```
pub fn check_sealed(fd: BorrowedFd<'_>) -> Result<u64, DoorError> {
    let not_sealed = DoorError::NotSealedMemfd;
    let st = fstat(fd).map_err(|_| not_sealed.clone())?;
    if st.st_mode & libc::S_IFMT != libc::S_IFREG {
        return Err(not_sealed);
    }
    let mut fs = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: the pattern covers the whole struct; fstatfs writes into it.
    let fs = unsafe {
        std::ptr::write_bytes(fs.as_mut_ptr(), 0xa5, 1);
        if libc::fstatfs(fd.as_raw_fd(), fs.as_mut_ptr()) != 0 {
            return Err(not_sealed);
        }
        fs.assume_init()
    };
    if fs.f_type as i64 != TMPFS_MAGIC {
        return Err(not_sealed);
    }
    // SAFETY: F_GET_SEALS reads the seals of an open descriptor.
    let seals = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GET_SEALS) };
    if seals < 0 || seals & REQUIRED_SEALS != REQUIRED_SEALS {
        return Err(not_sealed);
    }
    // The seals now fix the size and the bytes.
    let st = fstat(fd).map_err(|_| not_sealed)?;
    let size = u64::try_from(st.st_size).map_err(|_| DoorError::PayloadSize)?;
    if !(PAYLOAD_MIN..=PAYLOAD_MAX).contains(&size) {
        return Err(DoorError::PayloadSize);
    }
    if st.st_mode & libc::S_IXUSR == 0 {
        return Err(DoorError::PayloadNotExecutable);
    }
    Ok(size)
}

/// Role `jail`: the door's own sealed copy of `[0, size)` of `fd`.
///
/// `memfd_create(COPY_NAME, MFD_CLOEXEC|MFD_ALLOW_SEALING|MFD_EXEC)` (without
/// `MFD_EXEC` on a kernel that does not know it), `pread`/`pwrite` copy,
/// [`REQUIRED_SEALS`], reopen read-only through `/proc/self/fd` (an exec
/// fails while a writable descriptor exists), drop the writable one, then
/// `fchmod` [`COPY_MODE`] (after the reopen: 0100 has no read bit). The
/// result is checked with `fstat` and `F_GET_SEALS`. Failure:
/// [`DoorError::PayloadCopy`], or [`DoorError::PayloadRead`] when the
/// caller's descriptor cannot be read.
pub fn private_copy(fd: BorrowedFd<'_>, size: u64) -> Result<OwnedFd, DoorError> {
    let copy_err = |_| DoorError::PayloadCopy;
    let flags = libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING;
    // SAFETY: a constant name; the result is checked.
    let mut raw = unsafe { libc::memfd_create(COPY_NAME.as_ptr(), flags | MFD_EXEC) };
    if raw < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINVAL) {
        // SAFETY: as above.
        raw = unsafe { libc::memfd_create(COPY_NAME.as_ptr(), flags) };
    }
    if raw < 0 {
        return Err(DoorError::PayloadCopy);
    }
    // SAFETY: a descriptor this call just made.
    let writable = unsafe { OwnedFd::from_raw_fd(raw) };
    let len = libc::off_t::try_from(size).map_err(|_| DoorError::PayloadSize)?;
    // SAFETY: plain ftruncate of our own memfd.
    if unsafe { libc::ftruncate(writable.as_raw_fd(), len) } != 0 {
        return Err(DoorError::PayloadCopy);
    }
    let mut buf = vec![0u8; CHUNK];
    let mut off = 0u64;
    while off < size {
        let n = pread_some(fd, &mut buf[..chunk_len(size, off)], off)?;
        write_all_at(writable.as_fd(), &buf[..n], off).map_err(copy_err)?;
        off += n as u64;
    }
    // SAFETY: F_ADD_SEALS on our own memfd.
    if unsafe { libc::fcntl(writable.as_raw_fd(), libc::F_ADD_SEALS, REQUIRED_SEALS) } != 0 {
        return Err(DoorError::PayloadCopy);
    }
    let path = format!("/proc/self/fd/{}", writable.as_raw_fd());
    let path = std::ffi::CString::new(path).map_err(|_| DoorError::PayloadCopy)?;
    // SAFETY: a NUL-terminated path; the result is checked.
    let raw = unsafe { libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
    if raw < 0 {
        return Err(DoorError::PayloadCopy);
    }
    // SAFETY: a descriptor this call just opened.
    let copy = unsafe { OwnedFd::from_raw_fd(raw) };
    drop(writable);
    // SAFETY: fchmod of our own memfd.
    if unsafe { libc::fchmod(copy.as_raw_fd(), COPY_MODE as libc::mode_t) } != 0 {
        return Err(DoorError::PayloadCopy);
    }
    let st = fstat(copy.as_fd()).map_err(copy_err)?;
    // SAFETY: F_GET_SEALS / F_GETFL read flags of an open descriptor.
    let (seals, fl) = unsafe {
        (
            libc::fcntl(copy.as_raw_fd(), libc::F_GET_SEALS),
            libc::fcntl(copy.as_raw_fd(), libc::F_GETFL),
        )
    };
    if st.st_mode & 0o7777 != COPY_MODE
        || st.st_size != len
        || seals < 0
        || seals & REQUIRED_SEALS != REQUIRED_SEALS
        || fl < 0
        || fl & libc::O_ACCMODE != libc::O_RDONLY
    {
        return Err(DoorError::PayloadCopy);
    }
    Ok(copy)
}

/// SHA-256 of `[0, size)` of `fd` by `pread`, and the native-ELF check of
/// its first [`crate::arch::ELF_HEADER_LEN`] bytes for `arch`.
pub fn hash(fd: BorrowedFd<'_>, size: u64, arch: Arch) -> Result<[u8; 32], DoorError> {
    use sha2::{Digest, Sha256};
    if size < PAYLOAD_MIN {
        return Err(DoorError::PayloadSize);
    }
    let mut hasher = Sha256::new();
    let mut header = [0u8; ELF_HEADER_LEN];
    let mut have = 0;
    let mut buf = vec![0u8; CHUNK];
    let mut off = 0u64;
    while off < size {
        let n = pread_some(fd, &mut buf[..chunk_len(size, off)], off)?;
        if have < ELF_HEADER_LEN {
            let take = (ELF_HEADER_LEN - have).min(n);
            header[have..have + take].copy_from_slice(&buf[..take]);
            have += take;
            if have == ELF_HEADER_LEN {
                crate::arch::check_native_elf(&header, arch)?;
            }
        }
        hasher.update(&buf[..n]);
        off += n as u64;
    }
    if have < ELF_HEADER_LEN {
        return Err(DoorError::PayloadSize);
    }
    Ok(hasher.finalize().into())
}

/// `PT_INTERP`: the program needs a dynamic loader.
const PT_INTERP: u32 = 3;
/// The size of one ELF64 program header.
const PHDR_LEN: usize = 56;
/// The most program headers the door reads (real binaries have about 15).
const PHDR_MAX: usize = 256;

/// Where the program header table of an ELF64 LE `header` lies:
/// `(offset, length)`, inside `[0, size)`. A table that is empty, too
/// large, out of the file or not made of 56-byte entries is
/// [`DoorError::NotNativeElf`].
pub fn program_headers(header: &[u8], size: u64) -> Result<(u64, usize), DoorError> {
    let bad = DoorError::NotNativeElf;
    let h = header.get(..ELF_HEADER_LEN).ok_or(bad.clone())?;
    let phoff = u64::from_le_bytes(h[32..40].try_into().expect("8 bytes"));
    let phentsize = usize::from(u16::from_le_bytes([h[54], h[55]]));
    let phnum = usize::from(u16::from_le_bytes([h[56], h[57]]));
    if phentsize != PHDR_LEN || phnum == 0 || phnum > PHDR_MAX {
        return Err(bad);
    }
    let len = phnum * PHDR_LEN;
    match phoff.checked_add(len as u64) {
        Some(end) if end <= size => Ok((phoff, len)),
        _ => Err(bad),
    }
}

/// Whether a program header table has a `PT_INTERP` entry.
pub fn has_interpreter(table: &[u8]) -> bool {
    table
        .chunks_exact(PHDR_LEN)
        .any(|ph| u32::from_le_bytes(ph[..4].try_into().expect("4 bytes")) == PT_INTERP)
}

/// Refuse a payload that needs a program interpreter
/// ([`DoorError::DynamicPayload`]): the profile's exec is not a secure exec
/// (`AT_SECURE` 0), so a dynamic loader would honour `LD_PRELOAD` and
/// friends from the environment the door passes on (role `jail`). `fd` is
/// the descriptor the door execs (the private copy for role `jail`); its
/// ELF header was checked by [`hash`].
pub fn check_static(fd: BorrowedFd<'_>, size: u64) -> Result<(), DoorError> {
    let mut header = [0u8; ELF_HEADER_LEN];
    read_exact_at(fd, &mut header, 0)?;
    let (offset, len) = program_headers(&header, size)?;
    let mut table = vec![0u8; len];
    read_exact_at(fd, &mut table, offset)?;
    if has_interpreter(&table) {
        return Err(DoorError::DynamicPayload);
    }
    Ok(())
}

fn read_exact_at(fd: BorrowedFd<'_>, buf: &mut [u8], off: u64) -> Result<(), DoorError> {
    let mut got = 0;
    while got < buf.len() {
        got += pread_some(fd, &mut buf[got..], off + got as u64)?;
    }
    Ok(())
}

fn chunk_len(size: u64, off: u64) -> usize {
    usize::try_from(size - off).map_or(CHUNK, |left| left.min(CHUNK))
}

/// One `pread` at `off` (EINTR retried). 0 bytes before the end, or an
/// error, is [`DoorError::PayloadRead`].
fn pread_some(fd: BorrowedFd<'_>, buf: &mut [u8], off: u64) -> Result<usize, DoorError> {
    let off = libc::off_t::try_from(off).map_err(|_| DoorError::PayloadRead)?;
    loop {
        // SAFETY: `buf` is valid for its length.
        let n = unsafe { libc::pread(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), off) };
        if n < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        return match usize::try_from(n) {
            Ok(n) if n > 0 && n <= buf.len() => Ok(n),
            _ => Err(DoorError::PayloadRead),
        };
    }
}

fn write_all_at(fd: BorrowedFd<'_>, mut buf: &[u8], mut off: u64) -> std::io::Result<()> {
    while !buf.is_empty() {
        let at = libc::off_t::try_from(off)
            .map_err(|_| std::io::Error::from_raw_os_error(libc::EFBIG))?;
        // SAFETY: `buf` is valid for its length.
        let n = unsafe { libc::pwrite(fd.as_raw_fd(), buf.as_ptr().cast(), buf.len(), at) };
        if n < 0 {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return Err(e);
        }
        let n = n as usize;
        if n == 0 {
            return Err(std::io::Error::from_raw_os_error(libc::EIO));
        }
        buf = &buf[n..];
        off += n as u64;
    }
    Ok(())
}

fn fstat(fd: BorrowedFd<'_>) -> std::io::Result<libc::stat> {
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: fstat writes the whole struct on success.
    if unsafe { libc::fstat(fd.as_raw_fd(), st.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: fstat succeeded.
    Ok(unsafe { st.assume_init() })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    /// An ELF64 LE header for `arch`, then `len - 64` bytes of a pattern.
    /// An ELF64 LE header for `arch`, padded to `len` with a pattern; from
    /// 120 bytes on, also one `PT_LOAD` program header (a static program).
    pub(crate) fn elf(arch: Arch, len: usize) -> Vec<u8> {
        let mut bytes: Vec<u8> = (0..len).map(|i| (i * 7 % 251) as u8).collect();
        bytes[..20].copy_from_slice(&[
            0x7f, b'E', b'L', b'F', 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0,
        ]);
        bytes[18..20].copy_from_slice(&arch.e_machine().to_le_bytes());
        bytes[20..24].copy_from_slice(&1u32.to_le_bytes());
        if len >= ELF_HEADER_LEN + PHDR_LEN {
            bytes = static_elf_from(bytes, false);
        }
        bytes
    }

    /// A minimal ELF64 LE executable for `arch` with one `PT_LOAD` program
    /// header (and a `PT_INTERP` one when `dynamic`), padded to `len`.
    pub(crate) fn static_elf(arch: Arch, len: usize, dynamic: bool) -> Vec<u8> {
        static_elf_from(elf(arch, len), dynamic)
    }

    fn static_elf_from(mut bytes: Vec<u8>, dynamic: bool) -> Vec<u8> {
        let phnum: u16 = if dynamic { 2 } else { 1 };
        bytes[32..40].copy_from_slice(&64u64.to_le_bytes());
        bytes[54..56].copy_from_slice(&(PHDR_LEN as u16).to_le_bytes());
        bytes[56..58].copy_from_slice(&phnum.to_le_bytes());
        let load = 1u32;
        bytes[64..68].copy_from_slice(&load.to_le_bytes());
        if dynamic {
            bytes[64 + PHDR_LEN..68 + PHDR_LEN].copy_from_slice(&PT_INTERP.to_le_bytes());
        }
        bytes
    }

    pub(crate) fn native() -> Arch {
        Arch::native().expect("tests run on x86_64 or aarch64")
    }

    /// A memfd holding `bytes` with mode `mode` and `seals` added, reopened
    /// read-only (as the adapter passes it).
    pub(crate) fn memfd(bytes: &[u8], mode: u32, seals: i32) -> OwnedFd {
        let flags = libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING;
        let mut fd = unsafe { libc::memfd_create(c"test".as_ptr(), flags | MFD_EXEC) };
        if fd < 0 {
            fd = unsafe { libc::memfd_create(c"test".as_ptr(), flags) };
        }
        assert!(fd >= 0);
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        write_all_at(fd.as_fd(), bytes, 0).unwrap();
        if seals != 0 {
            assert_eq!(
                unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_ADD_SEALS, seals) },
                0
            );
        }
        let path = std::ffi::CString::new(format!("/proc/self/fd/{}", fd.as_raw_fd())).unwrap();
        let ro = unsafe { libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
        assert!(ro >= 0);
        // After the reopen: a mode without read would refuse it.
        assert_eq!(unsafe { libc::fchmod(ro, mode) }, 0);
        unsafe { OwnedFd::from_raw_fd(ro) }
    }

    pub(crate) fn sealed(bytes: &[u8]) -> OwnedFd {
        memfd(bytes, 0o755, REQUIRED_SEALS)
    }

    #[test]
    fn memfd_noexec_values() {
        assert_eq!(memfd_noexec_decision(None), Ok(()));
        assert_eq!(memfd_noexec_decision(Some(b"0\n")), Ok(()));
        assert_eq!(memfd_noexec_decision(Some(b"1\n")), Ok(()));
        assert_eq!(
            memfd_noexec_decision(Some(b"2\n")),
            Err(DoorError::MemfdNoexec)
        );
        assert_eq!(
            memfd_noexec_decision(Some(b"2")),
            Err(DoorError::MemfdNoexec)
        );
        // This host's value gives the same answer as the decision.
        let here = std::fs::read(crate::paths::MEMFD_NOEXEC).ok();
        assert_eq!(
            check_memfd_exec_allowed(),
            memfd_noexec_decision(here.as_deref())
        );
    }

    #[test]
    fn a_sealed_executable_memfd_passes() {
        let bytes = elf(native(), 4096);
        let fd = sealed(&bytes);
        assert_eq!(check_sealed(fd.as_fd()), Ok(4096));
    }

    #[test]
    fn every_missing_seal_refuses() {
        let bytes = elf(native(), 4096);
        let s = [
            libc::F_SEAL_WRITE,
            libc::F_SEAL_GROW,
            libc::F_SEAL_SHRINK,
            libc::F_SEAL_SEAL,
        ];
        for missing in s {
            let fd = memfd(&bytes, 0o755, REQUIRED_SEALS & !missing);
            assert_eq!(
                check_sealed(fd.as_fd()),
                Err(DoorError::NotSealedMemfd),
                "{missing:#x}"
            );
        }
        // F_SEAL_FUTURE_WRITE does not stand in for F_SEAL_WRITE.
        let future = (REQUIRED_SEALS & !libc::F_SEAL_WRITE) | libc::F_SEAL_FUTURE_WRITE;
        let fd = memfd(&bytes, 0o755, future);
        assert_eq!(check_sealed(fd.as_fd()), Err(DoorError::NotSealedMemfd));
    }

    #[test]
    fn other_descriptors_refuse() {
        // A file on disk.
        let file = std::fs::File::open("/proc/self/exe").unwrap();
        assert_eq!(check_sealed(file.as_fd()), Err(DoorError::NotSealedMemfd));
        // A pipe.
        let mut p = [0; 2];
        assert_eq!(unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        let (r, w) = unsafe { (OwnedFd::from_raw_fd(p[0]), OwnedFd::from_raw_fd(p[1])) };
        assert_eq!(check_sealed(r.as_fd()), Err(DoorError::NotSealedMemfd));
        drop(w);
        // A folder.
        let dir = std::fs::File::open("/").unwrap();
        assert_eq!(check_sealed(dir.as_fd()), Err(DoorError::NotSealedMemfd));
    }

    #[test]
    fn size_and_mode_refusals() {
        let fd = sealed(&elf(native(), 64)[..63]);
        assert_eq!(check_sealed(fd.as_fd()), Err(DoorError::PayloadSize));
        let fd = sealed(&[]);
        assert_eq!(check_sealed(fd.as_fd()), Err(DoorError::PayloadSize));
        let fd = sealed(&elf(native(), 64));
        assert_eq!(check_sealed(fd.as_fd()), Ok(64));
        // One byte over the limit (sparse: no memory used).
        let big = unsafe {
            libc::memfd_create(c"big".as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING)
        };
        let big = unsafe { OwnedFd::from_raw_fd(big) };
        assert_eq!(
            unsafe { libc::ftruncate(big.as_raw_fd(), (PAYLOAD_MAX + 1) as libc::off_t) },
            0
        );
        assert_eq!(unsafe { libc::fchmod(big.as_raw_fd(), 0o755) }, 0);
        assert_eq!(
            unsafe { libc::fcntl(big.as_raw_fd(), libc::F_ADD_SEALS, REQUIRED_SEALS) },
            0
        );
        assert_eq!(check_sealed(big.as_fd()), Err(DoorError::PayloadSize));
        // No owner execute bit (a MFD_NOEXEC_SEAL memfd looks like this).
        let fd = memfd(&elf(native(), 4096), 0o644, REQUIRED_SEALS);
        assert_eq!(
            check_sealed(fd.as_fd()),
            Err(DoorError::PayloadNotExecutable)
        );
        let fd = memfd(&elf(native(), 4096), 0o011, REQUIRED_SEALS);
        assert_eq!(
            check_sealed(fd.as_fd()),
            Err(DoorError::PayloadNotExecutable)
        );
    }

    #[test]
    fn hash_covers_zero_to_size_whatever_the_offset() {
        let bytes = elf(native(), 3 * CHUNK + 17);
        let want: [u8; 32] = Sha256::digest(&bytes).into();
        let fd = sealed(&bytes);
        // The shared offset sits in the middle: the hash still starts at 0.
        assert_eq!(
            unsafe { libc::lseek(fd.as_raw_fd(), 1000, libc::SEEK_SET) },
            1000
        );
        assert_eq!(hash(fd.as_fd(), bytes.len() as u64, native()), Ok(want));
        assert_eq!(
            unsafe { libc::lseek(fd.as_raw_fd(), 0, libc::SEEK_CUR) },
            1000
        );
        // A size past the end is a short read.
        assert_eq!(
            hash(fd.as_fd(), bytes.len() as u64 + 1, native()),
            Err(DoorError::PayloadRead)
        );
        assert_eq!(hash(fd.as_fd(), 63, native()), Err(DoorError::PayloadSize));
    }

    #[test]
    fn hash_refuses_a_foreign_or_non_elf_payload() {
        let foreign = match native() {
            Arch::X86_64 => Arch::Aarch64,
            Arch::Aarch64 => Arch::X86_64,
        };
        let fd = sealed(&elf(foreign, 4096));
        assert_eq!(
            hash(fd.as_fd(), 4096, native()),
            Err(DoorError::NotNativeElf)
        );
        let mut script = b"#!/bin/sh\n".to_vec();
        script.resize(4096, b' ');
        let fd = sealed(&script);
        assert_eq!(
            hash(fd.as_fd(), 4096, native()),
            Err(DoorError::NotNativeElf)
        );
        let mut elf32 = elf(native(), 4096);
        elf32[4] = 1;
        let fd = sealed(&elf32);
        assert_eq!(
            hash(fd.as_fd(), 4096, native()),
            Err(DoorError::NotNativeElf)
        );
    }

    #[test]
    fn a_program_interpreter_is_found_or_refused() {
        let fd = sealed(&static_elf(native(), 4096, false));
        assert_eq!(check_static(fd.as_fd(), 4096), Ok(()));
        let fd = sealed(&static_elf(native(), 4096, true));
        assert_eq!(
            check_static(fd.as_fd(), 4096),
            Err(DoorError::DynamicPayload)
        );
        // The real binaries: this (glibc) test binary has an interpreter.
        let me = std::fs::read("/proc/self/exe").unwrap();
        let (off, len) = program_headers(&me, me.len() as u64).unwrap();
        let table = &me[off as usize..off as usize + len];
        assert_eq!(
            has_interpreter(table),
            cfg!(not(all(target_env = "musl", target_feature = "crt-static")))
        );
        // Malformed tables.
        let base = static_elf(native(), 4096, false);
        let mut cases = Vec::new();
        for (at, value) in [
            (54usize, &[0x20u8, 0][..]),           // phentsize 32
            (56, &[0, 0]),                         // phnum 0
            (56, &[0xff, 0xff]),                   // phnum PN_XNUM
            (32, &[0xf0, 0x0f, 0, 0, 0, 0, 0, 0]), // table past the end
            (32, &[0xff; 8]),                      // offset overflow
        ] {
            let mut b = base.clone();
            b[at..at + value.len()].copy_from_slice(value);
            cases.push(b);
        }
        for b in cases {
            let fd = sealed(&b);
            assert_eq!(check_static(fd.as_fd(), 4096), Err(DoorError::NotNativeElf));
        }
    }

    #[test]
    fn the_private_copy_is_sealed_read_only_and_execute_only() {
        let bytes = elf(native(), CHUNK + 99);
        let src = sealed(&bytes);
        unsafe { libc::lseek(src.as_raw_fd(), 5, libc::SEEK_SET) };
        let copy = private_copy(src.as_fd(), bytes.len() as u64).unwrap();
        let st = fstat(copy.as_fd()).unwrap();
        assert_eq!(st.st_mode & 0o7777, COPY_MODE);
        assert_eq!(st.st_size as usize, bytes.len());
        let seals = unsafe { libc::fcntl(copy.as_raw_fd(), libc::F_GET_SEALS) };
        assert_eq!(seals & REQUIRED_SEALS, REQUIRED_SEALS);
        let fl = unsafe { libc::fcntl(copy.as_raw_fd(), libc::F_GETFL) };
        assert_eq!(fl & libc::O_ACCMODE, libc::O_RDONLY);
        let fd_flags = unsafe { libc::fcntl(copy.as_raw_fd(), libc::F_GETFD) };
        assert_ne!(fd_flags & libc::FD_CLOEXEC, 0);
        // It passes the payload checks and hashes to the same bytes.
        assert_eq!(check_sealed(copy.as_fd()), Ok(bytes.len() as u64));
        let want: [u8; 32] = Sha256::digest(&bytes).into();
        assert_eq!(hash(copy.as_fd(), bytes.len() as u64, native()), Ok(want));
        let link = std::fs::read_link(format!("/proc/self/fd/{}", copy.as_raw_fd())).unwrap();
        assert!(
            link.to_string_lossy().starts_with("/memfd:iii-jail"),
            "{link:?}"
        );
        // No second open: mode 0100 has no read bit for the owner (root, with
        // CAP_DAC_OVERRIDE, would pass).
        if unsafe { libc::geteuid() } != 0 {
            assert!(std::fs::File::open(format!("/proc/self/fd/{}", copy.as_raw_fd())).is_err());
        }
        // A size past the caller's end is a read failure.
        assert_eq!(
            private_copy(src.as_fd(), bytes.len() as u64 + 1).unwrap_err(),
            DoorError::PayloadRead
        );
    }
}
