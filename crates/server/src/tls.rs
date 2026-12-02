//! Sertifikat TLS: muat dari PEM atau buat self-signed otomatis.

use anyhow::{Context, Result};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use std::io::BufReader;
use std::path::Path;
use std::sync::Arc;

pub struct CertKey {
    pub certs: Vec<CertificateDer<'static>>,
    pub key: PrivateKeyDer<'static>,
    pub generated: bool,
}

impl CertKey {
    pub fn load_or_generate(cert: Option<&Path>, key: Option<&Path>) -> Result<Self> {
        match (cert, key) {
            (Some(cert), Some(key)) => {
                let mut cert_reader = BufReader::new(
                    std::fs::File::open(cert)
                        .with_context(|| format!("gagal membuka {}", cert.display()))?,
                );
                let certs = rustls_pemfile::certs(&mut cert_reader)
                    .collect::<Result<Vec<_>, _>>()
                    .with_context(|| format!("PEM sertifikat tidak valid: {}", cert.display()))?;
                if certs.is_empty() {
                    anyhow::bail!("tidak ada sertifikat di {}", cert.display());
                }
                let mut key_reader = BufReader::new(
                    std::fs::File::open(key)
                        .with_context(|| format!("gagal membuka {}", key.display()))?,
                );
                let key = rustls_pemfile::private_key(&mut key_reader)
                    .with_context(|| format!("PEM private key tidak valid: {}", key.display()))?
                    .with_context(|| format!("tidak ada private key di {}", key.display()))?;
                Ok(Self {
                    certs,
                    key,
                    generated: false,
                })
            }
            _ => Self::generate(),
        }
    }

    fn generate() -> Result<Self> {
        let names = vec![
            "localhost".to_string(),
            "gatekeeper.local".to_string(),
            "127.0.0.1".to_string(),
            "::1".to_string(),
        ];
        let cert = rcgen::generate_simple_self_signed(names)
            .context("gagal membuat sertifikat self-signed")?;
        let cert_der = cert
            .serialize_der()
            .context("gagal serialisasi sertifikat")?;
        let key_der = cert.serialize_private_key_der();
        Ok(Self {
            certs: vec![CertificateDer::from(cert_der)],
            key: PrivateKeyDer::Pkcs8(key_der.into()),
            generated: true,
        })
    }

    /// Bangun `rustls::ServerConfig` untuk ALPN tertentu.
    pub fn server_config(&self, alpn: &[&[u8]]) -> Result<Arc<rustls::ServerConfig>> {
        let mut config = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(self.certs.clone(), self.key.clone_key())
            .context("sertifikat/private key tidak cocok")?;
        config.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
        Ok(Arc::new(config))
    }
}
