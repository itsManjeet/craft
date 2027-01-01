use crate::error::{CraftError, Result};
use crate::manifest::FeatureValue;
use semver::Version;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub const LOCKFILE_NAME: &str = "Craft.lock";
pub const LOCKFILE_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Lockfile {
    pub version: u32,
    #[serde(default, rename = "package")]
    pub packages: Vec<LockedPackage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct LockedPackage {
    pub name: String,
    pub version: Version,
    /// e.g. `registry+local`, `git+https://...#<rev>`, `path+../foo`, `root`
    pub source: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<LockedSource>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub features: BTreeMap<String, FeatureValue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<String>,
    #[serde(
        default,
        rename = "build-dependencies",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub build_dependencies: Vec<String>,
    #[serde(
        default,
        rename = "host-dependencies",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub host_dependencies: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct LockedSource {
    pub kind: String,
    pub location: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

impl Lockfile {
    pub fn new(mut packages: Vec<LockedPackage>) -> Self {
        for pkg in &mut packages {
            pkg.dependencies.sort();
            pkg.dependencies.dedup();
            pkg.build_dependencies.sort();
            pkg.build_dependencies.dedup();
            pkg.host_dependencies.sort();
            pkg.host_dependencies.dedup();
        }
        packages.sort_by(|a, b| {
            (&a.name, &a.version, &a.source).cmp(&(&b.name, &b.version, &b.source))
        });
        Self {
            version: LOCKFILE_VERSION,
            packages,
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path).map_err(|e| CraftError::io(path, e))?;
        let lock: Self = toml::from_str(&raw).map_err(|source| CraftError::TomlParse {
            path: path.to_path_buf(),
            source,
        })?;
        if lock.version != LOCKFILE_VERSION {
            return Err(CraftError::lockfile(format!(
                "unsupported lockfile version {} (expected {LOCKFILE_VERSION})",
                lock.version
            )));
        }
        Ok(lock)
    }

    pub fn load_optional(root: &Path) -> Result<Option<Self>> {
        let path = root.join(LOCKFILE_NAME);
        if !path.exists() {
            return Ok(None);
        }
        Ok(Some(Self::load(&path)?))
    }

    pub fn to_toml_string(&self) -> Result<String> {
        Ok(toml::to_string_pretty(self)?)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let content = self.to_toml_string()?;
        fs::write(path, content).map_err(|e| CraftError::io(path, e))
    }

    pub fn pinned_version(&self, name: &str) -> Option<&Version> {
        self.packages
            .iter()
            .find(|p| p.name == name)
            .map(|p| &p.version)
    }

    pub fn ensure_matches(&self, existing: Option<&Self>) -> Result<()> {
        match existing {
            None => Err(CraftError::lockfile(format!(
                "`{LOCKFILE_NAME}` is missing; cannot run with --locked"
            ))),
            Some(old) if old != self => Err(CraftError::lockfile(format!(
                "`{LOCKFILE_NAME}` needs to be updated, but --locked was passed"
            ))),
            Some(_) => Ok(()),
        }
    }
}
