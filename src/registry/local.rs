use crate::error::{CraftError, Result};
use crate::registry::index::{IndexConfig, IndexRelease, PackageIndex};
use crate::registry::{Registry, shard_path};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct LocalDirRegistry {
    pub name: String,
    pub root: PathBuf,
    pub index_config: Option<IndexConfig>,
}

impl LocalDirRegistry {
    pub fn new(name: impl Into<String>, root: impl Into<PathBuf>) -> Self {
        let name = name.into();
        let root = root.into();
        let cfg_path = root.join("config.toml");
        let index_config = fs::read_to_string(&cfg_path)
            .ok()
            .and_then(|s| toml::from_str(&s).ok());
        Self {
            name,
            root,
            index_config,
        }
    }
}

impl Registry for LocalDirRegistry {
    fn name(&self) -> &str {
        &self.name
    }

    fn source_id(&self) -> String {
        format!("registry+{}", self.root.display())
    }

    fn archive_template(&self) -> Option<String> {
        self.index_config
            .as_ref()
            .and_then(|c| c.index.archive_url.clone())
    }

    fn lookup(&self, pkg_name: &str) -> Result<Vec<IndexRelease>> {
        let path = self.root.join(shard_path(pkg_name));
        if !path.exists() {
            return Ok(Vec::new());
        }
        let raw = fs::read_to_string(&path).map_err(|e| CraftError::io(&path, e))?;
        let index: PackageIndex = toml::from_str(&raw).map_err(|e| CraftError::Registry {
            registry: self.name.clone(),
            message: format!("failed to parse {}: {e}", path.display()),
        })?;
        Ok(index.releases)
    }

    fn refresh(&self, _offline: bool) -> Result<()> {
        if !Path::new(&self.root).exists() {
            return Err(CraftError::Registry {
                registry: self.name.clone(),
                message: format!("local registry path does not exist: {}", self.root.display()),
            });
        }
        Ok(())
    }
}
