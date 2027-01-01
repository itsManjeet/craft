use std::path::PathBuf;
use thiserror::Error;

pub type Result<T> = std::result::Result<T, CraftError>;

#[derive(Debug, Error)]
pub enum CraftError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to parse TOML in {path}: {source}")]
    TomlParse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },

    #[error("failed to serialize TOML: {0}")]
    TomlSerialize(#[from] toml::ser::Error),

    #[error("manifest validation error: {0}")]
    Manifest(String),

    #[error("config error: {0}")]
    Config(String),

    #[error("feature error: {0}")]
    Feature(String),

    #[error("HTTP error for {url}: {message}")]
    Http { url: String, message: String },

    #[error("registry `{registry}` error: {message}")]
    Registry { registry: String, message: String },

    #[error("source error: {0}")]
    Source(String),

    #[error("resolution error: {0}")]
    Resolve(String),

    #[error("lockfile error: {0}")]
    Lockfile(String),

    #[error("build failed for `{package}`: {message}")]
    Build { package: String, message: String },

    #[error("command `{cmd}` failed (status {status}):\n{output}")]
    Command {
        cmd: String,
        status: String,
        output: String,
    },

    #[error("{0}")]
    Other(String),
}

impl CraftError {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    pub fn manifest(msg: impl Into<String>) -> Self {
        Self::Manifest(msg.into())
    }

    pub fn config(msg: impl Into<String>) -> Self {
        Self::Config(msg.into())
    }

    pub fn feature(msg: impl Into<String>) -> Self {
        Self::Feature(msg.into())
    }

    pub fn source(msg: impl Into<String>) -> Self {
        Self::Source(msg.into())
    }

    pub fn resolve(msg: impl Into<String>) -> Self {
        Self::Resolve(msg.into())
    }

    pub fn lockfile(msg: impl Into<String>) -> Self {
        Self::Lockfile(msg.into())
    }

    pub fn build(package: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Build {
            package: package.into(),
            message: message.into(),
        }
    }
}
