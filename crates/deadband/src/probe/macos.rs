//! The macOS reader. It is the only module with unsafe code.
//!
//! The invariant: each unsafe call writes only into a buffer that this
//! module owns, and passes that buffer's exact length or a pointer to one
//! value of the type the call fills, so the kernel or libc never writes past
//! its end. Every name passed to `sysctlbyname` is a NUL-terminated `CStr`,
//! and no call passes a new value to the kernel. `confstr` is first asked
//! for the length with a null buffer of length 0, then fills a buffer of
//! exactly that length. `getpeereid` receives a socket's descriptor and
//! pointers to one `uid_t` and one `gid_t` that this module owns, and it
//! only reads. `sigaction` receives a null new action, so it changes no
//! signal's disposition, and a pointer to one `sigaction` that this module
//! owns, which it fills with the current disposition.

use std::ffi::CStr;
use std::io;
#[cfg(feature = "cli")]
use std::mem::MaybeUninit;

use super::sysctl::{
    PRESSURE_BYTES, PRESSURE_SYSCTL, SWAP_SYSCTL, SWAP_USAGE_BYTES, parse_pressure, parse_swap,
};
use super::{Sample, Unreadable};

// The parser reads `vm.swapusage` at the length of macOS's `xsw_usage`.
const _: () = assert!(size_of::<libc::xsw_usage>() == SWAP_USAGE_BYTES);
const _: () = assert!(size_of::<libc::c_int>() == PRESSURE_BYTES);

/// Takes one sample of the machine.
pub(super) fn sample() -> Result<Sample, Unreadable> {
    let swap = parse_swap(&sysctl(SWAP_SYSCTL, SWAP_USAGE_BYTES)?)?;
    Ok(Sample {
        load_1m: load_1m()?,
        memory_pressure: parse_pressure(&sysctl(PRESSURE_SYSCTL, PRESSURE_BYTES)?)?,
        swap_used_bytes: swap.used_bytes,
        swap_total_bytes: swap.total_bytes,
    })
}

/// Returns the per-user temporary directory that `getconf
/// DARWIN_USER_TEMP_DIR` prints, or `None` when `confstr` has no value.
pub(super) fn user_temp_dir() -> Option<std::path::PathBuf> {
    use std::os::unix::ffi::OsStringExt;

    // SAFETY: a null buffer of length 0 makes confstr write nothing and
    // return the length it needs, including the NUL.
    let length = unsafe { libc::confstr(libc::_CS_DARWIN_USER_TEMP_DIR, std::ptr::null_mut(), 0) };
    if length == 0 {
        return None;
    }
    let mut buffer = vec![0_u8; length];
    // SAFETY: `buffer` is writable for `length` bytes, the exact length that
    // is passed, so confstr writes no further.
    let written = unsafe {
        libc::confstr(
            libc::_CS_DARWIN_USER_TEMP_DIR,
            buffer.as_mut_ptr().cast::<libc::c_char>(),
            length,
        )
    };
    if written == 0 {
        return None;
    }
    buffer.truncate(written.min(length).saturating_sub(1));
    Some(std::path::PathBuf::from(std::ffi::OsString::from_vec(
        buffer,
    )))
}

/// Returns the effective uid of the process on the other end of `stream`,
/// which `getpeereid` reads from the kernel.
pub(super) fn peer_uid(stream: &std::os::unix::net::UnixStream) -> io::Result<u32> {
    use std::os::fd::AsRawFd as _;

    let mut uid: libc::uid_t = 0;
    let mut gid: libc::gid_t = 0;
    // SAFETY: `uid` and `gid` are one `uid_t` and one `gid_t`, which is what
    // getpeereid fills, and the descriptor stays open for the call because
    // `stream` is borrowed.
    let status = unsafe { libc::getpeereid(stream.as_raw_fd(), &raw mut uid, &raw mut gid) };
    if status == 0 {
        Ok(uid)
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Returns whether this process has `signal` set to ignored, or `None` when
/// `sigaction` refuses the query, as it does for a number that names no
/// signal.
#[cfg(feature = "cli")]
pub(super) fn signal_ignored(signal: libc::c_int) -> Option<bool> {
    let mut current = MaybeUninit::<libc::sigaction>::zeroed();
    // SAFETY: the new action is null, so sigaction changes nothing and only
    // reads. `current` is writable for one `sigaction`, the only value that
    // sigaction writes.
    let status = unsafe { libc::sigaction(signal, std::ptr::null(), current.as_mut_ptr()) };
    if status != 0 {
        return None;
    }
    // SAFETY: sigaction returned 0, so it filled `current`, and a
    // `sigaction` of zeroes was already a valid value of the plain C struct.
    let current = unsafe { current.assume_init() };
    Some(current.sa_sigaction == libc::SIG_IGN)
}

/// Returns the 1-minute load average.
fn load_1m() -> Result<f64, Unreadable> {
    let mut averages = [0.0_f64; 1];
    // SAFETY: `averages` holds one f64, and getloadavg writes at most the
    // one value that `nelem` asks for.
    let written = unsafe { libc::getloadavg(averages.as_mut_ptr(), 1) };
    match (written, averages.first()) {
        (1, Some(load)) => Ok(*load),
        _ => Err(Unreadable::Load),
    }
}

/// Returns the value of the sysctl `name`, which is at most `len` bytes.
fn sysctl(name: &'static CStr, len: usize) -> Result<Vec<u8>, Unreadable> {
    let mut value = vec![0_u8; len];
    let mut written = value.len();
    // SAFETY: `name` is NUL-terminated. `value` is writable for `written`
    // bytes, and sysctlbyname writes at most that many and stores the count
    // it wrote back in `written`. The new value is null with length 0, so
    // the call changes nothing in the kernel.
    let status = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            value.as_mut_ptr().cast(),
            &raw mut written,
            std::ptr::null_mut(),
            0,
        )
    };
    if status != 0 {
        return Err(Unreadable::Sysctl {
            name,
            error: std::io::Error::last_os_error(),
        });
    }
    value.truncate(written);
    Ok(value)
}
