//! The few CoreFoundation and IOKit calls the macOS readers make, with
//! owners that release what they hold: [`Cf`] for a CoreFoundation object,
//! [`Io`] for an IOKit one. Keys are made once ([`Key`]); a sample reads one
//! property dictionary per device and the numbers in it.

#![allow(non_upper_case_globals, non_camel_case_types)]

use std::ffi::{CStr, c_char, c_void};

type CFTypeRef = *const c_void;
type CFStringRef = CFTypeRef;
type CFDictionaryRef = CFTypeRef;
type CFAllocatorRef = CFTypeRef;
type CFIndex = isize;
type CFTypeID = usize;
type CFStringEncoding = u32;
type Boolean = u8;
type mach_port_t = u32;
pub type io_object_t = u32;
type kern_return_t = i32;

const kCFStringEncodingUTF8: CFStringEncoding = 0x0800_0100;
const kCFNumberSInt64Type: CFIndex = 4;
const kCFNumberFloat64Type: CFIndex = 6;
const kIOMainPortDefault: mach_port_t = 0;
const kIORegistryIterateRecursively: u32 = 1;
const kIORegistryIterateParents: u32 = 2;
const kIOServicePlane: &CStr = c"IOService";

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: CFTypeRef);
    fn CFGetTypeID(cf: CFTypeRef) -> CFTypeID;
    fn CFDictionaryGetTypeID() -> CFTypeID;
    fn CFNumberGetTypeID() -> CFTypeID;
    fn CFStringGetTypeID() -> CFTypeID;
    fn CFDataGetTypeID() -> CFTypeID;
    fn CFBooleanGetTypeID() -> CFTypeID;
    fn CFBooleanGetValue(boolean: CFTypeRef) -> Boolean;
    fn CFDictionaryGetValue(dict: CFDictionaryRef, key: CFTypeRef) -> CFTypeRef;
    fn CFNumberGetValue(number: CFTypeRef, kind: CFIndex, out: *mut c_void) -> Boolean;
    fn CFStringCreateWithBytes(
        alloc: CFAllocatorRef,
        bytes: *const u8,
        len: CFIndex,
        encoding: CFStringEncoding,
        external: Boolean,
    ) -> CFStringRef;
    fn CFStringGetCString(
        s: CFStringRef,
        buf: *mut c_char,
        size: CFIndex,
        encoding: CFStringEncoding,
    ) -> Boolean;
    fn CFDataGetLength(data: CFTypeRef) -> CFIndex;
    fn CFDataGetBytePtr(data: CFTypeRef) -> *const u8;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> CFDictionaryRef;
    fn IOServiceGetMatchingServices(
        main: mach_port_t,
        matching: CFDictionaryRef,
        iterator: *mut io_object_t,
    ) -> kern_return_t;
    fn IOIteratorNext(iterator: io_object_t) -> io_object_t;
    fn IOObjectRelease(object: io_object_t) -> kern_return_t;
    fn IOObjectGetClass(object: io_object_t, name: *mut c_char) -> kern_return_t;
    fn IORegistryEntryGetParentEntry(
        entry: io_object_t,
        plane: *const c_char,
        parent: *mut io_object_t,
    ) -> kern_return_t;
    fn IORegistryEntryCreateCFProperty(
        entry: io_object_t,
        key: CFStringRef,
        alloc: CFAllocatorRef,
        options: u32,
    ) -> CFTypeRef;
    fn IORegistryEntrySearchCFProperty(
        entry: io_object_t,
        plane: *const c_char,
        key: CFStringRef,
        alloc: CFAllocatorRef,
        options: u32,
    ) -> CFTypeRef;
}

/// An owned CoreFoundation object, released on drop.
pub struct Cf(CFTypeRef);

// SAFETY: the objects held here (strings, numbers, dictionaries read from
// the registry) are immutable, and CoreFoundation's retain and release are
// thread-safe.
unsafe impl Send for Cf {}

impl Drop for Cf {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a non-null object this owner holds one
        // reference to.
        unsafe { CFRelease(self.0) }
    }
}

impl Cf {
    fn owned(ptr: CFTypeRef) -> Option<Self> {
        // Not `then_some`: it would build (and so release) the null owner.
        (!ptr.is_null()).then(|| Self(ptr))
    }

    /// A value of this dictionary (borrowed, so not released).
    pub fn get(&self, key: &Key) -> Option<Value<'_>> {
        // SAFETY: `self.0` is a live object; asking its type is always valid
        // and the lookup runs only on a dictionary.
        unsafe {
            if CFGetTypeID(self.0) != CFDictionaryGetTypeID() {
                return None;
            }
            let v = CFDictionaryGetValue(self.0, key.0.0);
            (!v.is_null()).then_some(Value(v, std::marker::PhantomData))
        }
    }

    pub fn value(&self) -> Value<'_> {
        Value(self.0, std::marker::PhantomData)
    }
}

/// A value borrowed from a [`Cf`].
#[derive(Clone, Copy)]
pub struct Value<'a>(CFTypeRef, std::marker::PhantomData<&'a Cf>);

impl<'a> Value<'a> {
    /// The number, as an integer (fractions dropped).
    pub fn i64(self) -> Option<i64> {
        // SAFETY: `self.0` is live while its owner is; the number is read
        // only after its type is checked.
        unsafe {
            if CFGetTypeID(self.0) != CFNumberGetTypeID() {
                return None;
            }
            let mut out = 0i64;
            if CFNumberGetValue(self.0, kCFNumberSInt64Type, (&raw mut out).cast()) != 0 {
                return Some(out);
            }
            let mut f = 0f64;
            (CFNumberGetValue(self.0, kCFNumberFloat64Type, (&raw mut f).cast()) != 0)
                .then_some(f as i64)
        }
    }

