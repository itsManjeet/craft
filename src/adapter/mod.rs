pub mod autotools;
pub mod cargo;
pub mod cmake;
pub mod go;
pub mod make;
pub mod meson;
pub mod script;

use crate::error::{CraftError, Result};
use crate::manifest::{AdapterKind, BuildConfig, FeatureValue};
use crate::target::TargetProfile;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub struct BuildContext<'a> {
    pub package_name: &'a str,
    pub source_dir: &'a Path,
    pub build_dir: &'a Path,
    pub staging_dir: &'a Path,
    pub host_prefix: &'a Path,
    pub target_sysroot: &'a Path,
    pub profile: &'a TargetProfile,
    pub is_host_build: bool,
    pub jobs: usize,
    pub offline: bool,
    pub config: &'a BuildConfig,
    pub feature_args: &'a [String],
    pub env: &'a BTreeMap<String, String>,
}

impl<'a> BuildContext<'a> {
    pub fn is_cross_build(&self) -> bool {
        !self.is_host_build && self.profile.is_cross
    }

    pub fn effective_source_dir(&self) -> PathBuf {
        match self.config.subdir {
            Some(ref sub) => self.source_dir.join(sub),
            None => self.source_dir.to_path_buf(),
        }
    }

    pub fn work_dir(&self, default_out_of_tree: bool) -> PathBuf {
        if self.config.out_of_tree.unwrap_or(default_out_of_tree) {
            self.build_dir.to_path_buf()
        } else {
            self.effective_source_dir()
        }
    }
}

pub trait Adapter: Send + Sync {
    fn kind(&self) -> AdapterKind;

    fn default_out_of_tree(&self) -> bool {
        false
    }

    fn feature_args(&self, _name: &str, _value: &FeatureValue) -> Vec<String> {
        Vec::new()
    }

    fn run(&self, ctx: &BuildContext<'_>) -> Result<()>;
}

pub fn get_adapter(kind: AdapterKind) -> Result<Box<dyn Adapter>> {
    match kind {
        AdapterKind::Meson => Ok(Box::new(meson::MesonAdapter)),
        AdapterKind::Cmake => Ok(Box::new(cmake::CMakeAdapter)),
        AdapterKind::Autotools => Ok(Box::new(autotools::AutotoolsAdapter)),
        AdapterKind::Make => Ok(Box::new(make::MakeAdapter)),
        AdapterKind::Cargo => Ok(Box::new(cargo::CargoAdapter)),
        AdapterKind::Go => Ok(Box::new(go::GoAdapter)),
        AdapterKind::Script => Ok(Box::new(script::ScriptAdapter)),
        AdapterKind::Auto => Err(CraftError::manifest(
            "adapter `auto` must be resolved against a source directory first",
        )),
    }
}

/// Resolves `AdapterKind::Auto` by inspecting marker files in priority order:
/// 1. `meson.build`
/// 2. `CMakeLists.txt`
/// 3. `configure` or `configure.ac`
/// 4. `Cargo.toml`
/// 5. `go.mod`
/// 6. `Makefile` / `makefile` / `GNUmakefile`
pub fn autodetect(source_dir: &Path) -> Result<AdapterKind> {
    if source_dir.join("meson.build").exists() {
        return Ok(AdapterKind::Meson);
    }
    if source_dir.join("CMakeLists.txt").exists() {
        return Ok(AdapterKind::Cmake);
    }
    if source_dir.join("configure").exists() || source_dir.join("configure.ac").exists() {
        return Ok(AdapterKind::Autotools);
    }
    if source_dir.join("Cargo.toml").exists() {
        return Ok(AdapterKind::Cargo);
    }
    if source_dir.join("go.mod").exists() {
        return Ok(AdapterKind::Go);
    }
    if source_dir.join("Makefile").exists()
        || source_dir.join("makefile").exists()
        || source_dir.join("GNUmakefile").exists()
    {
        return Ok(AdapterKind::Make);
    }
    Err(CraftError::source(format!(
        "could not autodetect build system in `{}`; set `[build] adapter = \"script\"` in Craft.toml",
        source_dir.display()
    )))
}

pub fn resolve_adapter(configured: AdapterKind, source_dir: &Path) -> Result<Box<dyn Adapter>> {
    let kind = if configured == AdapterKind::Auto {
        autodetect(source_dir)?
    } else {
        configured
    };
    get_adapter(kind)
}
