use crate::error::{CraftError, Result};
use crate::manifest::{
    DependencySpec, FeatureValue, MANIFEST_NAME, Manifest, WorkspaceConfig,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone)]
pub struct WorkspaceMember {
    pub name: String,
    pub dir: PathBuf,
    pub manifest: Manifest,
}

#[derive(Debug, Clone)]
pub struct Workspace {
    pub root_dir: PathBuf,
    pub root_manifest: Manifest,
    pub config: Option<WorkspaceConfig>,
    /// All packages belonging to this workspace (includes root package if non-virtual).
    pub members: BTreeMap<String, WorkspaceMember>,
    pub default_members: Vec<String>,
}

impl Workspace {
    pub fn is_real_workspace(&self) -> bool {
        self.config.is_some()
    }

    pub fn feature_overrides(&self) -> BTreeMap<String, BTreeMap<String, FeatureValue>> {
        let mut merged = BTreeMap::new();
        if let Some(ref cfg) = self.config {
            for (pkg, feats) in &cfg.feature_overrides {
                let entry = merged.entry(pkg.clone()).or_insert_with(BTreeMap::new);
                for (k, v) in feats {
                    entry.insert(k.clone(), v.clone());
                }
            }
        }
        for (pkg, feats) in &self.root_manifest.feature_overrides {
            let entry = merged.entry(pkg.clone()).or_insert_with(BTreeMap::new);
            for (k, v) in feats {
                entry.insert(k.clone(), v.clone());
            }
        }
        merged
    }

    /// Discovers the enclosing workspace for `start_dir`, or wraps a standalone `Craft.toml`.
    pub fn discover(start_dir: &Path) -> Result<Self> {
        let start = start_dir
            .canonicalize()
            .unwrap_or_else(|_| start_dir.to_path_buf());

        // Walk upward looking for an ancestor `Craft.toml` with `[workspace]`.
        for ancestor in start.ancestors() {
            let candidate = ancestor.join(MANIFEST_NAME);
            if !candidate.exists() {
                continue;
            }
            let manifest = Manifest::load(&candidate)?;
            if manifest.has_workspace() {
                let ws = Self::load_from_root(ancestor, manifest)?;
                let in_root = ancestor == start;
                let in_member = ws.members.values().any(|m| m.dir == start);
                if in_root || in_member {
                    return Ok(ws);
                }
            }
        }

        // Fallback: single-package standalone Craft.toml in `start_dir`.
        let (_mp, manifest) = Manifest::load_from_dir(&start)?;
        let pkg = manifest.package_meta()?.clone();
        let mut members = BTreeMap::new();
        members.insert(
            pkg.name.clone(),
            WorkspaceMember {
                name: pkg.name.clone(),
                dir: start.clone(),
                manifest: manifest.clone(),
            },
        );
        Ok(Self {
            root_dir: start,
            root_manifest: manifest,
            config: None,
            members,
            default_members: vec![pkg.name],
        })
    }

