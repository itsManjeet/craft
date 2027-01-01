use crate::cache::CacheDirs;
use crate::error::{CraftError, Result};
use crate::features::{
    FeatureOrigin, FeatureRequest, ResolvedFeatures, apply_defaults, parse_feature_assignment,
};
use crate::lockfile::{LockedPackage, LockedSource, Lockfile};
use crate::manifest::{DependencySpec, FeatureValue, Manifest};
use crate::registry::RegistrySet;
use crate::source::{checkout_git_rev, fetch_git_mirror, resolve_git_rev};
use crate::target::Platform;
use crate::workspace::Workspace;
use semver::Version;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DepKind {
    Runtime,
    Build,
    Host,
}

impl DepKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Runtime => "runtime",
            Self::Build => "build",
            Self::Host => "host",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeKey {
    pub name: String,
    pub version: Version,
    pub platform: Platform,
}

#[derive(Debug, Clone)]
pub struct ResolvedEdge {
    pub kind: DepKind,
    pub target: NodeKey,
}

#[derive(Debug, Clone)]
pub struct ResolvedNode {
    pub key: NodeKey,
    pub manifest: Manifest,
    /// Directory containing the manifest (for resolving relative `path` sources).
    pub manifest_dir: PathBuf,
    /// Human-readable origin identifier (`root`, `workspace`, `path+...`, `git+...#<rev>`, `registry+...`).
    pub source_id: String,
    /// Populated by `fetch` / `build` once sources are resolved.
    pub locked_sources: Vec<LockedSource>,
    pub features: ResolvedFeatures,
    pub edges: Vec<ResolvedEdge>,
    pub is_root: bool,
    pub is_local_dir_source: bool,
}

#[derive(Debug, Clone)]
pub struct ResolveGraph {
    pub roots: Vec<NodeKey>,
    pub host_triple: String,
    pub target_triple: String,
    pub is_cross: bool,
    pub nodes: BTreeMap<NodeKey, ResolvedNode>,
}

impl ResolveGraph {
    pub fn is_cross(&self) -> bool {
        self.is_cross
    }

    pub fn is_root(&self, key: &NodeKey) -> bool {
        self.roots.contains(key)
    }

    /// Returns nodes in topological build order (dependencies before dependents).
    pub fn topo_order(&self) -> Result<Vec<NodeKey>> {
        let mut state: BTreeMap<&NodeKey, u8> = BTreeMap::new(); // 0=unvisited, 1=visiting, 2=done
        let mut order = Vec::with_capacity(self.nodes.len());
        let mut stack = Vec::new();

        for key in self.nodes.keys() {
            if state.get(key).copied().unwrap_or(0) == 0 {
                self.dfs_topo(key, &mut state, &mut stack, &mut order)?;
            }
        }
        Ok(order)
    }

    fn dfs_topo<'a>(
        &'a self,
        key: &'a NodeKey,
        state: &mut BTreeMap<&'a NodeKey, u8>,
        stack: &mut Vec<String>,
        order: &mut Vec<NodeKey>,
    ) -> Result<()> {
        state.insert(key, 1);
        stack.push(format!("{}@{}", key.name, key.version));
        if let Some(node) = self.nodes.get(key) {
            for edge in &node.edges {
                match state.get(&edge.target).copied().unwrap_or(0) {
                    0 => self.dfs_topo(&edge.target, state, stack, order)?,
                    1 => {
                        stack.push(format!("{}@{}", edge.target.name, edge.target.version));
                        return Err(CraftError::resolve(format!(
                            "dependency cycle detected: {}",
                            stack.join(" -> ")
                        )));
                    }
                    _ => {}
                }
            }
        }
        stack.pop();
        state.insert(key, 2);
        order.push(key.clone());
        Ok(())
    }

    pub fn to_lockfile(&self) -> Lockfile {
        // Merge host/target duplicates of the same (name, version, source) deterministically.
        let mut by_pkg: BTreeMap<(String, Version, String), LockedPackage> = BTreeMap::new();
        for node in self.nodes.values() {
            let key = (
                node.key.name.clone(),
                node.key.version.clone(),
                node.source_id.clone(),
            );
            let entry = by_pkg.entry(key).or_insert_with(|| LockedPackage {
                name: node.key.name.clone(),
                version: node.key.version.clone(),
                source: node.source_id.clone(),
                sources: node.locked_sources.clone(),
                features: node.features.values.clone(),
                dependencies: Vec::new(),
                build_dependencies: Vec::new(),
                host_dependencies: Vec::new(),
            });
            for edge in &node.edges {
                let dep_label = format!("{} {}", edge.target.name, edge.target.version);
                match edge.kind {
                    DepKind::Runtime => entry.dependencies.push(dep_label),
                    DepKind::Build => entry.build_dependencies.push(dep_label),
                    DepKind::Host => entry.host_dependencies.push(dep_label),
                }
            }
        }
        Lockfile::new(by_pkg.into_values().collect())
    }
}

