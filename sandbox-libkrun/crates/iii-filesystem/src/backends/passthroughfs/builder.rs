//! Builder API for constructing a PassthroughFs instance.
//!
//! ```ignore
//! PassthroughFs::builder()
//!     .root_dir("./rootfs")
//!     .entry_timeout(Duration::from_secs(5))
//!     .build()?
//! ```

use std::{fs::File, io, os::fd::FromRawFd, path::PathBuf, time::Duration};

use super::{CachePolicy, PassthroughFs};
use crate::backends::shared::{no_symlinks, platform};

//--------------------------------------------------------------------------------------------------
// Types
//--------------------------------------------------------------------------------------------------

/// Builder for constructing a [`PassthroughFs`] instance.
pub struct PassthroughFsBuilder {
    root_dir: Option<PathBuf>,
    entry_timeout: Duration,
    attr_timeout: Duration,
    cache_policy: CachePolicy,
    writeback: bool,
    read_only: bool,
    refuse_root_symlinks: bool,
    virtual_init: bool,
}

//--------------------------------------------------------------------------------------------------
// Methods
//--------------------------------------------------------------------------------------------------

impl PassthroughFsBuilder {
    /// Create a new builder with default settings.
    pub(crate) fn new() -> Self {
        Self {
            root_dir: None,
            entry_timeout: Duration::from_secs(5),
            attr_timeout: Duration::from_secs(5),
            cache_policy: CachePolicy::Auto,
            writeback: false,
            read_only: false,
            refuse_root_symlinks: false,
            virtual_init: true,
        }
    }

    /// Set the host directory to expose.
    pub fn root_dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.root_dir = Some(path.into());
        self
    }

    /// Set the FUSE entry cache timeout.
    pub fn entry_timeout(mut self, timeout: Duration) -> Self {
        self.entry_timeout = timeout;
        self
    }

    /// Set the FUSE attribute cache timeout.
    pub fn attr_timeout(mut self, timeout: Duration) -> Self {
        self.attr_timeout = timeout;
        self
    }

    /// Set the cache policy.
    pub fn cache_policy(mut self, policy: CachePolicy) -> Self {
        self.cache_policy = policy;
        self
    }

    /// Enable or disable writeback caching.
    pub fn writeback(mut self, enabled: bool) -> Self {
        self.writeback = enabled;
        self
    }

    /// Serve the share read-only: mutating requests fail with `EROFS`.
    ///
    /// The sandbox daemon boots every sandbox on a per-sandbox trampoline
    /// served this way (`__vm-boot --rootfs-readonly`), so no guest write
    /// can reach a host directory through `/dev/root`.
    pub fn read_only(mut self, enabled: bool) -> Self {
        self.read_only = enabled;
        self
    }

    /// Open `root_dir` only if no part of it is a symlink: `openat2` with
    /// `RESOLVE_NO_SYMLINKS` on Linux, else a walk from `/` with `O_NOFOLLOW`
    /// at each part. For a root checked as canonical earlier, so a symlink
    /// swapped in since, in the last part or a parent, cannot lead the share
    /// elsewhere. `root_dir` must then be absolute, with no `..`.
    pub fn refuse_root_symlinks(mut self, enabled: bool) -> Self {
        self.refuse_root_symlinks = enabled;
        self
    }

    /// Serve the virtual init.krun at the root when init is embedded
    /// (default): its LOOKUP, both listings, and its name kept from create,
    /// mkdir, link, rename and unlink. Off for a share that is not the
    /// guest's root: a real `init.krun` there is a plain file, as in a build
    /// without an embedded init.
    pub fn virtual_init(mut self, enabled: bool) -> Self {
        self.virtual_init = enabled;
        self
    }

    /// Build the PassthroughFs instance.
    pub fn build(self) -> io::Result<PassthroughFs> {
        let root_dir = self
            .root_dir
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "root_dir not set"))?;

        // Open the root directory.
        let root_path =
            std::ffi::CString::new(root_dir.to_str().ok_or_else(platform::einval)?.as_bytes())
                .map_err(|_| platform::einval())?;

        let root_fd = if self.refuse_root_symlinks {
            no_symlinks::open_dir_no_symlinks(&root_dir)?
        } else {
            let root_fd_raw = unsafe {
                libc::open(
                    root_path.as_ptr(),
                    libc::O_RDONLY | libc::O_CLOEXEC | libc::O_DIRECTORY,
                )
            };
            if root_fd_raw < 0 {
                return Err(platform::linux_error(io::Error::last_os_error()));
            }
            unsafe { File::from_raw_fd(root_fd_raw) }
        };

        let cfg = super::PassthroughConfig {
            root_dir,
            entry_timeout: self.entry_timeout,
            attr_timeout: self.attr_timeout,
            cache_policy: self.cache_policy,
            writeback: self.writeback,
            read_only: self.read_only,
        };

        PassthroughFs::with_root(cfg, root_fd, self.virtual_init)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_without_root_dir_returns_error() {
        let result = PassthroughFsBuilder::new().build();
        assert!(result.is_err());
        let err = result.err().unwrap();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert!(err.to_string().contains("root_dir not set"));
    }

    #[test]
    fn build_with_nonexistent_root_dir_returns_error() {
        let result = PassthroughFsBuilder::new()
            .root_dir("/nonexistent_path_that_should_not_exist_12345")
            .build();
        assert!(result.is_err());
    }

    #[test]
    fn build_with_valid_root_dir_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let result = PassthroughFsBuilder::new().root_dir(dir.path()).build();
        assert!(result.is_ok());
    }

    #[test]
    fn builder_default_timeouts() {
        let builder = PassthroughFsBuilder::new();
        assert_eq!(builder.entry_timeout, Duration::from_secs(5));
        assert_eq!(builder.attr_timeout, Duration::from_secs(5));
    }

    #[test]
    fn builder_custom_timeouts() {
        let builder = PassthroughFsBuilder::new()
            .entry_timeout(Duration::from_secs(10))
            .attr_timeout(Duration::from_secs(20));
        assert_eq!(builder.entry_timeout, Duration::from_secs(10));
        assert_eq!(builder.attr_timeout, Duration::from_secs(20));
    }

    #[test]
    fn builder_cache_policy() {
        let builder = PassthroughFsBuilder::new().cache_policy(CachePolicy::Always);
        assert_eq!(builder.cache_policy, CachePolicy::Always);
    }

    #[test]
    fn builder_writeback() {
        let builder = PassthroughFsBuilder::new().writeback(true);
        assert!(builder.writeback);
    }

    #[test]
    fn builder_default_cache_policy_is_auto() {
        let builder = PassthroughFsBuilder::new();
        assert_eq!(builder.cache_policy, CachePolicy::Auto);
    }

    #[test]
    fn builder_default_writeback_is_false() {
        let builder = PassthroughFsBuilder::new();
        assert!(!builder.writeback);
    }
}
