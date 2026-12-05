// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `OpenPGP` certificates of other systems this deployment trusts to have
//! signed what it receives from them, such as the checkpoint of an imported
//! access log.
//!
//! Which systems a deployment trusts is its own decision, so the certificates
//! are trust configuration read at boot. No openEHR spec governs it: our own
//! design. The signature form is the keyring's (RM common
//! `master06-change_control_package.adoc` §Digital Signature, RFC 9580), and
//! each certificate verifies through [`crate::openpgp`].

use std::path::{Path, PathBuf};

use pgp::composed::{Deserializable as _, DetachedSignature, SignedPublicKey};

use super::key::KeyError;
use crate::openpgp::Certificate;

/// Armored `OpenPGP` public certificates trusted to verify signatures.
#[derive(Default)]
pub struct TrustedCertificates {
    certificates: Vec<Certificate>,
}

impl std::fmt::Debug for TrustedCertificates {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrustedCertificates")
            .field("certificates", &self.certificates.len())
            .finish()
    }
}

impl TrustedCertificates {
    /// Read the armored public certificates at `paths`.
    ///
    /// # Errors
    /// [`KeyError::Read`] for a file that does not read,
    /// [`KeyError::Parse`] for one that holds no armored certificate and
    /// [`KeyError::Composite`] for an ML-DSA-65+Ed25519 certificate that fails
    /// its checks.
    pub fn load(paths: &[PathBuf]) -> Result<Self, KeyError> {
        let certificates = paths
            .iter()
            .map(|path| certificate(path))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self { certificates })
    }

    /// Trust the armored public certificates `armored`.
    ///
    /// # Errors
    /// [`KeyError::Parse`] for a text that holds no armored certificate and
    /// [`KeyError::Composite`] for an ML-DSA-65+Ed25519 certificate that fails
    /// its checks.
    pub fn from_armored<'a>(armored: impl IntoIterator<Item = &'a str>) -> Result<Self, KeyError> {
        let certificates = armored
            .into_iter()
            .map(|text| {
                let (certificate, _headers) =
                    SignedPublicKey::from_string(text).map_err(KeyError::Parse)?;
                Certificate::from_signed(certificate).map_err(KeyError::Composite)
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self { certificates })
    }

    /// How many certificates are trusted.
    #[must_use]
    pub fn len(&self) -> usize {
        self.certificates.len()
    }

    /// Whether no certificate is trusted.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.certificates.is_empty()
    }

    /// Whether `armored` is a detached signature over `data` by one of the
    /// trusted certificates, its primary key or a subkey.
    #[must_use]
    pub fn verifies(&self, data: &[u8], armored: &str) -> bool {
        let Ok((signature, _headers)) = DetachedSignature::from_string(armored) else {
            return false;
        };
        self.certificates
            .iter()
            .any(|certificate| certificate.verify(&signature.signature, data).is_ok())
    }
}

/// The armored public certificate at `path`.
fn certificate(path: &Path) -> Result<Certificate, KeyError> {
    let armored = std::fs::read_to_string(path).map_err(|source| KeyError::Read {
        path: path.display().to_string(),
        source,
    })?;
    let (certificate, _headers) =
        SignedPublicKey::from_string(&armored).map_err(KeyError::Parse)?;
    Certificate::from_signed(certificate).map_err(KeyError::Composite)
}

#[cfg(test)]
mod tests {
    use ferrohealth_openpgp_pq::encoding::{self, Encoding};
    use ferrohealth_openpgp_pq::key::Key;
    use ferrohealth_openpgp_pq::mode::Mode;
    use pgp::types::Password;

    use super::*;

    /// A trusted system's ML-DSA-65+Ed25519 key, its armored certificate,
    /// and its armored detached signature over `data`.
    fn signed_by_a_composite_system(data: &[u8]) -> (String, String) {
        let key = Key::generate(&["trusted system <system@ferroehr.local>"]).expect("a key");
        let certificate = String::from_utf8(
            encoding::encode(
                std::slice::from_ref(key.certificate().signed()),
                Encoding::Armored,
            )
            .expect("armor the certificate"),
        )
        .expect("armor is text");
        let signature = key
            .unlock(&Password::empty())
            .expect("the key unlocks")
            .sign(data, Mode::Binary)
            .expect("a signature");
        let signature = String::from_utf8(
            encoding::encode(&[signature], Encoding::Armored).expect("armor the signature"),
        )
        .expect("armor is text");
        (certificate, signature)
    }

    // NOTE: RFC 9980 §3.2; both halves of the composite verify, so the trust holds against a quantum
    // adversary only while the trusted system's certificate is ML-DSA-65+Ed25519.
    #[test]
    fn a_trusted_composite_system_verifies_and_a_change_or_a_stranger_does_not() {
        let (certificate, signature) = signed_by_a_composite_system(b"checkpoint");
        let trusted = TrustedCertificates::from_armored([certificate.as_str()]).expect("trusted");
        assert!(trusted.verifies(b"checkpoint", &signature));
        assert!(!trusted.verifies(b"checkpoinT", &signature));
        let (stranger, _) = signed_by_a_composite_system(b"checkpoint");
        let others = TrustedCertificates::from_armored([stranger.as_str()]).expect("trusted");
        assert!(!others.verifies(b"checkpoint", &signature));
    }
}
