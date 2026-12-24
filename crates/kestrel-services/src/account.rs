//! The account this process runs as, from the password database (`getpwuid_r`), never the
//! environment: a process started without `USER` (a unit, a test compositor's `env -i`) is still
//! someone. One reader for the lock's name, polkit's answers and the drives' wallpaper libraries
//! (`/run/media/<name>`), which each read it their own way before (2026-12-24: the picker's Live
//! list said "USER is not set" and listed nothing, the Videos folder included).

use std::ffi::{CStr, c_char};

/// The login name of `uid`, and the full name its account gives (GECOS' first field).
pub fn of(uid: u32) -> Option<(String, Option<String>)> {
    // Safety: plain libc calls with a buffer we own and size; the strings are read before it goes.
    unsafe {
        let mut buf = vec![0 as c_char; 4096];
        let mut pw: libc::passwd = std::mem::zeroed();
        let mut out: *mut libc::passwd = std::ptr::null_mut();
        let rc = libc::getpwuid_r(uid, &mut pw, buf.as_mut_ptr(), buf.len(), &mut out);
        if rc != 0 || out.is_null() || pw.pw_name.is_null() {
            return None;
        }
        let name = CStr::from_ptr(pw.pw_name).to_string_lossy().into_owned();
        let full = (!pw.pw_gecos.is_null())
            .then(|| CStr::from_ptr(pw.pw_gecos).to_string_lossy().into_owned())
            .and_then(|g| {
                g.split(',')
                    .next()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
            });
        Some((name, full))
    }
}

/// The login name and full name of the user this process runs as.
pub fn current() -> Option<(String, Option<String>)> {
    // Safety: getuid cannot fail.
    of(unsafe { libc::getuid() })
}

#[cfg(test)]
mod tests {
    #[test]
    fn this_process_is_someone() {
        let (name, _) = super::current().expect("the running user is in the password database");
        assert!(!name.is_empty());
    }
}