pub struct ResolveOptions<'a> {
    pub root_dir: &'a Path,
    pub host_triple: &'a str,
    pub target_triple: &'a str,
    pub cli_features: &'a [String],
    pub no_default_features: bool,
    pub registries: &'a RegistrySet,
    pub cache: &'a CacheDirs,
    pub lockfile: Option<&'a Lockfile>,
    pub offline: bool,
}

/// Resolves a single root manifest (standalone or workspace member).
pub fn resolve(root_manifest: &Manifest, opts: &ResolveOptions<'_>) -> Result<ResolveGraph> {
    resolve_workspace(&[(root_manifest, opts.root_dir)], None, opts)
}

/// Resolves one or more root manifests together into a single shared dual-platform DAG.
pub fn resolve_workspace(
    roots: &[(&Manifest, &Path)],
    workspace: Option<&Workspace>,
    opts: &ResolveOptions<'_>,
) -> Result<ResolveGraph> {
    if roots.is_empty() {
        return Err(CraftError::resolve("no root packages to resolve"));
    }

    let is_cross = opts.host_triple != opts.target_triple;
    let root_platform = if is_cross {
        Platform::Target(opts.target_triple.to_string())
    } else {
        Platform::Host
    };

    // Merge workspace-level and root-level `[feature-overrides]`.
    let mut feature_overrides: BTreeMap<String, BTreeMap<String, FeatureValue>> = workspace
        .map(Workspace::feature_overrides)
        .unwrap_or_default();
    for (m, _) in roots {
        for (pkg, feats) in &m.feature_overrides {
            let entry = feature_overrides.entry(pkg.clone()).or_default();
            for (k, v) in feats {
                entry.insert(k.clone(), v.clone());
            }
        }
    }

    let mut nodes: BTreeMap<NodeKey, ResolvedNode> = BTreeMap::new();
    let mut root_keys = Vec::with_capacity(roots.len());
    let mut queue: VecDeque<NodeKey> = VecDeque::new();
    let mut selected_versions: BTreeMap<(String, Platform), Version> = BTreeMap::new();

    for (raw_manifest, dir) in roots {
        let manifest = match workspace {
            Some(ws) => ws.inherit_manifest(raw_manifest, dir)?,
            None => (*raw_manifest).clone(),
        };
        let pkg = manifest.package_meta()?;
        let root_key = NodeKey {
            name: pkg.name.clone(),
            version: pkg.version.clone(),
            platform: root_platform.clone(),
        };

        let mut root_features = ResolvedFeatures::default();
        apply_defaults(
            &mut root_features,
            &manifest.features,
            !opts.no_default_features,
            &pkg.name,
        )?;
        if let Some(ov) = feature_overrides.get(&pkg.name) {
            for (fname, fval) in ov {
                root_features.apply(FeatureRequest {
                    name: fname.clone(),
                    value: fval.clone(),
                    origin: FeatureOrigin::RootOverride,
                    requester: "root [feature-overrides]".to_string(),
                })?;
            }
        }
        for raw in opts.cli_features {
            let (fname, fval) = parse_feature_assignment(raw)?;
            root_features.apply(FeatureRequest {
                name: fname,
                value: fval,
                origin: FeatureOrigin::RootOverride,
                requester: "CLI --features".to_string(),
            })?;
        }
        root_features.validate_against(&pkg.name, &manifest.features)?;

        let is_local_dir_source = manifest.build.sources.is_empty();
        let source_id = if workspace.is_some_and(Workspace::is_real_workspace) {
            "workspace".to_string()
        } else {
            "root".to_string()
        };

        selected_versions.insert(
            (root_key.name.clone(), root_key.platform.clone()),
            root_key.version.clone(),
        );
        nodes.insert(
            root_key.clone(),
            ResolvedNode {
                key: root_key.clone(),
                manifest,
                manifest_dir: dir.to_path_buf(),
                source_id,
                locked_sources: Vec::new(),
                features: root_features,
                edges: Vec::new(),
                is_root: true,
                is_local_dir_source,
            },
        );
        root_keys.push(root_key.clone());
        queue.push_back(root_key);
    }

    while let Some(cur_key) = queue.pop_front() {
        let cur_node = nodes.get(&cur_key).expect("queued node must exist").clone();
        let (activated_optional, forwarded_features) =
            collect_feature_dep_activations(&cur_node.manifest, &cur_node.features)?;

        let mut new_edges = Vec::new();
        let sections = [
            (DepKind::Runtime, &cur_node.manifest.dependencies),
            (DepKind::Build, &cur_node.manifest.build_dependencies),
            (DepKind::Host, &cur_node.manifest.host_dependencies),
        ];

        for (kind, deps) in sections {
            for (dep_name, dep_spec) in deps {
                if dep_spec.is_optional() && !activated_optional.contains(dep_name) {
                    continue;
                }

                let dep_platform = transition_platform(&cur_key.platform, kind, is_cross);
                let (manifest, manifest_dir, source_id, is_local_dir) =
                    load_dependency(dep_name, dep_spec, &cur_node.manifest_dir, workspace, opts)?;
                let dep_pkg = manifest.package_meta()?;

                // Version conflict check per (name, platform).
                if let Some(existing_ver) =
                    selected_versions.get(&(dep_name.clone(), dep_platform.clone()))
                {
                    if let Some(req) = dep_spec.version_req() {
                        if !req.matches(existing_ver) {
                            return Err(CraftError::resolve(format!(
                                "version conflict for `{dep_name}` ({dep_platform}): already selected {existing_ver}, but `{}` requires `{req}`",
                                cur_key.name
                            )));
                        }
                    }
                    if existing_ver != &dep_pkg.version {
                        return Err(CraftError::resolve(format!(
                            "version conflict for `{dep_name}` ({dep_platform}): already selected {existing_ver}, resolved {}",
                            dep_pkg.version
                        )));
                    }
                } else {
                    selected_versions.insert(
                        (dep_name.clone(), dep_platform.clone()),
                        dep_pkg.version.clone(),
                    );
                }

                let dep_key = NodeKey {
                    name: dep_pkg.name.clone(),
                    version: dep_pkg.version.clone(),
                    platform: dep_platform,
                };

                let mut requests = Vec::new();
                for raw_feat in dep_spec.features() {
                    let (fname, fval) = parse_feature_assignment(raw_feat)?;
                    requests.push(FeatureRequest {
                        name: fname,
                        value: fval,
                        origin: FeatureOrigin::Explicit,
                        requester: format!("{}@{}", cur_key.name, cur_key.version),
                    });
                }
                if let Some(extra) = forwarded_features.get(dep_name) {
                    for (fname, fval) in extra {
                        requests.push(FeatureRequest {
                            name: fname.clone(),
                            value: fval.clone(),
                            origin: FeatureOrigin::Explicit,
                            requester: format!("{}@{} (feature)", cur_key.name, cur_key.version),
                        });
                    }
                }
                if let Some(ov) = feature_overrides.get(dep_name) {
                    for (fname, fval) in ov {
                        requests.push(FeatureRequest {
                            name: fname.clone(),
                            value: fval.clone(),
                            origin: FeatureOrigin::RootOverride,
                            requester: "root [feature-overrides]".to_string(),
                        });
                    }
                }

                let needs_requeue = if let Some(existing_node) = nodes.get_mut(&dep_key) {
                    let before = existing_node.features.values.clone();
                    for req in requests {
                        existing_node.features.apply(req)?;
                    }
                    existing_node
                        .features
                        .validate_against(&dep_key.name, &existing_node.manifest.features)?;
                    existing_node.features.values != before
                } else {
                    let mut dep_features = ResolvedFeatures::default();
                    apply_defaults(
                        &mut dep_features,
                        &manifest.features,
                        dep_spec.default_features(),
                        &dep_key.name,
                    )?;
                    for req in requests {
                        dep_features.apply(req)?;
                    }
                    dep_features.validate_against(&dep_key.name, &manifest.features)?;

                    nodes.insert(
                        dep_key.clone(),
                        ResolvedNode {
                            key: dep_key.clone(),
                            manifest,
                            manifest_dir,
                            source_id,
                            locked_sources: Vec::new(),
                            features: dep_features,
                            edges: Vec::new(),
                            is_root: false,
                            is_local_dir_source: is_local_dir,
                        },
                    );
                    true
                };

                if needs_requeue {
                    queue.push_back(dep_key.clone());
                }

                new_edges.push(ResolvedEdge {
                    kind,
                    target: dep_key,
                });
            }
        }

        nodes.get_mut(&cur_key).unwrap().edges = new_edges;
    }

    let graph = ResolveGraph {
        roots: root_keys,
        host_triple: opts.host_triple.to_string(),
        target_triple: opts.target_triple.to_string(),
        is_cross,
        nodes,
    };

    // Fail fast on cycles.
    graph.topo_order()?;
    Ok(graph)
}