    pub fn load_from_root(root_dir: &Path, root_manifest: Manifest) -> Result<Self> {
        let root = root_dir
            .canonicalize()
            .unwrap_or_else(|_| root_dir.to_path_buf());
        let cfg = root_manifest.workspace.clone().ok_or_else(|| {
            CraftError::manifest(format!(
                "`{}` does not contain a `[workspace]` section",
                root.join(MANIFEST_NAME).display()
            ))
        })?;

        let member_dirs = expand_member_globs(&root, &cfg.members, &cfg.exclude)?;
        let mut members: BTreeMap<String, WorkspaceMember> = BTreeMap::new();
        let mut dir_to_name: BTreeMap<PathBuf, String> = BTreeMap::new();

        // Include root package if non-virtual.
        if let Some(ref pkg) = root_manifest.package {
            members.insert(
                pkg.name.clone(),
                WorkspaceMember {
                    name: pkg.name.clone(),
                    dir: root.clone(),
                    manifest: root_manifest.clone(),
                },
            );
            dir_to_name.insert(root.clone(), pkg.name.clone());
        }

        for mdir in member_dirs {
            if mdir == root {
                continue;
            }
            let (_mp, manifest) = Manifest::load_from_dir(&mdir)?;
            let pkg = manifest.package_meta().map_err(|_| {
                CraftError::manifest(format!(
                    "workspace member `{}` must define a `[package]` section",
                    mdir.display()
                ))
            })?;
            if let Some(existing) = members.get(&pkg.name) {
                return Err(CraftError::manifest(format!(
                    "duplicate workspace member package `{}` at `{}` and `{}`",
                    pkg.name,
                    existing.dir.display(),
                    mdir.display()
                )));
            }
            dir_to_name.insert(mdir.clone(), pkg.name.clone());
            members.insert(
                pkg.name.clone(),
                WorkspaceMember {
                    name: pkg.name.clone(),
                    dir: mdir,
                    manifest,
                },
            );
        }

        let default_members = if !cfg.default_members.is_empty() {
            let mut resolved = Vec::new();
            for entry in &cfg.default_members {
                let abs = root.join(entry);
                let canon = abs.canonicalize().unwrap_or(abs);
                if let Some(name) = dir_to_name.get(&canon) {
                    resolved.push(name.clone());
                } else if members.contains_key(entry) {
                    resolved.push(entry.clone());
                } else {
                    return Err(CraftError::manifest(format!(
                        "workspace.default-members entry `{entry}` does not match any workspace member"
                    )));
                }
            }
            resolved
        } else if let Some(ref pkg) = root_manifest.package {
            vec![pkg.name.clone()]
        } else {
            members.keys().cloned().collect()
        };

        Ok(Self {
            root_dir: root,
            root_manifest,
            config: Some(cfg),
            members,
            default_members,
        })
    }

    /// Resolves which workspace member names a CLI invocation targets.
    pub fn select_targets(
        &self,
        cwd: &Path,
        packages: &[String],
        all_workspace: bool,
    ) -> Result<Vec<String>> {
        if self.members.is_empty() {
            return Err(CraftError::manifest(
                "workspace has no package members to build",
            ));
        }

        if all_workspace {
            return Ok(self.members.keys().cloned().collect());
        }

        if !packages.is_empty() {
            for p in packages {
                if !self.members.contains_key(p) {
                    return Err(CraftError::manifest(format!(
                        "package `{p}` is not a member of workspace `{}`",
                        self.root_dir.display()
                    )));
                }
            }
            return Ok(packages.to_vec());
        }

        let cwd_canon = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
        if cwd_canon != self.root_dir {
            if let Some(member) = self.members.values().find(|m| m.dir == cwd_canon) {
                return Ok(vec![member.name.clone()]);
            }
        }

        Ok(self.default_members.clone())
    }

    /// Resolves `{ workspace = true }` dependency entries against `[workspace.dependencies]`,
    /// rebasing relative `path` deps from workspace root to `member_dir`.
    pub fn inherit_manifest(&self, manifest: &Manifest, member_dir: &Path) -> Result<Manifest> {
        let Some(ref ws_cfg) = self.config else {
            return Ok(manifest.clone());
        };

        let mut out = manifest.clone();
        resolve_dep_map(
            "dependencies",
            &mut out.dependencies,
            &ws_cfg.dependencies,
            &self.root_dir,
            member_dir,
        )?;
        resolve_dep_map(
            "build-dependencies",
            &mut out.build_dependencies,
            &ws_cfg.dependencies,
            &self.root_dir,
            member_dir,
        )?;
        resolve_dep_map(
            "host-dependencies",
            &mut out.host_dependencies,
            &ws_cfg.dependencies,
            &self.root_dir,
            member_dir,
        )?;
        Ok(out)
    }
}