    pub fn u64(self) -> Option<u64> {
        self.i64().and_then(|v| u64::try_from(v).ok())
    }

    pub fn bool(self) -> Option<bool> {
        // SAFETY: as `i64`: the value is read only after its type is checked.
        unsafe {
            (CFGetTypeID(self.0) == CFBooleanGetTypeID()).then(|| CFBooleanGetValue(self.0) != 0)
        }
    }

    /// A string, or the text of a data blob (the registry keeps some names
    /// as NUL-terminated data).
    pub fn string(self) -> Option<String> {
        // SAFETY: `self.0` is live while its owner is; each accessor runs
        // only on its own type, and the buffer is as long as said.
        unsafe {
            let kind = CFGetTypeID(self.0);
            if kind == CFStringGetTypeID() {
                let mut buf = [0 as c_char; 256];
                if CFStringGetCString(self.0, buf.as_mut_ptr(), 256, kCFStringEncodingUTF8) == 0 {
                    return None;
                }
                return Some(CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned());
            }
            if kind == CFDataGetTypeID() {
                let len = CFDataGetLength(self.0).max(0) as usize;
                let bytes = std::slice::from_raw_parts(CFDataGetBytePtr(self.0), len);
                let text = bytes.split(|&b| b == 0).next().unwrap_or_default();
                return std::str::from_utf8(text).ok().map(str::to_string);
            }
            None
        }
    }
}

/// A key: a CoreFoundation string made once.
pub struct Key(Cf);

impl Key {
    pub fn new(text: &str) -> Self {
        // SAFETY: the bytes are valid UTF-8 of the given length and copied.
        let s = unsafe {
            CFStringCreateWithBytes(
                std::ptr::null(),
                text.as_ptr(),
                text.len() as CFIndex,
                kCFStringEncodingUTF8,
                0,
            )
        };
        Self(Cf::owned(s).expect("CFStringCreateWithBytes"))
    }
}

/// An owned IOKit object, released on drop.
pub struct Io(io_object_t);

impl Drop for Io {
    fn drop(&mut self) {
        // SAFETY: `self.0` is an object this owner holds a reference to.
        unsafe { IOObjectRelease(self.0) };
    }
}

impl Io {
    /// The raw object, for the calls this module does not wrap.
    pub fn raw(&self) -> io_object_t {
        self.0
    }

    /// The services of an IOKit class, in registry order.
    pub fn services(class: &CStr) -> Vec<Io> {
        let mut found = Vec::new();
        // SAFETY: `IOServiceMatching` returns a dictionary that
        // `IOServiceGetMatchingServices` consumes; the iterator is released
        // after use, and each object it yields is owned by an `Io`.
        unsafe {
            let matching = IOServiceMatching(class.as_ptr());
            if matching.is_null() {
                return found;
            }
            let mut iterator: io_object_t = 0;
            if IOServiceGetMatchingServices(kIOMainPortDefault, matching, &mut iterator) != 0 {
                return found;
            }
            let iterator = Io(iterator);
            loop {
                let next = IOIteratorNext(iterator.0);
                if next == 0 {
                    break;
                }
                found.push(Io(next));
            }
        }
        found
    }

    /// A property of this entry, read now.
    pub fn property(&self, key: &Key) -> Option<Cf> {
        // SAFETY: `self.0` is a live entry and `key` a live string; the
        // result is a new reference, owned by the `Cf`.
        Cf::owned(unsafe { IORegistryEntryCreateCFProperty(self.0, key.0.0, std::ptr::null(), 0) })
    }

    /// This entry's class (`IOSkywalkLegacyEthernetInterface`).
    pub fn class(&self) -> String {
        let mut name = [0 as c_char; 128];
        // SAFETY: `io_name_t` is 128 bytes; the kernel NUL-terminates it.
        if unsafe { IOObjectGetClass(self.0, name.as_mut_ptr()) } != 0 {
            return String::new();
        }
        // SAFETY: NUL-terminated just above.
        unsafe { CStr::from_ptr(name.as_ptr()) }
            .to_string_lossy()
            .into_owned()
    }

    /// Its provider in the service plane.
    pub fn parent(&self) -> Option<Io> {
        let mut parent: io_object_t = 0;
        // SAFETY: `self.0` is a live entry; the parent returned is a new
        // reference, owned by the `Io`.
        let rc =
            unsafe { IORegistryEntryGetParentEntry(self.0, kIOServicePlane.as_ptr(), &mut parent) };
        (rc == 0 && parent != 0).then(|| Io(parent))
    }

    /// A property of this entry or the first of its children (`parents`:
    /// of its parents) that has it.
    pub fn search(&self, key: &Key, parents: bool) -> Option<Cf> {
        let options = kIORegistryIterateRecursively
            | if parents {
                kIORegistryIterateParents
            } else {
                0
            };
        // SAFETY: as `property`; the plane is a NUL-terminated name.
        Cf::owned(unsafe {
            IORegistryEntrySearchCFProperty(
                self.0,
                kIOServicePlane.as_ptr(),
                key.0.0,
                std::ptr::null(),
                options,
            )
        })
    }
}
