use crate::error::{CraftError, Result};
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

pub const MANIFEST_NAME: &str = "Craft.toml";

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    #[serde(default)]
    pub package: Option<PackageMeta>,
    #[serde(default)]
    pub workspace: Option<WorkspaceConfig>,
    #[serde(default)]
    pub dependencies: BTreeMap<String, DependencySpec>,
    #[serde(default, rename = "build-dependencies")]
    pub build_dependencies: BTreeMap<String, DependencySpec>,
    #[serde(default, rename = "host-dependencies")]
    pub host_dependencies: BTreeMap<String, DependencySpec>,
    #[serde(default)]
    pub features: BTreeMap<String, FeatureSpec>,
    /// Root-only overrides to break transitive diamond feature conflicts.
    #[serde(default, rename = "feature-overrides")]
    pub feature_overrides: BTreeMap<String, BTreeMap<String, FeatureValue>>,
    #[serde(default)]
    pub build: BuildConfig,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceConfig {
    #[serde(default)]
    pub members: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
    #[serde(default, rename = "default-members")]
    pub default_members: Vec<String>,
    #[serde(default)]
    pub dependencies: BTreeMap<String, DependencySpec>,
    #[serde(default, rename = "feature-overrides")]
    pub feature_overrides: BTreeMap<String, BTreeMap<String, FeatureValue>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PackageMeta {
    pub name: String,
    pub version: Version,
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub repository: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum DependencySpec {
    Simple(VersionReq),
    Detailed(DetailedDep),
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DetailedDep {
    #[serde(default)]
    pub version: Option<VersionReq>,
    #[serde(default)]
    pub path: Option<PathBuf>,
    #[serde(default)]
    pub git: Option<String>,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub registry: Option<String>,
    #[serde(default)]
    pub workspace: bool,
    #[serde(default)]
    pub optional: bool,
    #[serde(default = "default_true", rename = "default-features")]
    pub default_features: bool,
    #[serde(default)]
    pub features: Vec<String>,
}

fn default_true() -> bool {
    true
}

impl DependencySpec {
    pub fn is_optional(&self) -> bool {
        match self {
            Self::Simple(_) => false,
            Self::Detailed(d) => d.optional,
        }
    }

    pub fn default_features(&self) -> bool {
        match self {
            Self::Simple(_) => true,
            Self::Detailed(d) => d.default_features,
        }
    }

    pub fn features(&self) -> &[String] {
        match self {
            Self::Simple(_) => &[],
            Self::Detailed(d) => &d.features,
        }
    }

    pub fn version_req(&self) -> Option<&VersionReq> {
        match self {
            Self::Simple(v) => Some(v),
            Self::Detailed(d) => d.version.as_ref(),
        }
    }

    pub fn as_detailed(&self) -> DetailedDep {
        match self {
            Self::Simple(v) => DetailedDep {
                version: Some(v.clone()),
                path: None,
                git: None,
                tag: None,
                commit: None,
                branch: None,
                registry: None,
                workspace: false,
                optional: false,
                default_features: true,
                features: Vec::new(),
            },
            Self::Detailed(d) => d.clone(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BuildConfig {
    #[serde(default)]
    pub adapter: AdapterKind,
    #[serde(default)]
    pub configure: Vec<String>,
    #[serde(default)]
    pub build: Vec<String>,
    #[serde(default)]
    pub install: Vec<String>,
    #[serde(default)]
    pub check: bool,
    #[serde(default)]
    pub out_of_tree: Option<bool>,
    #[serde(default)]
    pub subdir: Option<PathBuf>,
    #[serde(default)]
    pub script: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub sources: Vec<SourceSpec>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AdapterKind {
    #[default]
    Auto,
    Meson,
    Cmake,
    Autotools,
    Make,
    Cargo,
    Go,
    Script,
}

impl fmt::Display for AdapterKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Auto => "auto",
            Self::Meson => "meson",
            Self::Cmake => "cmake",
            Self::Autotools => "autotools",
            Self::Make => "make",
            Self::Cargo => "cargo",
            Self::Go => "go",
            Self::Script => "script",
        };
        f.write_str(s)
    }
}

impl AdapterKind {
    pub fn parse(s: &str) -> Result<Self> {
        match s.to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "meson" => Ok(Self::Meson),
            "cmake" => Ok(Self::Cmake),
            "autotools" => Ok(Self::Autotools),
            "make" => Ok(Self::Make),
            "cargo" => Ok(Self::Cargo),
            "go" => Ok(Self::Go),
            "script" => Ok(Self::Script),
            other => Err(CraftError::manifest(format!(
                "unknown adapter `{other}` (expected auto, meson, cmake, autotools, make, cargo, go, or script)"
            ))),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SourceSpec {
    #[serde(default)]
    pub uri: Option<String>,
    #[serde(default)]
    pub git: Option<String>,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub path: Option<PathBuf>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub noextract: bool,
    #[serde(default)]
    pub patch: bool,
    #[serde(default)]
    pub strip: Option<usize>,
    #[serde(default)]
    pub dest: Option<PathBuf>,
}

impl SourceSpec {
    pub fn origin_count(&self) -> usize {
        usize::from(self.uri.is_some())
            + usize::from(self.git.is_some())
            + usize::from(self.path.is_some())
    }

    pub fn git_ref_count(&self) -> usize {
        usize::from(self.tag.is_some())
            + usize::from(self.commit.is_some())
            + usize::from(self.branch.is_some())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(untagged)]
pub enum FeatureValue {
    Bool(bool),
    Str(String),
}

impl FeatureValue {
    pub fn is_enabled(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            Self::Str(s) => !matches!(s.as_str(), "none" | "false" | "off" | ""),
        }
    }

    pub fn as_token(&self) -> String {
        match self {
            Self::Bool(b) => b.to_string(),
            Self::Str(s) => s.clone(),
        }
    }
}

impl fmt::Display for FeatureValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool(b) => write!(f, "{b}"),
            Self::Str(s) => f.write_str(s),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum FeatureSpec {
    Bool(bool),
    Value(String),
    Detailed(FeatureDetail),
}

impl FeatureSpec {
    pub fn default_value(&self) -> FeatureValue {
        match self {
            Self::Bool(b) => FeatureValue::Bool(*b),
            Self::Value(s) => FeatureValue::Str(s.clone()),
            Self::Detailed(d) => d.default.clone(),
        }
    }

    pub fn as_detail(&self) -> Option<&FeatureDetail> {
        match self {
            Self::Detailed(d) => Some(d),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum FeatureDeps {
    List(Vec<String>),
    ByValue(BTreeMap<String, Vec<String>>),
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FeatureDetail {
    pub default: FeatureValue,
    #[serde(default)]
    pub values: Vec<String>,
    #[serde(default)]
    pub option: Vec<String>,
    #[serde(default)]
    pub disabled_option: Vec<String>,
    #[serde(default)]
    pub adapters: BTreeMap<AdapterKind, Vec<String>>,
    #[serde(default)]
    pub depends: Option<FeatureDeps>,
    #[serde(default)]
    pub cflags: Vec<String>,
    #[serde(default)]
    pub ldflags: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

impl Manifest {
    pub fn load(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path).map_err(|e| CraftError::io(path, e))?;
        let manifest: Self = toml::from_str(&raw).map_err(|source| CraftError::TomlParse {
            path: path.to_path_buf(),
            source,
        })?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn load_from_dir(dir: &Path) -> Result<(PathBuf, Self)> {
        let path = dir.join(MANIFEST_NAME);
        let manifest = Self::load(&path)?;
        Ok((path, manifest))
    }

    pub fn is_virtual_workspace(&self) -> bool {
        self.package.is_none() && self.workspace.is_some()
    }

    pub fn has_workspace(&self) -> bool {
        self.workspace.is_some()
    }

    pub fn package_meta(&self) -> Result<&PackageMeta> {
        self.package.as_ref().ok_or_else(|| {
            CraftError::manifest("manifest is a virtual workspace and has no `[package]` section")
        })
    }

    pub fn validate(&self) -> Result<()> {
        if self.package.is_none() && self.workspace.is_none() {
            return Err(CraftError::manifest(
                "manifest must define `[package]`, `[workspace]`, or both",
            ));
        }

        if let Some(ref pkg) = self.package {
            let name = pkg.name.trim();
            if name.is_empty() {
                return Err(CraftError::manifest("package.name must not be empty"));
            }
            if !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            {
                return Err(CraftError::manifest(format!(
                    "package.name `{name}` contains invalid characters"
                )));
            }
        }

        if let Some(ref ws) = self.workspace {
            validate_dep_map("workspace.dependencies", &ws.dependencies, false)?;
        }

        for (idx, src) in self.build.sources.iter().enumerate() {
            if src.origin_count() != 1 {
                return Err(CraftError::manifest(format!(
                    "build.sources[{idx}] must specify exactly one of `uri`, `git`, or `path`"
                )));
            }
            if src.git_ref_count() > 1 {
                return Err(CraftError::manifest(format!(
                    "build.sources[{idx}] must specify at most one of `tag`, `commit`, or `branch`"
                )));
            }
            if src.patch && src.git.is_some() {
                return Err(CraftError::manifest(format!(
                    "build.sources[{idx}] cannot set `patch = true` on a git source"
                )));
            }
            if src.git.is_none() && src.git_ref_count() > 0 {
                return Err(CraftError::manifest(format!(
                    "build.sources[{idx}] specifies tag/commit/branch without `git`"
                )));
            }
            if let Some(ref sha) = src.sha256 {
                validate_sha256(sha, &format!("build.sources[{idx}].sha256"))?;
            }
        }

        if self.build.adapter == AdapterKind::Script
            && self
                .build
                .script
                .as_deref()
                .map(str::trim)
                .is_none_or(str::is_empty)
        {
            return Err(CraftError::manifest(
                "build.adapter = \"script\" requires a non-empty `build.script`",
            ));
        }

        for (section, deps) in [
            ("dependencies", &self.dependencies),
            ("build-dependencies", &self.build_dependencies),
            ("host-dependencies", &self.host_dependencies),
        ] {
            validate_dep_map(section, deps, true)?;
        }

        for (feat_name, spec) in &self.features {
            if let FeatureSpec::Detailed(detail) = spec {
                if !detail.values.is_empty() {
                    if let FeatureValue::Str(ref s) = detail.default {
                        if !detail.values.contains(s) {
                            return Err(CraftError::manifest(format!(
                                "features.{feat_name}.default `{s}` is not in allowed values {:?}",
                                detail.values
                            )));
                        }
                    }
                    if let Some(FeatureDeps::ByValue(ref map)) = detail.depends {
                        for key in map.keys() {
                            if !detail.values.contains(key) {
                                return Err(CraftError::manifest(format!(
                                    "features.{feat_name}.depends key `{key}` is not in allowed values {:?}",
                                    detail.values
                                )));
                            }
                        }
                    }
                }
            }
        }

        Ok(())
    }

    pub fn scaffold_workspace() -> String {
        String::from(
            "[workspace]\nmembers = [\n    # \"packages/*\",\n]\nexclude = []\n\n[workspace.dependencies]\n\n[workspace.feature-overrides]\n",
        )
    }

    pub fn scaffold(name: &str, adapter: AdapterKind) -> String {
        let build_block = match adapter {
            AdapterKind::Auto => String::from(
                "[build]\nadapter = \"auto\"\n# sources = [\n#     { uri = \"https://example.com/pkg-0.1.0.tar.xz\", sha256 = \"...\" },\n#     { path = \"patches/0001-fix.patch\", patch = true },\n# ]\n",
            ),
            AdapterKind::Script => String::from(
                "[build]\nadapter = \"script\"\nscript = \"\"\"\necho \"Building $CRAFT_TARGET_TRIPLE\"\nmkdir -p \"$CRAFT_STAGING_DIR/usr/bin\"\n\"\"\"\n",
            ),
            other => format!("[build]\nadapter = \"{other}\"\n"),
        };

        format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nabout = \"\"\n\n[dependencies]\n\n[build-dependencies]\n\n[host-dependencies]\n\n[features]\n\n{build_block}"
        )
    }
}

fn validate_dep_map(
    section: &str,
    deps: &BTreeMap<String, DependencySpec>,
    allow_workspace_inherit: bool,
) -> Result<()> {
    for (dep_name, spec) in deps {
        if let DependencySpec::Detailed(d) = spec {
            let has_path = d.path.is_some();
            let has_git = d.git.is_some();
            let ref_count = usize::from(d.tag.is_some())
                + usize::from(d.commit.is_some())
                + usize::from(d.branch.is_some());

            if d.workspace {
                if !allow_workspace_inherit {
                    return Err(CraftError::manifest(format!(
                        "{section}.{dep_name} cannot use `workspace = true` inside `[workspace.dependencies]`"
                    )));
                }
                if has_path
                    || has_git
                    || d.version.is_some()
                    || ref_count > 0
                    || d.registry.is_some()
                {
                    return Err(CraftError::manifest(format!(
                        "{section}.{dep_name} with `workspace = true` cannot also specify `version`, `path`, `git`, `tag`, `commit`, `branch`, or `registry`"
                    )));
                }
                continue;
            }

            if has_path && has_git {
                return Err(CraftError::manifest(format!(
                    "{section}.{dep_name} cannot specify both `path` and `git`"
                )));
            }
            if ref_count > 1 {
                return Err(CraftError::manifest(format!(
                    "{section}.{dep_name} must specify at most one of `tag`, `commit`, or `branch`"
                )));
            }
            if !has_path && !has_git && d.version.is_none() {
                return Err(CraftError::manifest(format!(
                    "{section}.{dep_name} must specify `version`, `path`, or `git`"
                )));
            }
        }
    }
    Ok(())
}

fn validate_sha256(s: &str, ctx: &str) -> Result<()> {
    if s.len() != 64 || !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(CraftError::manifest(format!(
            "{ctx} must be a 64-character hex SHA-256 digest"
        )));
    }
    Ok(())
}
