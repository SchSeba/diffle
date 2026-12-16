//! Metadata checks needed before replacing a worktree file.
use super::ApiError;
use axum::http::StatusCode;

#[cfg(target_os = "linux")]
use std::os::{fd::AsRawFd, unix::fs::MetadataExt};

#[cfg(target_os = "linux")]
pub async fn check(file: &tokio::fs::File) -> Result<std::fs::Metadata, ApiError> {
    let meta = file.metadata().await.map_err(error)?;
    if !meta.is_file() || meta.nlink() != 1 {
        return Err(ApiError::bad_request("Only regular files with one hard link can be edited"));
    }
    Ok(meta)
}

type Attributes = Vec<(Vec<u8>, Vec<u8>)>;

// Linux exposes POSIX ACLs and security labels through the same attribute API.
#[cfg(target_os = "linux")]
pub fn attributes(file: &tokio::fs::File) -> Result<Attributes, ApiError> {
    let fd = file.as_raw_fd();
    let size = unsafe { libc::flistxattr(fd, std::ptr::null_mut(), 0) };
    if size < 0 {
        return Err(error(std::io::Error::last_os_error()));
    }
    let mut names = vec![0u8; size as usize];
    let read = unsafe { libc::flistxattr(fd, names.as_mut_ptr().cast(), names.len()) };
    if read < 0 {
        return Err(error(std::io::Error::last_os_error()));
    }
    if read as usize > names.len() {
        return Err(ApiError::bad_request("Extended attributes changed while reading"));
    }
    names.truncate(read as usize);
    let mut attrs = Vec::new();
    for name in names.split(|b| *b == 0).filter(|name| !name.is_empty()) {
        let name_c =
            std::ffi::CString::new(name).map_err(|_| ApiError::bad_request("Invalid extended attribute name"))?;
        let size = unsafe { libc::fgetxattr(fd, name_c.as_ptr(), std::ptr::null_mut(), 0) };
        if size < 0 {
            return Err(error(std::io::Error::last_os_error()));
        }
        let mut value = vec![0u8; size as usize];
        let read = unsafe { libc::fgetxattr(fd, name_c.as_ptr(), value.as_mut_ptr().cast(), value.len()) };
        if read < 0 {
            return Err(error(std::io::Error::last_os_error()));
        }
        if read as usize > value.len() {
            return Err(ApiError::bad_request("Extended attributes changed while reading"));
        }
        value.truncate(read as usize);
        attrs.push((name.to_vec(), value));
    }
    attrs.sort();
    Ok(attrs)
}

#[cfg(not(target_os = "linux"))]
pub fn attributes(_file: &tokio::fs::File) -> Result<Attributes, ApiError> {
    Err(ApiError::bad_request("Editing is unavailable on this platform because file metadata cannot be preserved"))
}

#[cfg(not(target_os = "linux"))]
pub async fn check(_file: &tokio::fs::File) -> Result<std::fs::Metadata, ApiError> {
    Err(ApiError::bad_request("Editing is unavailable on this platform because file metadata cannot be preserved"))
}

#[cfg(target_os = "linux")]
pub fn same(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    (a.dev(), a.ino(), a.mode(), a.uid(), a.gid(), a.nlink(), a.mtime(), a.mtime_nsec(), a.ctime(), a.ctime_nsec())
        == (
            b.dev(),
            b.ino(),
            b.mode(),
            b.uid(),
            b.gid(),
            b.nlink(),
            b.mtime(),
            b.mtime_nsec(),
            b.ctime(),
            b.ctime_nsec(),
        )
}

#[cfg(not(target_os = "linux"))]
pub fn same(_a: &std::fs::Metadata, _b: &std::fs::Metadata) -> bool {
    false
}

#[cfg(target_os = "linux")]
pub fn preserves_owner(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    a.uid() == b.uid() && a.gid() == b.gid()
}

#[cfg(not(target_os = "linux"))]
pub fn preserves_owner(_a: &std::fs::Metadata, _b: &std::fs::Metadata) -> bool {
    false
}

#[cfg(target_os = "linux")]
pub fn preserves_permissions(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    a.mode() & 0o7777 == b.mode() & 0o7777
}

#[cfg(not(target_os = "linux"))]
pub fn preserves_permissions(_a: &std::fs::Metadata, _b: &std::fs::Metadata) -> bool {
    false
}

#[cfg(target_os = "linux")]
pub fn identity(meta: &std::fs::Metadata) -> String {
    format!("{}:{}:{}:{}", meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec())
}

#[cfg(not(target_os = "linux"))]
pub fn identity(_meta: &std::fs::Metadata) -> String {
    String::new()
}

pub fn error(e: std::io::Error) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, e.to_string())
}
