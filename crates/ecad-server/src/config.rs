//! Configuración del servidor (`ecad.toml`).

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Dirección de escucha HTTP/HTTPS (p.ej. `127.0.0.1:3000`).
    pub bind: SocketAddr,
    /// Carpeta de datos donde viven `ecad.db`, los `.epdz` y la caché.
    pub data_dir: PathBuf,
    /// Tamaño máximo de subida de `.epdz` en MiB.
    pub max_upload_mb: u64,
    /// Certificado TLS propio (opcional; si falta, escucha en HTTP).
    pub tls: Option<TlsConfig>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TlsConfig {
    pub cert: PathBuf,
    pub key: PathBuf,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            bind: ([127, 0, 0, 1], 3000).into(),
            data_dir: PathBuf::from("data"),
            max_upload_mb: 256,
            tls: None,
        }
    }
}

impl Config {
    /// Carga `path` si existe; si no existe, devuelve la configuración por defecto.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)?;
        Ok(toml::from_str(&text)?)
    }

    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("ecad.db")
    }

    pub fn revisions_dir(&self) -> PathBuf {
        self.data_dir.join("revisions")
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.data_dir.join("cache")
    }

    pub fn max_upload_bytes(&self) -> usize {
        usize::try_from(self.max_upload_mb.saturating_mul(1024 * 1024)).unwrap_or(usize::MAX)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("no se pudo leer la configuración: {0}")]
    Io(#[from] std::io::Error),
    #[error("ecad.toml no válido: {0}")]
    Toml(#[from] toml::de::Error),
}
