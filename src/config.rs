use crate::error::{CraftError, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub build: BuildDefaults,
    #[serde(default)]
    pub registries: BTreeMap<String, RegistryConfig>,
    #[serde(default)]
    pub target: BTreeMap<String, TargetProfileConfig>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BuildDefaults {
    #[serde(default)]
    pub jobs: Option<usize>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub default_registry: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum RegistryConfig {
    Local { path: PathBuf },
    Git { url: String, branch: Option<String> },
    Sparse { url: String },
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TargetProfileConfig {
    pub cc: Option<String>,
    pub cxx: Option<String>,
    pub ar: Option<String>,
    pub ranlib: Option<String>,
    pub ld: Option<String>,
    pub strip: Option<String>,
    pub sysroot: Option<PathBuf>,
    pub pkg_config: Option<String>,
    pub rust_target: Option<String>,
    pub go_os: Option<String>,
    pub go_arch: Option<String>,
    pub cpu_family: Option<String>,
    pub cpu: Option<String>,
    pub system: Option<String>,
    pub endian: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

impl Config {
    /// Loads user config (`~/.config/craft/config.toml`) and merges project config (`.craft/config.toml`).
    pub fn load(project_root: &Path) -> Result<Self> {
        let mut cfg = Self::default();

        if let Some(user_path) = user_config_path() {
            if user_path.exists() {
                cfg.merge(Self::load_file(&user_path)?);
            }
        }

        let project_path = project_root.join(".craft").join("config.toml");
        if project_path.exists() {
            cfg.merge(Self::load_file(&project_path)?);
        }

        Ok(cfg)
    }

    pub fn load_file(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path).map_err(|e| CraftError::io(path, e))?;
        toml::from_str(&raw).map_err(|source| CraftError::TomlParse {
            path: path.to_path_buf(),
            source,
        })
    }

    pub fn merge(&mut self, other: Self) {
        if other.build.jobs.is_some() {
            self.build.jobs = other.build.jobs;
        }
        if other.build.target.is_some() {
            self.build.target = other.build.target;
        }
        if other.build.default_registry.is_some() {
            self.build.default_registry = other.build.default_registry;
        }
        for (k, v) in other.registries {
            self.registries.insert(k, v);
        }
        for (k, v) in other.target {
            self.target.insert(k, v);
        }
    }
}

pub fn user_config_path() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")))
        .map(|base| base.join("craft").join("config.toml"))
}
