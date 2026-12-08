//! Temporary loopback certificate authority and HTTPS identity.

use std::path::{Path, PathBuf};

use rcgen::{
    BasicConstraints, Certificate, CertificateParams, DnType, IsCa, KeyPair,
    PKCS_ECDSA_P256_SHA256, SanType,
};

/// One CA-signed leaf: the certificate PEM path and its private-key PEM path.
#[derive(Debug, Clone)]
pub struct LeafFiles {
    /// PEM path of the leaf certificate (signed by the harness CA).
    pub cert_pem: PathBuf,
    /// PEM path of the leaf private key.
    pub key_pem: PathBuf,
}

/// The CA and HTTPS identity for one run, removed together on drop.
#[derive(Debug)]
pub struct HttpsPki {
    _dir: tempfile::TempDir,
    pub ca_pem: PathBuf,
    pub https: LeafFiles,
}

impl HttpsPki {
    pub fn generate(tag: &str) -> Self {
        let (ca_cert, ca_key) = self_signed_ca();

        let dir = tempfile::Builder::new()
            .prefix(&format!("liveview-parity-{tag}-"))
            .tempdir()
            .expect("create temp PKI dir");
        let ca_pem = dir.path().join("ca.pem");
        std::fs::write(&ca_pem, ca_cert.pem()).expect("write CA pem");

        let https_leaf = signed_leaf("https", &ca_cert, &ca_key);
        let https = write_leaf(dir.path(), "https", &https_leaf);

        Self {
            _dir: dir,
            ca_pem,
            https,
        }
    }
}

/// A self-signed CA certificate + its key pair.
fn self_signed_ca() -> (Certificate, KeyPair) {
    let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).expect("CA key");
    let mut params = CertificateParams::new(vec![]).expect("CA params");
    params
        .distinguished_name
        .push(DnType::CommonName, "DREAM Acceptance CA");
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let cert = params.self_signed(&key).expect("self-sign CA");
    (cert, key)
}

/// An in-memory CA-signed leaf certificate + its key pair, carrying the
/// `localhost` DNS + `127.0.0.1` IP SANs.
struct InMemoryLeaf {
    cert: Certificate,
    key: KeyPair,
}

/// Generate a leaf certificate signed by `ca`, with the loopback SAN set.
fn signed_leaf(cn: &str, ca_cert: &Certificate, ca_key: &KeyPair) -> InMemoryLeaf {
    let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).expect("leaf key");
    let mut params = CertificateParams::new(vec!["localhost".to_owned()]).expect("leaf params");
    params.distinguished_name.push(DnType::CommonName, cn);
    params
        .subject_alt_names
        .push(SanType::IpAddress("127.0.0.1".parse().expect("valid IP")));
    let cert = params
        .signed_by(&key, ca_cert, ca_key)
        .expect("sign leaf cert");
    InMemoryLeaf { cert, key }
}

/// Write a leaf's cert + key PEM into `dir` under `name`, returning the paths.
fn write_leaf(dir: &Path, name: &str, leaf: &InMemoryLeaf) -> LeafFiles {
    let cert_pem = dir.join(format!("{name}.cert.pem"));
    let key_pem = dir.join(format!("{name}.key.pem"));
    std::fs::write(&cert_pem, leaf.cert.pem()).expect("write leaf cert pem");
    std::fs::write(&key_pem, leaf.key.serialize_pem()).expect("write leaf key pem");
    LeafFiles { cert_pem, key_pem }
}
