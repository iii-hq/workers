// Shared by build.rs and tests/firmware_check.rs through include!, so it stays
// self-contained (sha2 is the only dependency).

/// Validates an embedded firmware file: the magic must match its extension
/// (so a Git LFS pointer or an HTML error page fails), and its sha256 must
/// equal its `SHA256SUMS` line (`<hex>  <file name>`, as `shasum -a 256` prints).
pub fn check_firmware(file_name: &str, bytes: &[u8], sha256sums: &str) -> Result<(), String> {
    use sha2::{Digest, Sha256};

    if file_name.ends_with(".so") {
        if !bytes.starts_with(b"\x7fELF") {
            return Err(format!("{file_name}: not an ELF shared object"));
        }
    } else if file_name.ends_with(".dylib") {
        if !bytes.starts_with(&[0xcf, 0xfa, 0xed, 0xfe]) {
            return Err(format!("{file_name}: not a 64-bit Mach-O dylib"));
        }
    } else {
        return Err(format!("{file_name}: unsupported firmware extension"));
    }

    let expected = sha256sums
        .lines()
        .filter_map(|line| line.split_once(char::is_whitespace))
        .find(|(_, name)| name.trim().trim_start_matches('*') == file_name)
        .map(|(sum, _)| sum)
        .ok_or_else(|| format!("{file_name}: no entry in SHA256SUMS"))?;
    let actual: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(format!(
            "{file_name}: sha256 {actual} does not match SHA256SUMS ({expected})"
        ));
    }
    Ok(())
}

/// The guest kernel of the macOS firmware, linked into the adapter
/// (msb_krun `static-krunfw`). libkrunfw's `kernel.c` keeps the image in
/// `KERNEL_BUNDLE`, a string literal (so one trailing NUL), and returns the
/// load and entry addresses from code. The addresses are pinned here; the
/// image is read from the Mach-O, never run, and its sha256 is pinned too.
pub struct DarwinKernel {
    pub file_name: &'static str,
    pub symbol: &'static str,
    pub len: usize,
    pub guest_addr: u64,
    pub entry_addr: u64,
    pub sha256: &'static str,
}

/// libkrunfw 5.6.2, `libkrunfw-darwin-aarch64.dylib` (an aarch64 `Image`,
/// loaded and entered at 0x8000_0000). Update with the blob (firmware/README.md).
pub const DARWIN_KERNEL: DarwinKernel = DarwinKernel {
    file_name: "libkrunfw-darwin-aarch64.dylib",
    symbol: "_KERNEL_BUNDLE",
    len: 24_641_536,
    guest_addr: 0x8000_0000,
    entry_addr: 0x8000_0000,
    sha256: "793d419d5f2099600f7748649cabae06a5756a8ab9eb45e779fadb40691cfca4",
};

