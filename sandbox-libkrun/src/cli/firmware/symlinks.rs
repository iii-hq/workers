//! Soname symlink creation for libkrunfw.

use std::path::Path;

use super::constants::{LIBKRUNFW_ABI, LIBKRUNFW_VERSION};

/// Create soname symlinks for libkrunfw in the given directory. Each link is
/// made under a temporary name (`.<name>.<pid>`) and renamed over the old
/// one: a scan of the folder in another process never sees it missing.
#[cfg(unix)]
pub fn create_libkrunfw_symlinks(lib_dir: &Path) {
    let symlinks = libkrunfw_symlink_pairs();

    for (link_name, target) in &symlinks {
        let link_path = lib_dir.join(link_name);
        let tmp = lib_dir.join(format!(".{link_name}.{}", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let made = std::os::unix::fs::symlink(target, &tmp)
            .and_then(|()| std::fs::rename(&tmp, &link_path));
        if let Err(e) = made {
            let _ = std::fs::remove_file(&tmp);
            tracing::warn!(
                link = %link_path.display(),
                target = %target,
                error = %e,
                "failed to create libkrunfw symlink"
            );
        }
    }
}

fn libkrunfw_symlink_pairs() -> Vec<(String, String)> {
    if cfg!(target_os = "macos") {
        vec![(
            "libkrunfw.dylib".to_string(),
            format!("libkrunfw.{LIBKRUNFW_ABI}.dylib"),
        )]
    } else {
        let soname = format!("libkrunfw.so.{LIBKRUNFW_ABI}");
        let versioned = format!("libkrunfw.so.{LIBKRUNFW_VERSION}");
        vec![
            (soname.clone(), versioned),
            ("libkrunfw.so".to_string(), soname),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_symlink_pairs() {
        let pairs = libkrunfw_symlink_pairs();
        if cfg!(target_os = "macos") {
            assert_eq!(pairs.len(), 1);
            assert_eq!(pairs[0].0, "libkrunfw.dylib");
            assert_eq!(pairs[0].1, "libkrunfw.5.dylib");
        } else {
            assert_eq!(pairs.len(), 2);
            assert_eq!(pairs[0].0, "libkrunfw.so.5");
            assert_eq!(pairs[0].1, "libkrunfw.so.5.6.2");
            assert_eq!(pairs[1].0, "libkrunfw.so");
            assert_eq!(pairs[1].1, "libkrunfw.so.5");
        }
    }

    #[cfg(unix)]
    #[test]
    fn test_create_symlinks_idempotent() {
        let tmp = TempDir::new().unwrap();
        let filename = super::super::constants::libkrunfw_filename();
        std::fs::write(tmp.path().join(&filename), b"firmware").unwrap();

        create_libkrunfw_symlinks(tmp.path());
        // An old link to another target is replaced in one rename.
        let (first, _) = &libkrunfw_symlink_pairs()[0];
        std::fs::remove_file(tmp.path().join(first)).unwrap();
        std::os::unix::fs::symlink("old", tmp.path().join(first)).unwrap();
        create_libkrunfw_symlinks(tmp.path());

        let left: Vec<_> = std::fs::read_dir(tmp.path())
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|name| name.starts_with('.'))
            .collect();
        assert!(left.is_empty(), "{left:?}");
        let pairs = libkrunfw_symlink_pairs();
        for (link_name, target) in &pairs {
            let link_path = tmp.path().join(link_name);
            assert!(link_path.is_symlink());
            assert_eq!(
                std::fs::read_link(&link_path).unwrap().to_str().unwrap(),
                target
            );
        }
    }
}