fn resolve_dep_map(
    section: &str,
    deps: &mut BTreeMap<String, DependencySpec>,
    ws_deps: &BTreeMap<String, DependencySpec>,
    ws_root: &Path,
    member_dir: &Path,
) -> Result<()> {
    for (dep_name, spec) in deps.iter_mut() {
        let DependencySpec::Detailed(d) = spec else {
            continue;
        };
        if !d.workspace {
            continue;
        }
        let base = ws_deps.get(dep_name).ok_or_else(|| {
            CraftError::manifest(format!(
                "{section}.{dep_name} specifies `workspace = true`, but `{dep_name}` is not defined in `[workspace.dependencies]`"
            ))
        })?;
        let mut inherited = base.as_detailed();
        inherited.workspace = false;
        inherited.optional = inherited.optional || d.optional;
        inherited.default_features = inherited.default_features && d.default_features;
        for f in &d.features {
            if !inherited.features.contains(f) {
                inherited.features.push(f.clone());
            }
        }
        if let Some(ref p) = inherited.path {
            if p.is_relative() {
                // Convert ws_root-relative path to canonical path so it resolves identically from any member dir.
                let abs = ws_root.join(p);
                let canon = abs.canonicalize().unwrap_or(abs);
                inherited.path = Some(relative_or_abs(member_dir, &canon));
            }
        }
        *spec = DependencySpec::Detailed(inherited);
    }
    Ok(())
}

fn relative_or_abs(_from: &Path, to: &Path) -> PathBuf {
    to.to_path_buf()
}

/// Expands workspace `members` globs (`*` and `**` segments) minus `exclude` patterns.
pub fn expand_member_globs(
    root: &Path,
    members: &[String],
    exclude: &[String],
) -> Result<Vec<PathBuf>> {
    let mut excluded: BTreeSet<PathBuf> = BTreeSet::new();
    for pat in exclude {
        for dir in expand_pattern(root, pat, false)? {
            excluded.insert(dir);
        }
    }

    let mut found: BTreeSet<PathBuf> = BTreeSet::new();
    for pat in members {
        let is_literal = !pat.contains('*');
        for dir in expand_pattern(root, pat, is_literal)? {
            if excluded.contains(&dir) {
                continue;
            }
            if dir.join(MANIFEST_NAME).exists() {
                found.insert(dir);
            } else if is_literal {
                return Err(CraftError::manifest(format!(
                    "workspace member `{pat}` does not contain `{MANIFEST_NAME}`"
                )));
            }
        }
    }

    Ok(found.into_iter().collect())
}

fn expand_pattern(root: &Path, pattern: &str, must_exist: bool) -> Result<Vec<PathBuf>> {
    let parts: Vec<String> = Path::new(pattern)
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            Component::CurDir => None,
            Component::ParentDir => Some("..".to_string()),
            _ => None,
        })
        .collect();

    if parts.is_empty() {
        return Ok(vec![root.to_path_buf()]);
    }

    let mut out = Vec::new();
    match_segments(root, &parts, 0, &mut out)?;

    let mut canon = Vec::new();
    for p in out {
        if p.exists() {
            canon.push(p.canonicalize().unwrap_or(p));
        }
    }
    canon.sort();
    canon.dedup();

    if canon.is_empty() && must_exist {
        return Err(CraftError::manifest(format!(
            "workspace member path `{pattern}` does not exist under `{}`",
            root.display()
        )));
    }
    Ok(canon)
}

fn match_segments(cur: &Path, parts: &[String], idx: usize, out: &mut Vec<PathBuf>) -> Result<()> {
    if idx == parts.len() {
        if cur.is_dir() {
            out.push(cur.to_path_buf());
        }
        return Ok(());
    }

    let seg = &parts[idx];
    if seg == "**" {
        match_segments(cur, parts, idx + 1, out)?;
        if let Ok(rd) = fs::read_dir(cur) {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.is_dir() && p.file_name().is_some_and(|n| n != "target" && n != ".git") {
                    match_segments(&p, parts, idx, out)?;
                }
            }
        }
        return Ok(());
    }

    if !seg.contains('*') {
        let next = cur.join(seg);
        if next.is_dir() {
            match_segments(&next, parts, idx + 1, out)?;
        }
        return Ok(());
    }

    if let Ok(rd) = fs::read_dir(cur) {
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str == "target" || name_str == ".git" {
                continue;
            }
            if wildcard_match(seg, &name_str) {
                match_segments(&p, parts, idx + 1, out)?;
            }
        }
    }
    Ok(())
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;

    while ti < t.len() {
        if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}
