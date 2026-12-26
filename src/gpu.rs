//! How much the graphics chip works for each program. Training a model there makes more heat
//! than all cores together, and the slower cores change nothing about it.
//! Loaded only when the Mac is warm, as every other command would start slower with it.
use libc::{c_char, c_int, c_void};
use std::{collections::HashMap, mem, ptr, sync::OnceLock};

type Ref = *const c_void;
const UTF8: u32 = 0x0800_0100;
const I64: isize = 4;

struct Kit {
    matching: unsafe extern "C" fn(*const c_char) -> Ref,
    services: unsafe extern "C" fn(u32, Ref, *mut u32) -> c_int,
    next: unsafe extern "C" fn(u32) -> u32,
    children: unsafe extern "C" fn(u32, *const c_char, *mut u32) -> c_int,
    property: unsafe extern "C" fn(u32, Ref, Ref, u32) -> Ref,
    drop_object: unsafe extern "C" fn(u32) -> c_int,
    release: unsafe extern "C" fn(Ref),
    text: unsafe extern "C" fn(Ref, *const c_char, u32) -> Ref,
    read_text: unsafe extern "C" fn(Ref, *mut c_char, isize, u32) -> u8,
    count: unsafe extern "C" fn(Ref) -> isize,
    at: unsafe extern "C" fn(Ref, isize) -> Ref,
    value: unsafe extern "C" fn(Ref, Ref) -> Ref,
    number: unsafe extern "C" fn(Ref, isize, *mut c_void) -> u8,
}

fn kit() -> Option<&'static Kit> {
    static KIT: OnceLock<Option<Kit>> = OnceLock::new();
    KIT.get_or_init(|| unsafe {
        let io = libc::dlopen(c"/System/Library/Frameworks/IOKit.framework/IOKit".as_ptr(), libc::RTLD_LAZY);
        let cf = libc::dlopen(c"/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation".as_ptr(), libc::RTLD_LAZY);
        if io.is_null() || cf.is_null() {
            return None;
        }
        macro_rules! find {
            ($lib:expr, $name:literal) => {{
                let f = libc::dlsym($lib, $name.as_ptr());
                if f.is_null() {
                    return None;
                }
                mem::transmute_copy(&f)
            }};
        }
        Some(Kit {
            matching: find!(io, c"IOServiceMatching"),
            services: find!(io, c"IOServiceGetMatchingServices"),
            next: find!(io, c"IOIteratorNext"),
            children: find!(io, c"IORegistryEntryGetChildIterator"),
            property: find!(io, c"IORegistryEntryCreateCFProperty"),
            drop_object: find!(io, c"IOObjectRelease"),
            release: find!(cf, c"CFRelease"),
            text: find!(cf, c"CFStringCreateWithCString"),
            read_text: find!(cf, c"CFStringGetCString"),
            count: find!(cf, c"CFArrayGetCount"),
            at: find!(cf, c"CFArrayGetValueAtIndex"),
            value: find!(cf, c"CFDictionaryGetValue"),
            number: find!(cf, c"CFNumberGetValue"),
        })
    })
    .as_ref()
}

impl Kit {
    /// Reads one property, if it is there, and gives it back.
    unsafe fn with<T>(&self, entry: u32, key: &std::ffi::CStr, read: impl FnOnce(Ref) -> T) -> Option<T> {
        let key = (self.text)(ptr::null(), key.as_ptr(), UTF8);
        let value = (self.property)(entry, key, ptr::null(), 0);
        (self.release)(key);
        if value.is_null() {
            return None;
        }
        let out = read(value);
        (self.release)(value);
        Some(out)
    }
}

/// `pid 405, WindowServer`
fn pid(creator: &str) -> Option<i32> {
    creator.strip_prefix("pid ")?.split(',').next()?.parse().ok()
}

/// Nanoseconds that the graphics chip has worked for each process. Empty if macOS does not say.
pub fn times() -> HashMap<i32, u64> {
    let mut out = HashMap::new();
    let Some(k) = kit() else { return out };
    unsafe {
        let used = (k.text)(ptr::null(), c"accumulatedGPUTime".as_ptr(), UTF8);
        let mut chips = 0;
        if (k.services)(0, (k.matching)(c"IOAccelerator".as_ptr()), &mut chips) == 0 {
            let each = |list: u32| std::iter::from_fn(move || Some((k.next)(list)).filter(|n| *n != 0));
            for chip in each(chips) {
                let mut users = 0;
                if (k.children)(chip, c"IOService".as_ptr(), &mut users) == 0 {
                    for user in each(users) {
                        let who = k.with(user, c"IOUserClientCreator", |v| {
                            let mut buf = [0 as c_char; 128];
                            let ok = (k.read_text)(v, buf.as_mut_ptr(), buf.len() as isize, UTF8) != 0;
                            ok.then(|| std::ffi::CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned())
                        });
                        if let Some(pid) = who.flatten().and_then(|w| pid(&w)) {
                            let time = k.with(user, c"AppUsage", |list| {
                                let one = |i| {
                                    let (n, mut time) = ((k.value)((k.at)(list, i), used), 0i64);
                                    let ok = !n.is_null() && (k.number)(n, I64, (&mut time as *mut i64).cast()) != 0;
                                    if ok {
                                        time.max(0) as u64
                                    } else {
                                        0
                                    }
                                };
                                (0..(k.count)(list)).map(one).sum::<u64>()
                            });
                            *out.entry(pid).or_default() += time.unwrap_or(0);
                        }
                        (k.drop_object)(user);
                    }
                    (k.drop_object)(users);
                }
                (k.drop_object)(chip);
            }
            (k.drop_object)(chips);
        }
        (k.release)(used);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_without_trouble() {
        assert_eq!((pid("pid 405, WindowServer"), pid("nobody")), (Some(405), None));
        // A Mac in the cloud may have no graphics chip at all.
        let (a, b) = (times(), times());
        assert!(a.iter().all(|(pid, t)| b.get(pid).is_none_or(|later| later >= t)));
    }
}
