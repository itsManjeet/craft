use crate::cache::CacheDirs;
use crate::error::{CraftError, Result};
use crate::http::{HttpClient, fetch_with_etag};
use crate::registry::index::{IndexConfig, IndexRelease, PackageIndex};
use crate::registry::{Registry, shard_path};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

pub struct HttpSparseRegistry {
    name: String,
    base_url: String,
    cache_dir: PathBuf,
    http: Arc<dyn HttpClient>,
    offline: bool,
    index_config: RwLock<Option<IndexConfig>>,
}

impl HttpSparseRegistry {
    pub fn new(
        name: impl Into<String>,
        base_url: impl Into<String>,
        cache: &CacheDirs,
        http: Arc<dyn HttpClient>,
        offline: bool,
    ) -> Self {
        let name = name.into();
        let base_url = base_url.into().trim_end_matches('/').to_string();
        let cache_dir = cache.registry_dir(&name, &base_url);
        let cfg_path = cache_dir.join("config.toml");
        let index_config = fs::read_to_string(&cfg_path)
            .ok()
            .and_then(|s| toml::from_str(&s).ok());
        Self {
            name,
            base_url,
            cache_dir,
            http,
            offline,
            index_config: RwLock::new(index_config),
        }
    }
}

impl Registry for HttpSparseRegistry {
    fn name(&self) -> &str {
        &self.name
    }

    fn source_id(&self) -> String {
        format!("sparse+{}", self.base_url)
    }

    fn archive_template(&self) -> Option<String> {
        self.index_config
            .read()
            .expect("registry lock poisoned")
            .as_ref()
            .and_then(|c| c.index.archive_url.clone())
    }

    fn lookup(&self, pkg_name: &str) -> Result<Vec<IndexRelease>> {
        let rel = shard_path(pkg_name);
        let local_path = self.cache_dir.join(&rel);

        if !self.offline {
            let url = format!("{}/{}", self.base_url, rel.to_string_lossy().replace('\\', "/"));
            if let Err(err) = fetch_with_etag(self.http.as_ref(), &url, &local_path) {
                if !local_path.exists() {
                    return Err(CraftError::Registry {
                        registry: self.name.clone(),
                        message: format!("failed to fetch index entry `{pkg_name}`: {err}"),
                    });
                }
            }
        }

        if !local_path.exists() {
            return Ok(Vec::new());
        }

        let raw = fs::read_to_string(&local_path).map_err(|e| CraftError::io(&local_path, e))?;
        let index: PackageIndex = toml::from_str(&raw).map_err(|e| CraftError::Registry {
            registry: self.name.clone(),
            message: format!("failed to parse {}: {e}", local_path.display()),
        })?;
        Ok(index.releases)
    }

    fn refresh(&self, offline: bool) -> Result<()> {
        if offline {
            return Ok(());
        }
        let url = format!("{}/config.toml", self.base_url);
        let dest = self.cache_dir.join("config.toml");
        if fetch_with_etag(self.http.as_ref(), &url, &dest).is_ok() && dest.exists() {
            if let Ok(raw) = fs::read_to_string(&dest) {
                if let Ok(cfg) = toml::from_str::<IndexConfig>(&raw) {
                    *self.index_config.write().expect("registry lock poisoned") = Some(cfg);
                }
            }
        }
        Ok(())
    }
}
