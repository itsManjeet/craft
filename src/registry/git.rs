use crate::cache::CacheDirs;
use crate::error::{CraftError, Result};
use crate::process::{CmdSpec, run};
use crate::registry::Registry;
use crate::registry::index::IndexRelease;
use crate::registry::local::LocalDirRegistry;
use std::fs;
use std::path::PathBuf;
use std::sync::RwLock;

pub struct GitRegistry {
    name: String,
    url: String,
    branch: Option<String>,
    checkout_dir: PathBuf,
    inner: RwLock<LocalDirRegistry>,
}

impl GitRegistry {
    pub fn new(
        name: impl Into<String>,
        url: impl Into<String>,
        branch: Option<String>,
        cache: &CacheDirs,
    ) -> Self {
        let name = name.into();
        let url = url.into();
        let checkout_dir = cache.registry_dir(&name, &url);
        let inner = LocalDirRegistry::new(name.clone(), checkout_dir.clone());
        Self {
            name,
            url,
            branch,
            checkout_dir,
            inner: RwLock::new(inner),
        }
    }
}

impl Registry for GitRegistry {
    fn name(&self) -> &str {
        &self.name
    }

    fn source_id(&self) -> String {
        format!("registry+{}", self.url)
    }

    fn archive_template(&self) -> Option<String> {
        self.inner
            .read()
            .expect("registry lock poisoned")
            .archive_template()
    }

    fn lookup(&self, pkg_name: &str) -> Result<Vec<IndexRelease>> {
        self.inner
            .read()
            .expect("registry lock poisoned")
            .lookup(pkg_name)
    }

    fn refresh(&self, offline: bool) -> Result<()> {
        if self.checkout_dir.join(".git").exists() {
            if !offline {
                run(&CmdSpec::new("git")
                    .arg("-C")
                    .arg(self.checkout_dir.to_string_lossy().into_owned())
                    .arg("pull")
                    .arg("--ff-only"))
                .map_err(|e| CraftError::Registry {
                    registry: self.name.clone(),
                    message: format!("git pull failed: {e}"),
                })?;
            }
        } else {
            if offline {
                return Err(CraftError::Registry {
                    registry: self.name.clone(),
                    message: "registry not cached locally and --offline was passed".to_string(),
                });
            }
            if let Some(parent) = self.checkout_dir.parent() {
                fs::create_dir_all(parent).map_err(|e| CraftError::io(parent, e))?;
            }
            let mut cmd = CmdSpec::new("git").arg("clone").arg("--depth").arg("1");
            if let Some(ref br) = self.branch {
                cmd = cmd.arg("--branch").arg(br);
            }
            cmd = cmd
                .arg(&self.url)
                .arg(self.checkout_dir.to_string_lossy().into_owned());
            run(&cmd).map_err(|e| CraftError::Registry {
                registry: self.name.clone(),
                message: format!("git clone failed: {e}"),
            })?;
        }

        let refreshed = LocalDirRegistry::new(self.name.clone(), self.checkout_dir.clone());
        *self.inner.write().expect("registry lock poisoned") = refreshed;
        Ok(())
    }
}
