use crate::manifest::{
    BuildConfig, DependencySpec, FeatureSpec, Manifest, PackageMeta, SourceSpec,
};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct IndexConfig {
    pub index: IndexMeta,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct IndexMeta {
    #[serde(default = "default_format")]
    pub format: u32,
    #[serde(default)]
    pub archive_url: Option<String>,
}

fn default_format() -> u32 {
    1
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct PackageIndex {
    #[serde(default)]
    pub releases: Vec<IndexRelease>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct IndexRelease {
    pub name: String,
    pub version: Version,
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub yanked: bool,
    #[serde(default)]
    pub dependencies: BTreeMap<String, DependencySpec>,
    #[serde(default, rename = "build-dependencies")]
    pub build_dependencies: BTreeMap<String, DependencySpec>,
    #[serde(default, rename = "host-dependencies")]
    pub host_dependencies: BTreeMap<String, DependencySpec>,
    #[serde(default)]
    pub features: BTreeMap<String, FeatureSpec>,
    #[serde(default)]
    pub build: BuildConfig,
    /// Optional shorthand when a release only overrides `sources` without `[build]`.
    #[serde(default)]
    pub sources: Vec<SourceSpec>,
}

impl IndexRelease {
    pub fn to_manifest(&self, archive_template: Option<&str>) -> Manifest {
        let mut build = self.build.clone();
        if build.sources.is_empty() {
            if !self.sources.is_empty() {
                build.sources = self.sources.clone();
            } else if let Some(tpl) = archive_template {
                let uri = tpl
                    .replace("{name}", &self.name)
                    .replace("{version}", &self.version.to_string());
                build.sources.push(SourceSpec {
                    uri: Some(uri),
                    git: None,
                    tag: None,
                    commit: None,
                    branch: None,
                    path: None,
                    sha256: None,
                    noextract: false,
                    patch: false,
                    strip: None,
                    dest: None,
                });
            }
        }

        Manifest {
            package: Some(PackageMeta {
                name: self.name.clone(),
                version: self.version.clone(),
                about: self.about.clone(),
                license: None,
                homepage: None,
                repository: None,
            }),
            workspace: None,
            dependencies: self.dependencies.clone(),
            build_dependencies: self.build_dependencies.clone(),
            host_dependencies: self.host_dependencies.clone(),
            features: self.features.clone(),
            feature_overrides: BTreeMap::new(),
            build,
        }
    }
}