/// Exact platform transition rule:
/// - Native build (`!is_cross`): unify everything on `Platform::Host`.
/// - Cross build:
///   - `Host` -> any dep kind -> `Host`
///   - `Target(t)` -> `Runtime | Build` -> `Target(t)`
///   - `Target(_)` -> `Host` -> `Host`
pub fn transition_platform(parent: &Platform, kind: DepKind, is_cross: bool) -> Platform {
    if !is_cross {
        return Platform::Host;
    }
    match (parent, kind) {
        (Platform::Host, _) => Platform::Host,
        (Platform::Target(_), DepKind::Host) => Platform::Host,
        (Platform::Target(t), DepKind::Runtime | DepKind::Build) => Platform::Target(t.clone()),
    }
}

fn collect_feature_dep_activations(
    manifest: &Manifest,
    features: &ResolvedFeatures,
) -> Result<(BTreeSet<String>, BTreeMap<String, Vec<(String, FeatureValue)>>)> {
    let mut activated = BTreeSet::new();
    let mut forwarded: BTreeMap<String, Vec<(String, FeatureValue)>> = BTreeMap::new();

    for entry in features.active_depends(&manifest.features) {
        if let Some(dep_name) = entry.strip_prefix("dep:") {
            activated.insert(dep_name.to_string());
        } else if let Some((dep_name, feat_spec)) = entry.split_once('/') {
            activated.insert(dep_name.to_string());
            let (fname, fval) = parse_feature_assignment(feat_spec)?;
            forwarded
                .entry(dep_name.to_string())
                .or_default()
                .push((fname, fval));
        } else {
            activated.insert(entry);
        }
    }

    Ok((activated, forwarded))
}

