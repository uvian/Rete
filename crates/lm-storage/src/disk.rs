//! Cross-platform volume free-space probing and receive-side disk exhaustion guard.
//!
//! Enforces `docs/03-storage-and-schema.md` Section 2.4:
//! Before accepting any incoming file or folder, verify that
//! `available_bytes >= total_size + disk_free_reserve_mb * 1024 * 1024`.

use std::path::Path;

use crate::StorageError;

/// Default safety reserve kept free on the target volume (512 MiB).
pub const DEFAULT_DISK_FREE_RESERVE_MB: u64 = 512;

const BYTES_PER_MIB: u64 = 1024 * 1024;

/// Finds the nearest existing ancestor directory for `path` so volume free space can be queried
/// even before subdirectories are created.
fn nearest_existing_ancestor(path: &Path) -> Result<&Path, StorageError> {
    let mut cur = Some(path);
    while let Some(p) = cur {
        if p.exists() {
            return Ok(p);
        }
        cur = p.parent();
    }
    Err(StorageError::InvalidArgument(
        "cannot locate existing ancestor volume for path",
    ))
}

/// Queries available free space (in bytes) for the caller on the filesystem containing `path`.
#[cfg(windows)]
pub fn available_disk_bytes(path: &Path) -> Result<u64, StorageError> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            lp_directory_name: *const u16,
            lp_free_bytes_available_to_caller: *mut u64,
            lp_total_number_of_bytes: *mut u64,
            lp_total_number_of_free_bytes: *mut u64,
        ) -> i32;
    }

    let existing = nearest_existing_ancestor(path)?;
    let mut wide: Vec<u16> = existing.as_os_str().encode_wide().collect();
    wide.push(0);

    let mut free_available: u64 = 0;
    let mut total_bytes: u64 = 0;
    let mut total_free: u64 = 0;

    // SAFETY: `wide` is a valid NUL-terminated UTF-16 string and all output pointers are valid stack locals.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free_available,
            &mut total_bytes,
            &mut total_free,
        )
    };
    if ok == 0 {
        return Err(StorageError::Io(std::io::Error::last_os_error()));
    }
    Ok(free_available)
}

/// Queries available free space (in bytes) for the caller on the filesystem containing `path`.
#[cfg(unix)]
pub fn available_disk_bytes(path: &Path) -> Result<u64, StorageError> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let existing = nearest_existing_ancestor(path)?;
    let c_path = CString::new(existing.as_os_str().as_bytes())
        .map_err(|_| StorageError::InvalidArgument("path contains interior NUL byte"))?;

    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c_path` is a valid NUL-terminated C string and `stat` is a valid mutable struct.
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
    if rc != 0 {
        return Err(StorageError::Io(std::io::Error::last_os_error()));
    }
    let avail = u64::from(stat.f_bavail).saturating_mul(u64::from(stat.f_frsize));
    Ok(avail)
}

/// Pure arithmetic check comparing `available_bytes` against `total_size + reserve_mb`.
pub fn check_disk_space_against(
    target_path: &Path,
    available_bytes: u64,
    total_size: u64,
    reserve_mb: u64,
) -> Result<u64, StorageError> {
    let reserve_bytes = reserve_mb.saturating_mul(BYTES_PER_MIB);
    let required_bytes = total_size.saturating_add(reserve_bytes);
    if available_bytes < required_bytes {
        return Err(StorageError::InsufficientDiskSpace {
            path: target_path.to_path_buf(),
            available_bytes,
            required_bytes,
        });
    }
    Ok(available_bytes)
}

/// Verifies that the filesystem hosting `target_path` has at least
/// `total_size + reserve_mb * 1 MiB` bytes available.
pub fn check_disk_space_for_receive(
    target_path: &Path,
    total_size: u64,
    reserve_mb: u64,
) -> Result<u64, StorageError> {
    let available = available_disk_bytes(target_path)?;
    check_disk_space_against(target_path, available, total_size, reserve_mb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_guard_rejects_when_below_reserve() {
        let p = Path::new("D:\\LimesData");
        let err =
            check_disk_space_against(p, 500 * BYTES_PER_MIB, 10 * BYTES_PER_MIB, 512).unwrap_err();
        assert!(matches!(err, StorageError::InsufficientDiskSpace { .. }));

        let ok = check_disk_space_against(p, 600 * BYTES_PER_MIB, 50 * BYTES_PER_MIB, 512).unwrap();
        assert_eq!(ok, 600 * BYTES_PER_MIB);
    }
}
