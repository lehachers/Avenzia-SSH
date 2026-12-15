use base64::{engine::general_purpose::STANDARD_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use ssh2::{HashType, Session};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, ErrorKind, Write},
    net::{TcpStream, ToSocketAddrs},
    path::Path,
    time::{Duration, Instant},
};
use thiserror::Error;

const TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub label: String,
    pub host: String,
    pub port: u16,
    pub username: String,
}

impl Profile {
    fn hostname(&self) -> &str {
        let host = self.host.trim();
        host.strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
            .unwrap_or(host)
    }

    fn trust_id(&self) -> String {
        format!("[{}]:{}", self.hostname().to_ascii_lowercase(), self.port)
    }

    pub fn validate(&self) -> Result<(), Error> {
        if self.label.trim().is_empty()
            || self.hostname().is_empty()
            || self
                .hostname()
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
            || self.username.trim().is_empty()
            || self.username.chars().any(|c| c.is_control())
            || self.port == 0
        {
            return Err(Error::InvalidProfile);
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(tag = "method", rename_all = "camelCase")]
pub enum Credentials {
    Password {
        password: String,
    },
    Key {
        #[serde(rename = "privateKey")]
        private_key: String,
        passphrase: Option<String>,
    },
}

#[derive(Debug, Error, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Error {
    #[error("Vérifiez le nom, l’hôte, le port et l’utilisateur du profil.")]
    InvalidProfile,
    #[error("La clé d’hôte doit être vérifiée.")]
    UnknownHost { fingerprint: String },
    #[error("La clé d’hôte a changé.")]
    ChangedHost {
        expected: String,
        fingerprint: String,
    },
    #[error("{message}")]
    Operation { message: String },
}

impl Error {
    pub fn operation(error: impl std::fmt::Display) -> Self {
        Self::Operation {
            message: error.to_string(),
        }
    }
}

pub struct HostKeys {
    path: std::path::PathBuf,
    keys: BTreeMap<String, String>,
}

impl HostKeys {
    pub fn open(path: &Path) -> Result<Self, Error> {
        let keys = load_json(path)?;
        Ok(Self {
            path: path.into(),
            keys,
        })
    }

    fn verify(
        &mut self,
        profile: &Profile,
        fingerprint: &str,
        trusted_fingerprint: Option<&str>,
    ) -> Result<(), Error> {
        let id = profile.trust_id();
        match self.keys.get(&id) {
            Some(expected) if expected == fingerprint => Ok(()),
            Some(expected) => Err(Error::ChangedHost {
                expected: expected.clone(),
                fingerprint: fingerprint.into(),
            }),
            None if trusted_fingerprint == Some(fingerprint) => {
                let mut keys = self.keys.clone();
                keys.insert(id, fingerprint.into());
                save_json(&self.path, &keys)?;
                self.keys = keys;
                Ok(())
            }
            None => Err(Error::UnknownHost {
                fingerprint: fingerprint.into(),
            }),
        }
    }
}

pub fn load_json<T: Default + serde::de::DeserializeOwned>(path: &Path) -> Result<T, Error> {
    match File::open(path) {
        Ok(file) => serde_json::from_reader(file).map_err(Error::operation),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(Error::operation(error)),
    }
}

pub fn save_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<(), Error> {
    let dir = path
        .parent()
        .ok_or_else(|| Error::operation("Dossier de configuration introuvable."))?;
    fs::create_dir_all(dir).map_err(Error::operation)?;
    let mut temporary = tempfile::NamedTempFile::new_in(dir).map_err(Error::operation)?;
    serde_json::to_writer_pretty(temporary.as_file_mut(), value).map_err(Error::operation)?;
    temporary.write_all(b"\n").map_err(Error::operation)?;
    temporary.as_file().sync_all().map_err(Error::operation)?;
    temporary.persist(path).map_err(Error::operation)?;
    Ok(())
}

pub fn connect(
    profile: &Profile,
    credentials: &Credentials,
    verify: impl FnOnce(&Profile, &str) -> Result<(), Error>,
) -> Result<Session, Error> {
    profile.validate()?;
    let addresses = (profile.hostname(), profile.port)
        .to_socket_addrs()
        .map_err(Error::operation)?;
    let deadline = Instant::now() + TIMEOUT;
    let mut last_error = io::Error::new(ErrorKind::NotFound, "Adresse introuvable.");
    let mut socket = None;
    for address in addresses {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match TcpStream::connect_timeout(&address, remaining.min(Duration::from_secs(4))) {
            Ok(connection) => {
                socket = Some(connection);
                break;
            }
            Err(error) => last_error = error,
        }
    }
    let socket = socket.ok_or_else(|| Error::operation(last_error))?;
    socket.set_nodelay(true).map_err(Error::operation)?;
    let mut session = Session::new().map_err(Error::operation)?;
    session.set_tcp_stream(socket);
    session.set_timeout(TIMEOUT.as_millis() as u32);
    session.handshake().map_err(Error::operation)?;
    let hash = session
        .host_key_hash(HashType::Sha256)
        .ok_or_else(|| Error::operation("Impossible de calculer la clé d’hôte."))?;
    let fingerprint = format!("SHA256:{}", STANDARD_NO_PAD.encode(hash));
    verify(profile, &fingerprint)?;
    match credentials {
        Credentials::Password { password } => {
            session.userauth_password(&profile.username, password)
        }
        Credentials::Key {
            private_key,
            passphrase,
        } => session.userauth_pubkey_memory(
            &profile.username,
            None,
            private_key,
            passphrase.as_deref(),
        ),
    }
    .map_err(Error::operation)?;
    if !session.authenticated() {
        return Err(Error::operation("Authentification incomplète."));
    }
    Ok(session)
}

pub fn verify_host(
    path: &Path,
    profile: &Profile,
    fingerprint: &str,
    trusted_fingerprint: Option<&str>,
) -> Result<(), Error> {
    HostKeys::open(path)?.verify(profile, fingerprint, trusted_fingerprint)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_pin_requires_exact_confirmation_and_refuses_replacement() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("hosts.json");
        let profile = Profile {
            label: "Test".into(),
            host: "EXAMPLE.com".into(),
            port: 22,
            username: "test".into(),
        };
        assert!(matches!(
            verify_host(&path, &profile, "SHA256:first", Some("SHA256:other")),
            Err(Error::UnknownHost { .. })
        ));
        verify_host(&path, &profile, "SHA256:first", Some("SHA256:first")).unwrap();
        verify_host(&path, &profile, "SHA256:first", None).unwrap();
        assert!(matches!(
            verify_host(&path, &profile, "SHA256:other", Some("SHA256:other")),
            Err(Error::ChangedHost { .. })
        ));
    }
}