fn load_dependency(
    dep_name: &str,
    spec: &DependencySpec,
    parent_dir: &Path,
    workspace: Option<&Workspace>,
    opts: &ResolveOptions<'_>,
) -> Result<(Manifest, PathBuf, String, bool)> {
    let d = spec.as_detailed();

    if let Some(rel_path) = d.path {
        let dir = if rel_path.is_absolute() {
            rel_path.clone()
        } else {
            parent_dir.join(&rel_path)
        };
        let canon = dir.canonicalize().unwrap_or_else(|_| dir.clone());
        let (_mp, raw_manifest) = Manifest::load_from_dir(&canon)?;
        let manifest = match workspace {
            Some(ws) if ws.members.values().any(|m| m.dir == canon) => {
                ws.inherit_manifest(&raw_manifest, &canon)?
            }
            _ => raw_manifest,
        };
        let pkg = manifest.package_meta()?;
        if pkg.name != dep_name {
            return Err(CraftError::resolve(format!(
                "dependency `{dep_name}` at `{}` declares package name `{}`",
                canon.display(),
                pkg.name
            )));
        }
        let is_local_dir = manifest.build.sources.is_empty();
        let src_id = if workspace.is_some_and(|ws| ws.members.values().any(|m| m.dir == canon)) {
            "workspace".to_string()
        } else {
            format!("path+{}", rel_path.display())
        };
        return Ok((manifest, canon, src_id, is_local_dir));
    }

    if let Some(git_url) = d.git {
        let mirror = fetch_git_mirror(&git_url, opts.cache, opts.offline)?;
        let rev = resolve_git_rev(
            &mirror,
            d.tag.as_deref(),
            d.commit.as_deref(),
            d.branch.as_deref(),
        )?;
        let checkout = opts
            .cache
            .git
            .join(format!("{dep_name}-{}", &rev[..rev.len().min(12)]));
        checkout_git_rev(&mirror, &rev, &checkout)?;
        let (_mp, manifest) = Manifest::load_from_dir(&checkout)?;
        let is_local_dir = manifest.build.sources.is_empty();
        let src_id = format!("git+{git_url}#{rev}");
        return Ok((manifest, checkout, src_id, is_local_dir));
    }

    let req = d.version.ok_or_else(|| {
        CraftError::resolve(format!("dependency `{dep_name}` has no version requirement"))
    })?;
    let (reg_source_id, archive_tpl, releases) =
        opts.registries.lookup(d.registry.as_deref(), dep_name)?;

    let mut matching: Vec<_> = releases
        .into_iter()
        .filter(|r| !r.yanked && req.matches(&r.version))
        .collect();
    matching.sort_by(|a, b| b.version.cmp(&a.version));

    let chosen = if let Some(pinned) = opts.lockfile.and_then(|l| l.pinned_version(dep_name)) {
        matching
            .iter()
            .find(|r| &r.version == pinned)
            .cloned()
            .or_else(|| matching.into_iter().next())
    } else {
        matching.into_iter().next()
    };

    let release = chosen.ok_or_else(|| {
        CraftError::resolve(format!(
            "no version of `{dep_name}` matching `{req}` found in registry"
        ))
    })?;
    let manifest = release.to_manifest(archive_tpl.as_deref());
    manifest.validate()?;
    Ok((manifest, opts.root_dir.to_path_buf(), reg_source_id, false))
}
