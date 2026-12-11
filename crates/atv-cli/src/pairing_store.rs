//! Private receiver pairing state, separate from user-editable settings and the
//! source checkout. A pre-migration deterministic identity is never reused.
use atv_core::AtvConfig;
use std::fs;
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

fn private_dir() -> io::Result<PathBuf> {
    #[cfg(windows)]
    let dir = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("FakeAtv"));
    #[cfg(not(windows))]
    let dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .map(|p| p.join(".config"))
        })
        .map(|p| p.join("atv"));
    dir.filter(|p| p.is_absolute())
        .map(|p| p.join("pairing"))
        .ok_or_else(|| {
            io::Error::new(
                ErrorKind::NotFound,
                "no private user configuration directory",
            )
        })
}

pub(crate) fn configure(config: &mut AtvConfig) -> io::Result<bool> {
    let dir = private_dir()?;
    let (seed, created) = load_or_create(&dir, rand::random)?;
    config.private_key = Some(seed);
    config.controller_store = Some(dir.join("controller"));
    Ok(created)
}

fn load_or_create(dir: &Path, generate: impl FnOnce() -> [u8; 32]) -> io::Result<([u8; 32], bool)> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)?;
    let dir_meta = fs::symlink_metadata(dir)?;
    check_private(&dir_meta, true)?;
    let path = dir.join("identity");
    let read = || -> io::Result<[u8; 32]> {
        let meta = fs::symlink_metadata(&path)?;
        check_private(&meta, false)?;
        if meta.len() != 32 {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "invalid receiver identity length",
            ));
        }
        let mut bytes = [0; 32];
        fs::File::open(&path)?.read_exact(&mut bytes)?;
        Ok(bytes)
    };
    match read() {
        Ok(seed) => return Ok((seed, false)),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    if dir.join("controller").try_exists()? {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "saved controller exists but receiver identity is missing",
        ));
    }
    let seed = generate();
    // Write privately and completely before publishing. Publishing is create-only, so
    // concurrent starts cannot overwrite the winning identity.
    let mut file = tempfile::Builder::new()
        .prefix(".new-identity-")
        .tempfile_in(dir)?;
    file.write_all(&seed)?;
    file.as_file().sync_all()?;
    match file.persist_noclobber(&path) {
        Ok(_) => Ok((seed, true)),
        Err(e) if e.error.kind() == ErrorKind::AlreadyExists => Ok((read()?, false)),
        Err(e) => Err(e.error),
    }
}

fn check_private(meta: &fs::Metadata, directory: bool) -> io::Result<()> {
    if (directory && !meta.is_dir()) || (!directory && !meta.is_file()) {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "unexpected pairing storage type",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(io::Error::new(
                ErrorKind::PermissionDenied,
                "pairing storage must be accessible only to its owner",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reuses_exact_identity_without_regeneration() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("pairing");
        assert_eq!(load_or_create(&dir, || [3; 32]).unwrap(), ([3; 32], true));
        assert_eq!(
            load_or_create(&dir, || panic!("existing key must be reused")).unwrap(),
            ([3; 32], false)
        );
    }
    #[test]
    fn concurrent_first_starts_publish_one_identity() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("pairing");
        let barrier = std::sync::Barrier::new(2);
        let (a, b) = std::thread::scope(|scope| {
            let a = scope.spawn(|| {
                load_or_create(&dir, || {
                    barrier.wait();
                    [1; 32]
                })
                .unwrap()
            });
            let b = scope.spawn(|| {
                load_or_create(&dir, || {
                    barrier.wait();
                    [2; 32]
                })
                .unwrap()
            });
            (a.join().unwrap(), b.join().unwrap())
        });
        assert_eq!(a.0, b.0);
        assert_ne!(a.1, b.1);
    }

    #[test]
    fn broken_or_missing_identity_does_not_silently_change_a_pairing() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("pairing");
        load_or_create(&dir, || [8; 32]).unwrap();
        fs::write(dir.join("identity"), [8; 10]).unwrap();
        assert!(load_or_create(&dir, || panic!()).is_err());
        fs::remove_file(dir.join("identity")).unwrap();
        fs::write(dir.join("controller"), b"fixture").unwrap();
        assert!(load_or_create(&dir, || panic!()).is_err());
    }
}