/// The kernel image of `pin` in `dylib`, a 64-bit arm64 Mach-O: the bytes
/// of `pin.symbol` up to the next symbol or the end of its section, without
/// the literal's NUL. Its length, aarch64 `Image` magic and sha256 must match.
pub fn darwin_kernel<'a>(pin: &DarwinKernel, dylib: &'a [u8]) -> Result<&'a [u8], String> {
    use sha2::{Digest, Sha256};

    let name = pin.file_name;
    let at = |off: usize, n: usize| -> Result<&'a [u8], String> {
        off.checked_add(n)
            .and_then(|end| dylib.get(off..end))
            .ok_or_else(|| format!("{name}: truncated Mach-O"))
    };
    let u32_at = |off| at(off, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let u64_at = |off| at(off, 8).map(|b| u64::from_le_bytes(b.try_into().unwrap()));

    // mach_header_64: magic, cputype (CPU_TYPE_ARM64), ..., ncmds at 16.
    if u32_at(0)? != 0xfeed_facf || u32_at(4)? != 0x0100_000c {
        return Err(format!("{name}: not a 64-bit arm64 Mach-O"));
    }
    let ncmds = u32_at(16)? as usize;
    // Sections in load order (n_sect is 1-based): (addr, size, file offset).
    let mut sections: Vec<(u64, u64, u64)> = Vec::new();
    let mut symtab = None;
    let mut cmd = 32;
    for _ in 0..ncmds {
        let (kind, size) = (u32_at(cmd)?, u32_at(cmd + 4)? as usize);
        if size < 8 {
            return Err(format!("{name}: bad load command"));
        }
        match kind {
            // LC_SEGMENT_64: 72-byte header, nsects at 64, then 80-byte sections.
            0x19 => {
                for i in 0..u32_at(cmd + 64)? as usize {
                    let s = cmd + 72 + i * 80;
                    sections.push((u64_at(s + 32)?, u64_at(s + 40)?, u32_at(s + 48)? as u64));
                }
            }
            // LC_SYMTAB: symoff, nsyms, stroff, strsize.
            0x2 => {
                symtab = Some((
                    u32_at(cmd + 8)?,
                    u32_at(cmd + 12)?,
                    u32_at(cmd + 16)?,
                    u32_at(cmd + 20)?,
                ))
            }
            _ => {}
        }
        cmd += size;
    }
    let (symoff, nsyms, stroff, strsize) =
        symtab.ok_or_else(|| format!("{name}: no symbol table"))?;
    let strings = at(stroff as usize, strsize as usize)?;
    // nlist_64: n_strx u32, n_type u8, n_sect u8, n_desc u16, n_value u64.
    let mut symbols = Vec::new();
    for i in 0..nsyms as usize {
        let n = symoff as usize + i * 16;
        let (strx, kind, sect, value) = (
            u32_at(n)? as usize,
            at(n + 4, 1)?[0],
            at(n + 5, 1)?[0],
            u64_at(n + 8)?,
        );
        // N_SECT: defined in section `sect`; N_STAB entries are debug notes.
        if kind & 0xe0 == 0 && kind & 0x0e == 0x0e {
            let sym = strings
                .get(strx..)
                .and_then(|s| s.split(|b| *b == 0).next())
                .unwrap_or_default();
            symbols.push((sym, sect, value));
        }
    }
    let &(_, sect, value) = symbols
        .iter()
        .find(|(sym, _, _)| *sym == pin.symbol.as_bytes())
        .ok_or_else(|| format!("{name}: no {} symbol", pin.symbol))?;
    let &(addr, size, offset) = (sect as usize)
        .checked_sub(1)
        .and_then(|i| sections.get(i))
        .ok_or_else(|| format!("{name}: {} is in no section", pin.symbol))?;
    let next = symbols
        .iter()
        .filter(|(_, s, v)| *s == sect && *v > value)
        .map(|(_, _, v)| *v)
        .min()
        .unwrap_or(addr + size);
    if value < addr || next > addr + size {
        return Err(format!("{name}: {} lies outside its section", pin.symbol));
    }
    let start = (offset + (value - addr)) as usize;
    let bundle = at(start, (next - value) as usize)?;
    let image = match bundle.split_last() {
        Some((0, image)) => image,
        _ => {
            return Err(format!(
                "{name}: {} does not end with the literal's NUL",
                pin.symbol
            ));
        }
    };
    if image.len() != pin.len {
        return Err(format!(
            "{name}: kernel image is {} bytes, expected {}",
            image.len(),
            pin.len
        ));
    }
    if image.get(0x38..0x3c) != Some(b"ARM\x64") {
        return Err(format!("{name}: kernel image is not an aarch64 Image"));
    }
    let actual: String = Sha256::digest(image)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if !actual.eq_ignore_ascii_case(pin.sha256) {
        return Err(format!(
            "{name}: kernel image sha256 {actual}, expected {}",
            pin.sha256
        ));
    }
    Ok(image)
}
