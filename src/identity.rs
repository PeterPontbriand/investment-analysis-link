//! This computer's key and certificate, and the admission statements that members sign.
//!
//! Each computer has its own key. No key ever leaves its computer. A computer is known by the SHA-256 of its
//! certificate. No authority signs the certificate: a computer trusts only the certificates of its group.

use std::io;
use std::path::Path;

use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

use crate::store::write_private;

const CERTIFICATE_FILE: &str = "computer.cer";
const KEY_FILE: &str = "computer.key";

/// The name in every certificate. Peers compare fingerprints, so the name carries no meaning.
pub const CERTIFICATE_NAME: &str = "investment-analysis-link";

/// The key and certificate of this computer.
pub struct Identity {
    certificate: CertificateDer<'static>,
    key_der: Vec<u8>,
}

/// Return the SHA-256 of a certificate as lower-case hexadecimal text: the ID of a computer.
pub fn fingerprint(certificate: &[u8]) -> String {
    to_hex(ring::digest::digest(&ring::digest::SHA256, certificate).as_ref())
}

/// Return bytes as lower-case hexadecimal text.
pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Return the bytes of hexadecimal text, or `None` when it is not hexadecimal.
pub fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).ok())
        .collect()
}

impl Identity {
    /// Read the identity in `folder`, or make one when there is none.
    pub fn load_or_create(folder: &Path) -> io::Result<Self> {
        let certificate_path = folder.join(CERTIFICATE_FILE);
        let key_path = folder.join(KEY_FILE);
        if certificate_path.exists() && key_path.exists() {
            let certificate = CertificateDer::from(std::fs::read(&certificate_path)?);
            let key_der = std::fs::read(&key_path)?;
            return Ok(Self {
                certificate,
                key_der,
            });
        }
        let signing_key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)
            .map_err(io::Error::other)?;
        let cert = rcgen::CertificateParams::new(vec![CERTIFICATE_NAME.to_string()])
            .and_then(|parameters| parameters.self_signed(&signing_key))
            .map_err(io::Error::other)?;
        let key_der = signing_key.serialize_der();
        // The key is written first, so a certificate never exists without its key.
        write_private(&key_path, &key_der)?;
        write_private(&certificate_path, cert.der())?;
        Ok(Self {
            certificate: cert.der().clone(),
            key_der,
        })
    }

    /// The certificate in DER form.
    pub fn certificate(&self) -> &CertificateDer<'static> {
        &self.certificate
    }

    /// The private key in PKCS#8 DER form.
    pub fn private_key(&self) -> PrivateKeyDer<'static> {
        PrivatePkcs8KeyDer::from(self.key_der.clone()).into()
    }

    /// This computer's ID.
    pub fn id(&self) -> String {
        fingerprint(&self.certificate)
    }

    /// Sign a statement with this computer's key.
    pub fn sign(&self, statement: &[u8]) -> io::Result<Vec<u8>> {
        let random = SystemRandom::new();
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &self.key_der, &random)
            .map_err(|error| io::Error::other(error.to_string()))?;
        let signature = key
            .sign(&random, statement)
            .map_err(|_| io::Error::other("the statement could not be signed"))?;
        Ok(signature.as_ref().to_vec())
    }
}

/// Return whether `signature` is the signature of `statement` by the holder of `certificate`.
pub fn verify(certificate: &[u8], statement: &[u8], signature: &[u8]) -> bool {
    let der = CertificateDer::from(certificate);
    webpki::EndEntityCert::try_from(&der).is_ok_and(|certificate| {
        certificate
            .verify_signature(webpki::ring::ECDSA_P256_SHA256, statement, signature)
            .is_ok()
    })
}
