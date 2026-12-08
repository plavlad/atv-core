//! Separate verified controller credentials from transient device labels/session IDs.
//! The application supplies a file inside its private, non-backed-up storage.
use crate::{Error, Result};
use ed25519_dalek::{Signature, VerifyingKey};
use std::io::{ErrorKind, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub(crate) fn denied() -> Error {
    Error::Protocol("pairing not authorized".into())
}
pub(crate) fn verify(key: &[u8; 32], msg: &[u8], signature: &[u8]) -> Result<()> {
    let k = VerifyingKey::from_bytes(key).map_err(|_| denied())?;
    k.verify_strict(
        msg,
        &Signature::from_slice(signature).map_err(|_| denied())?,
    )
    .map_err(|_| denied())
}

pub(crate) struct ControllerTrust {
    owner: Option<(Vec<u8>, [u8; 32])>,
    file: Option<PathBuf>,
    until: Instant,
    starts: u8,
}

impl ControllerTrust {
    pub fn load(file: Option<PathBuf>) -> Result<Self> {
        let mut s = Self {
            owner: None,
            file,
            until: Instant::now() + Duration::from_secs(180),
            starts: 0,
        };
        if let Some(f) = &s.file {
            match std::fs::read(f) {
                Ok(data) => {
                    if !(33..=96).contains(&data.len()) {
                        return Err(denied());
                    }
                    let n = data.len() - 32;
                    let key = data[n..].try_into().map_err(|_| denied())?;
                    VerifyingKey::from_bytes(&key).map_err(|_| denied())?;
                    s.owner = Some((data[..n].to_vec(), key));
                }
                Err(e) if e.kind() == ErrorKind::NotFound => (),
                Err(e) => return Err(e.into()),
            }
        }
        Ok(s)
    }
    pub fn start_enrollment(&mut self) -> Result<()> {
        if self.owner.is_some() || self.starts >= 5 || Instant::now() >= self.until {
            return Err(denied());
        }
        self.starts += 1;
        Ok(())
    }
    pub fn confirm_enrollment(
        &mut self,
        x: &[u8; 32],
        id: &[u8],
        key: [u8; 32],
        sig: &[u8],
    ) -> Result<()> {
        if !(1..=64).contains(&id.len()) {
            return Err(denied());
        }
        verify(&key, &[&x[..], id, &key[..]].concat(), sig)?;
        self.enroll(id, key)
    }
    pub fn confirm_session(
        &self,
        client: &[u8; 32],
        id: &[u8],
        server: &[u8; 32],
        sig: &[u8],
    ) -> Result<()> {
        let key = self.key(id)?;
        verify(&key, &[&client[..], id, &server[..]].concat(), sig)
    }
    fn enroll(&mut self, id: &[u8], key: [u8; 32]) -> Result<()> {
        if self.owner.is_some()
            || self.starts == 0
            || Instant::now() >= self.until
            || !(1..=64).contains(&id.len())
        {
            return Err(denied());
        }
        if let Some(path) = &self.file {
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut f = opts.open(path)?;
            f.write_all(id)?;
            f.write_all(&key)?;
            f.sync_all()?;
        }
        self.owner = Some((id.to_vec(), key));
        Ok(())
    }
    fn key(&self, id: &[u8]) -> Result<[u8; 32]> {
        self.owner
            .as_ref()
            .filter(|(i, _)| i.as_slice() == id)
            .map(|(_, k)| *k)
            .ok_or_else(denied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    #[test]
    fn owner_is_write_once_and_survives_restart() {
        let p = std::env::temp_dir().join(format!("atv-trust-{}", uuid::Uuid::new_v4()));
        let id = b"owner";
        let k = SigningKey::from_bytes(&rand::random())
            .verifying_key()
            .to_bytes();
        let mut t = ControllerTrust::load(Some(p.clone())).unwrap();
        t.start_enrollment().unwrap();
        t.enroll(id, k).unwrap();
        assert_eq!(t.key(id).unwrap(), k);
        let mut r = ControllerTrust::load(Some(p.clone())).unwrap();
        assert_eq!(r.key(id).unwrap(), k);
        assert!(r.start_enrollment().is_err());
        assert!(r.key(b"other").is_err());
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn offline_signature_contract() {
        let k = SigningKey::from_bytes(&rand::random());
        let s = k.sign(b"example");
        assert!(verify(&k.verifying_key().to_bytes(), b"example", &s.to_bytes()).is_ok());
        assert!(verify(&k.verifying_key().to_bytes(), b"other", &s.to_bytes()).is_err());
    }
    #[test]
    fn locally_approved_controller_round_trip() {
        let mut trust = ControllerTrust::load(None).unwrap();
        let signing = SigningKey::from_bytes(&rand::random());
        let key = signing.verifying_key().to_bytes();
        let (x, client, server) = ([1u8; 32], [2u8; 32], [3u8; 32]);
        let id = b"owner";
        trust.start_enrollment().unwrap();
        let setup = signing
            .sign(&[&x[..], &id[..], &key[..]].concat())
            .to_bytes();
        trust.confirm_enrollment(&x, id, key, &setup).unwrap();
        let proof = signing
            .sign(&[&client[..], &id[..], &server[..]].concat())
            .to_bytes();
        trust.confirm_session(&client, id, &server, &proof).unwrap();
        assert!(trust
            .confirm_session(&client, b"unregistered", &server, &proof)
            .is_err());
    }
    #[test]
    fn enrollment_is_bounded() {
        let mut t = ControllerTrust::load(None).unwrap();
        for _ in 0..5 {
            t.start_enrollment().unwrap();
        }
        assert!(t.start_enrollment().is_err());
        t.until = Instant::now();
        assert!(t.enroll(b"owner", [0; 32]).is_err());
    }
}
