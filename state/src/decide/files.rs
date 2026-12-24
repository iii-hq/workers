//! Which file each scope has, and how a save goes. `../store.rs` does what is said here, and
//! `../../proofs/Disk.lean` proves what always holds: no two scopes have the same file, a file is
//! never half a save, and what the disk does not have yet is owed to it.

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum File {
    /// The name of the scope, encoded: `<name>.bin`.
    Named,
    /// `<number>.scope`, with the name of the scope in it.
    Numbered(u64),
}

/// The files that scopes have. Each method is one or two of a `HashMap`.
pub trait Files<N: ?Sized> {
    fn of(&self, scope: &N) -> Option<File>;
    /// Its name is short enough for the name of a file.
    fn fits(&self, scope: &N) -> bool;
    /// Some scope has a file of this name, for a disk to which `a` and `A` are the same.
    fn is_named(&self, scope: &N) -> bool;
    /// A number that no scope has.
    fn free(&mut self) -> u64;
    fn add(&mut self, scope: &N, file: &File);
}

/// The file of `scope`: the one that it has, or one that no other scope has.
pub fn file_of<N: ?Sized, F: Files<N>>(taken: &mut F, scope: &N) -> File {
    if let Some(file) = taken.of(scope) {
        return file;
    }
    let file = if taken.fits(scope) && !taken.is_named(scope) {
        File::Named
    } else {
        File::Numbered(taken.free())
    };
    taken.add(scope, &file);
    file
}

/// The bytes of a name, the first one first.
pub trait Bytes {
    fn next(&mut self) -> Option<u8>;
}

/// The bytes that become a name.
pub trait Text {
    fn add(&mut self, byte: u8);
}

/// Letters, digits, `-`, `_` and `.` stand for themselves.
fn is_plain(byte: u8) -> bool {
    matches!(byte, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.')
}

fn digit(value: u8) -> u8 {
    if value < 10 {
        b'0' + value
    } else {
        b'A' + (value - 10)
    }
}

fn value(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    }
}

/// Any other byte is `%` and two digits.
pub fn encode<I: Bytes, O: Text>(mut name: I, mut out: O) -> O {
    while let Some(byte) = name.next() {
        if is_plain(byte) {
            out.add(byte);
        } else {
            out.add(b'%');
            out.add(digit(byte / 16));
            out.add(digit(byte % 16));
        }
    }
    out
}

/// `None`: no scope has this name.
pub fn decode<I: Bytes, O: Text>(mut name: I, mut out: O) -> Option<O> {
    while let Some(byte) = name.next() {
        if byte == b'%' {
            let (Some(high), Some(low)) = (name.next(), name.next()) else {
                return None;
            };
            let (Some(high), Some(low)) = (value(high), value(low)) else {
                return None;
            };
            out.add(high * 16 + low);
        } else {
            out.add(byte);
        }
    }
    Some(out)
}

/// What a save does. One save goes at a time, and the store changes meanwhile.
pub trait Disk<N: ?Sized, E, T> {
    /// The scope is not owed any more. `false`: it was not, or it waits for its next try.
    fn take_owed(&mut self, scope: &N) -> bool;
    fn owe(&mut self, scope: &N);
    /// What the scope holds now. `None`: it holds nothing.
    fn now(&mut self, scope: &N) -> Option<E>;
    /// Writes a file next to the last good one. `None`: it could not.
    fn write(&mut self, scope: &N, entries: E) -> Option<T>;
    /// Puts it in the place of the last good one, all at once. `false`: that one is still there.
    fn publish(&mut self, scope: &N, file: T) -> bool;
    /// Removes the file that was written.
    fn abandon(&mut self, file: T);
    /// Removes the last good file. `false`: it is still there.
    fn erase(&mut self, scope: &N) -> bool;
}

/// What the disk said of a file that was written.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Synced {
    /// It is on it.
    Yes,
    /// It could not.
    Failed,
    /// Nobody waited for that.
    Unknown,
}

/// The first half of a save: writes what the scope holds now. Gives the file that is to be synced
/// and handed to [`end`].
pub fn begin<N: ?Sized, E, T, D: Disk<N, E, T>>(disk: &mut D, scope: &N) -> Option<T> {
    if !disk.take_owed(scope) {
        return None;
    }
    // From here on a change makes the scope owed again, and what is read now has all the others.
    match disk.now(scope) {
        None => {
            if !disk.erase(scope) {
                disk.owe(scope);
            }
            None
        }
        Some(entries) => match disk.write(scope, entries) {
            Some(file) => Some(file),
            None => {
                disk.owe(scope);
                None
            }
        },
    }
}

/// The second half. `true`: the scope is in its place on the disk.
pub fn end<N: ?Sized, E, T, D: Disk<N, E, T>>(
    disk: &mut D,
    scope: &N,
    file: T,
    synced: Synced,
) -> bool {
    match synced {
        Synced::Failed => {
            disk.abandon(file);
            disk.owe(scope);
            false
        }
        Synced::Yes => {
            if disk.publish(scope, file) {
                true
            } else {
                disk.owe(scope);
                false
            }
        }
        // It is in its place, but still owed to whoever asks for it to survive a power cut.
        Synced::Unknown => {
            let there = disk.publish(scope, file);
            disk.owe(scope);
            there
        }
    }
}
