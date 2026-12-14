//! The certificates the TURN TLS and DTLS listeners present.
//!
//! OBSERVED: a PES 2021 client given an empty `server_certificate` in its TURN
//! server list completed a TLS 1.2 handshake with a self-signed RSA
//! certificate it had never seen, so it does not check the chain. A
//! deployment can still name its own PEM files; otherwise one is generated at
//! start-up (CHOSEN). The generated key is ECDSA P-256, because `ring` cannot
//! generate RSA keys; the client offered ECDHE-ECDSA suites in its
//! ClientHello, but it has only been seen accepting an RSA certificate.
//!
//! DTLS uses the same certificate when its key is ECDSA P-256 or P-384. The
//! DTLS library (`dimpl`) signs with ECDSA only, so with an RSA key the DTLS
//! side presents a generated ECDSA certificate instead. The client offers
//! ECDHE-ECDSA suites over DTLS too (OBSERVED in its ClientHello); that it
//! accepts the certificate is INFERRED from its TLS behaviour.

use std::io;
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::ServerConfig;

fn invalid(what: &str, e: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("{what}: {e}"))
}

/// A certificate chain and its private key.
pub struct Identity {
    pub chain: Vec<CertificateDer<'static>>,
    pub key: PrivateKeyDer<'static>,
}

/// Where the DTLS certificate came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DtlsKey {
    /// The same certificate the TLS listener presents.
    Shared,
    /// A generated ECDSA one, because the TLS key is not ECDSA.
    Generated,
}

/// The identity from PEM files, or, with `files` `None`, a self-signed
/// certificate naming `host`.
pub fn identity(files: Option<(&Path, &Path)>, host: IpAddr) -> io::Result<Identity> {
    match files {
        Some((cert, key)) => {
            let chain = CertificateDer::pem_file_iter(cert)
                .map_err(|e| invalid(&cert.display().to_string(), e))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| invalid(&cert.display().to_string(), e))?;
            if chain.is_empty() {
                return Err(invalid(&cert.display().to_string(), "no certificate"));
            }
            let key = PrivateKeyDer::from_pem_file(key)
                .map_err(|e| invalid(&key.display().to_string(), e))?;
            Ok(Identity { chain, key })
        }
        None => self_signed(host),
    }
}

/// A server configuration from PEM files, or, with `files` `None`, a
/// self-signed certificate naming `host`.
pub fn server_config(files: Option<(&Path, &Path)>, host: IpAddr) -> io::Result<Arc<ServerConfig>> {
    tls_config(&identity(files, host)?)
}

pub fn tls_config(id: &Identity) -> io::Result<Arc<ServerConfig>> {
    // Named rather than taken from the process default, which is ambiguous
    // when another dependency enables a second provider.
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| invalid("tls versions", e))?
        .with_no_client_auth()
        .with_single_cert(id.chain.clone(), id.key.clone_key())
        .map_err(|e| invalid("tls certificate", e))?;
    Ok(Arc::new(config))
}

/// The DTLS certificate: `id`'s own when its key is one the DTLS library can
/// sign with, otherwise a self-signed ECDSA one naming `host`.
pub fn dtls_certificate(
    id: &Identity,
    host: IpAddr,
) -> io::Result<(dimpl::DtlsCertificate, DtlsKey)> {
    if dtls_can_sign(id.key.secret_der()) {
        let cert = dimpl::DtlsCertificate {
            certificate: id.chain[0].to_vec(),
            private_key: id.key.secret_der().to_vec(),
        };
        return Ok((cert, DtlsKey::Shared));
    }
    let generated = self_signed(host)?;
    let cert = dimpl::DtlsCertificate {
        certificate: generated.chain[0].to_vec(),
        private_key: generated.key.secret_der().to_vec(),
    };
    Ok((cert, DtlsKey::Generated))
}

fn dtls_can_sign(key_der: &[u8]) -> bool {
    dimpl::crypto::rust_crypto::default_provider()
        .key_provider
        .load_private_key(key_der)
        .is_ok()
}

fn self_signed(host: IpAddr) -> io::Result<Identity> {
    let generated = rcgen::generate_simple_self_signed(vec![host.to_string()])
        .map_err(|e| invalid("self-signed certificate", e))?;
    let key = PrivateKeyDer::Pkcs8(generated.key_pair.serialize_der().into());
    Ok(Identity {
        chain: vec![generated.cert.der().clone()],
        key,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: &str = "192.0.2.1";

    #[test]
    fn an_ecdsa_identity_is_shared_with_dtls() {
        let id = identity(None, HOST.parse().unwrap()).unwrap();
        let (cert, from) = dtls_certificate(&id, HOST.parse().unwrap()).unwrap();
        assert_eq!(from, DtlsKey::Shared);
        assert_eq!(cert.certificate, id.chain[0].to_vec());
    }

    /// The deployment's RSA certificate cannot sign DTLS, so DTLS gets its own.
    #[test]
    fn an_rsa_identity_gets_a_generated_dtls_certificate() {
        let key = rcgen::KeyPair::from_pem(RSA_KEY).expect("ring reads an RSA PKCS#8 key");
        let cert = rcgen::CertificateParams::new(vec![HOST.to_string()])
            .unwrap()
            .self_signed(&key)
            .unwrap();
        let id = Identity {
            chain: vec![cert.der().clone()],
            key: PrivateKeyDer::Pkcs8(key.serialize_der().into()),
        };
        assert!(tls_config(&id).is_ok(), "TLS takes the RSA certificate");
        let (dtls, from) = dtls_certificate(&id, HOST.parse().unwrap()).unwrap();
        assert_eq!(from, DtlsKey::Generated);
        assert_ne!(dtls.certificate, id.chain[0].to_vec());
        assert!(dtls_can_sign(&dtls.private_key));
    }

    /// A 2048-bit RSA key, PKCS#8, generated with `openssl genpkey` for this
    /// test only.
    const RSA_KEY: &str = include_str!("../tests/rsa-2048-test-key.pem");
}
