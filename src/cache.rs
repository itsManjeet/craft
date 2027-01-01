use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct CacheDirs {
    pub root: PathBuf,
    pub archives: PathBuf,
    pub git: PathBuf,
    pub registries: PathBuf,
}

impl CacheDirs {
    pub fn default_location() -> Self {
        let root = std::env::var_os("CRAFT_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("XDG_CACHE_HOME").map(|p| PathBuf::from(p).join("craft"))
            })
            .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".craft")))
            .unwrap_or_else(|| PathBuf::from(".craft"));
        Self::from_root(root)
    }

    pub fn from_root(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let archives = root.join("cache").join("archives");
        let git = root.join("cache").join("git");
        let registries = root.join("registry");
        Self {
            root,
            archives,
            git,
            registries,
        }
    }

    pub fn archive_path(&self, uri: &str, expected_sha256: Option<&str>) -> PathBuf {
        let key = expected_sha256
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| short_hash(uri));
        let suffix = archive_filename_hint(uri);
        self.archives.join(format!("{}-{suffix}", &key[..key.len().min(16)]))
    }

    pub fn git_mirror_path(&self, url: &str) -> PathBuf {
        let hash = short_hash(url);
        let tail = url
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or("repo")
            .trim_end_matches(".git");
        self.git.join(format!("{tail}-{hash}"))
    }

    pub fn registry_dir(&self, name: &str, url: &str) -> PathBuf {
        let hash = short_hash(url);
        self.registries.join(format!("{name}-{hash}"))
    }
}

pub fn short_hash(input: &str) -> String {
    let hex = sha256_hex(input.as_bytes());
    hex[..16].to_string()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex_encode(&hasher.finalize())
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(hex_encode(&hasher.finalize()))
}

pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

fn archive_filename_hint(uri: &str) -> String {
    let stripped = uri.split(['?', '#']).next().unwrap_or(uri);
    let name = stripped.rsplit('/').next().unwrap_or("archive");
    let sanitized: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.is_empty() {
        "archive".to_string()
    } else {
        sanitized
    }
}
