pub mod git;
pub mod http;
pub mod index;
pub mod local;

use crate::cache::CacheDirs;
use crate::config::{Config, RegistryConfig};
use crate::error::{CraftError, Result};
use crate::http::HttpClient;
use crate::registry::git::GitRegistry;
use crate::registry::http::HttpSparseRegistry;
use crate::registry::index::IndexRelease;
use crate::registry::local::LocalDirRegistry;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

pub trait Registry: Send + Sync {
    fn name(&self) -> &str;
    fn source_id(&self) -> String;
    fn archive_template(&self) -> Option<String> {
        None
    }
    fn lookup(&self, pkg_name: &str) -> Result<Vec<IndexRelease>>;
    fn refresh(&self, offline: bool) -> Result<()>;
}

/// Shard path for a package index TOML file:
/// - 1 char:  `1/<name>.toml`
/// - 2 chars: `2/<name>.toml`
/// - 3 chars: `3/<c1>/<name>.toml`
/// - 4+:      `<c1c2>/<c3c4>/<name>.toml`
pub fn shard_path(name: &str) -> PathBuf {
    let lower = name.to_ascii_lowercase();
    let filename = format!("{lower}.toml");
    match lower.len() {
        1 => PathBuf::from("1").join(filename),
        2 => PathBuf::from("2").join(filename),
        3 => PathBuf::from("3").join(&lower[0..1]).join(filename),
        _ => PathBuf::from(&lower[0..2]).join(&lower[2..4]).join(filename),
    }
}

pub struct RegistrySet {
    registries: BTreeMap<String, Box<dyn Registry>>,
    default_name: Option<String>,
}

impl RegistrySet {
    pub fn from_config(
        cfg: &Config,
        cache: &CacheDirs,
        http: Arc<dyn HttpClient>,
        offline: bool,
    ) -> Result<Self> {
        let mut registries: BTreeMap<String, Box<dyn Registry>> = BTreeMap::new();
        for (name, rcfg) in &cfg.registries {
            let reg: Box<dyn Registry> = match rcfg {
                RegistryConfig::Local { path } => Box::new(LocalDirRegistry::new(name, path)),
                RegistryConfig::Git { url, branch } => {
                    Box::new(GitRegistry::new(name, url, branch.clone(), cache))
                }
                RegistryConfig::Sparse { url } => Box::new(HttpSparseRegistry::new(
                    name,
                    url,
                    cache,
                    Arc::clone(&http),
                    offline,
                )),
            };
            registries.insert(name.clone(), reg);
        }

        let default_name = cfg
            .build
            .default_registry
            .clone()
            .or_else(|| registries.keys().next().cloned());

        Ok(Self {
            registries,
            default_name,
        })
    }

    pub fn from_registries(
        registries: BTreeMap<String, Box<dyn Registry>>,
        default_name: Option<String>,
    ) -> Self {
        Self {
            registries,
            default_name,
        }
    }

    pub fn refresh_all(&self, offline: bool) -> Result<()> {
        for reg in self.registries.values() {
            reg.refresh(offline)?;
        }
        Ok(())
    }

    pub fn lookup(
        &self,
        registry_name: Option<&str>,
        pkg_name: &str,
    ) -> Result<(String, Option<String>, Vec<IndexRelease>)> {
        let target_name = registry_name
            .or(self.default_name.as_deref())
            .ok_or_else(|| CraftError::Registry {
                registry: "none".to_string(),
                message: format!(
                    "no registry configured to resolve dependency `{pkg_name}` (configure `[registries.<name>]` in `.craft/config.toml` or `~/.config/craft/config.toml`)"
                ),
            })?;

        let reg = self.registries.get(target_name).ok_or_else(|| CraftError::Registry {
            registry: target_name.to_string(),
            message: format!("registry `{target_name}` is not configured"),
        })?;

        let releases = reg.lookup(pkg_name)?;
        Ok((reg.source_id(), reg.archive_template(), releases))
    }
}
