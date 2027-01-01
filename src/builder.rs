use crate::adapter::{BuildContext, resolve_adapter};
use crate::cache::CacheDirs;
use crate::error::{CraftError, Result};
use crate::fingerprint::{FingerprintInput, compute_fingerprint, read_stamp, write_stamp};
use crate::http::HttpClient;
use crate::lockfile::LockedSource;
use crate::resolver::{NodeKey, ResolveGraph, ResolvedNode};
use crate::source::{copy_tree, fetch_all, prepare_sources};
use crate::target::{Layout, TargetProfile, build_env};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use walkdir::WalkDir;

const META_DIR: &str = ".craft-meta";
const IGNORED_COLLISIONS: &[&str] = &["usr/share/info/dir", "share/info/dir"];

pub struct BuildOptions<'a> {
    pub layout: &'a Layout,
    pub host_profile: &'a TargetProfile,
    pub target_profile: &'a TargetProfile,
    pub cache: &'a CacheDirs,
    pub http: Arc<dyn HttpClient>,
    pub jobs: usize,
    pub offline: bool,
    pub force: bool,
}

#[derive(Debug, Clone, Default)]
pub struct BuildSummary {
    pub built: Vec<NodeKey>,
    pub skipped: Vec<NodeKey>,
    pub warnings: Vec<String>,
}

/// Fetches sources for all nodes in the graph and records their `locked_sources`.
pub fn fetch_graph(
    graph: &mut ResolveGraph,
    cache: &CacheDirs,
    http: &dyn HttpClient,
    offline: bool,
) -> Result<()> {
    for node in graph.nodes.values_mut() {
        let fetched = fetch_all(
            &node.manifest.build.sources,
            &node.manifest_dir,
            cache,
            http,
            offline,
        )?;
        node.locked_sources = fetched.into_iter().map(|f| f.locked).collect();
    }
    Ok(())
}

/// Builds the resolved DAG in topological order with bounded parallelism and mutex-guarded installs.
pub fn build_graph(graph: &mut ResolveGraph, opts: &BuildOptions<'_>) -> Result<BuildSummary> {
    let jobs = opts.jobs.max(1);
    let mut remaining_deps: BTreeMap<NodeKey, usize> = BTreeMap::new();
    let mut dependents: BTreeMap<NodeKey, Vec<NodeKey>> = BTreeMap::new();

    for (key, node) in &graph.nodes {
        let unique_deps: BTreeSet<&NodeKey> = node.edges.iter().map(|e| &e.target).collect();
        remaining_deps.insert(key.clone(), unique_deps.len());
        for dep in unique_deps {
            dependents
                .entry(dep.clone())
                .or_default()
                .push(key.clone());
        }
    }

    let mut ready: VecDeque<NodeKey> = remaining_deps
        .iter()
        .filter_map(|(k, &count)| if count == 0 { Some(k.clone()) } else { None })
        .collect();

    let host_install_lock = Mutex::new(());
    let target_install_lock = Mutex::new(());
    let fingerprints: Mutex<BTreeMap<NodeKey, String>> = Mutex::new(BTreeMap::new());
    let locked_sources_map: Mutex<BTreeMap<NodeKey, Vec<LockedSource>>> =
        Mutex::new(BTreeMap::new());
    let summary = Mutex::new(BuildSummary::default());
    let errors: Mutex<Vec<CraftError>> = Mutex::new(Vec::new());

    let total = graph.nodes.len();
    let mut completed = 0usize;

    while completed < total {
        if ready.is_empty() {
            let errs = errors.into_inner().unwrap();
            if let Some(first) = errs.into_iter().next() {
                return Err(first);
            }
            return Err(CraftError::resolve(
                "scheduler stalled: no ready nodes remaining",
            ));
        }

        // Dispatch up to `jobs` ready nodes in parallel as a wave.
        let mut wave = Vec::new();
        while wave.len() < jobs {
            if let Some(k) = ready.pop_front() {
                wave.push(k);
            } else {
                break;
            }
        }

        let wave_results: Vec<(NodeKey, Result<()>)> = std::thread::scope(|s| {
            let handles: Vec<_> = wave
                .iter()
                .map(|key| {
                    let node = graph.nodes.get(key).expect("node must exist");
                    let install_lock = if node.key.platform.is_host() || !opts.layout.is_cross {
                        &host_install_lock
                    } else {
                        &target_install_lock
                    };
                    let fps = &fingerprints;
                    let locked_map = &locked_sources_map;
                    let sum = &summary;
                    let http = Arc::clone(&opts.http);

                    s.spawn(move || {
                        let res = build_single_node(
                            node,
                            opts,
                            http.as_ref(),
                            install_lock,
                            fps,
                            locked_map,
                            sum,
                        );
                        (key.clone(), res)
                    })
                })
                .collect();

            handles
                .into_iter()
                .map(|h| h.join().expect("build worker thread panicked"))
                .collect()
        });

        for (key, res) in wave_results {
            if let Err(err) = res {
                errors.lock().unwrap().push(err);
                continue;
            }
            completed += 1;
            if let Some(children) = dependents.get(&key) {
                for child in children {
                    if let Some(rem) = remaining_deps.get_mut(child) {
                        *rem = rem.saturating_sub(1);
                        if *rem == 0 {
                            ready.push_back(child.clone());
                        }
                    }
                }
            }
        }

        if !errors.lock().unwrap().is_empty() {
            let first = errors.into_inner().unwrap().remove(0);
            return Err(first);
        }
    }

    let locked_map = locked_sources_map.into_inner().unwrap();
    for (key, srcs) in locked_map {
        if let Some(node) = graph.nodes.get_mut(&key) {
            node.locked_sources = srcs;
        }
    }

    Ok(summary.into_inner().unwrap())
}

fn build_single_node(
    node: &ResolvedNode,
    opts: &BuildOptions<'_>,
    http: &dyn HttpClient,
    install_lock: &Mutex<()>,
    fingerprints: &Mutex<BTreeMap<NodeKey, String>>,
    locked_sources_map: &Mutex<BTreeMap<NodeKey, Vec<LockedSource>>>,
    summary: &Mutex<BuildSummary>,
) -> Result<()> {
    let is_host = node.key.platform.is_host();
    let profile = if is_host {
        opts.host_profile
    } else {
        opts.target_profile
    };
    let prefix = opts.layout.prefix_for(&node.key.platform);
    let build_dir = opts
        .layout
        .build_dir_for(&node.key.platform, &node.key.name, &node.key.version.to_string());
    let staging_dir = opts
        .layout
        .staging_dir_for(&node.key.platform, &node.key.name, &node.key.version.to_string());
    let stamp_path = opts
        .layout
        .stamp_path_for(&node.key.platform, &node.key.name, &node.key.version.to_string());
    let files_manifest = files_manifest_path(prefix, &node.key.name, &node.key.version.to_string());

    // 1. Fetch & verify all declared `[build].sources`.
    let fetched = fetch_all(
        &node.manifest.build.sources,
        &node.manifest_dir,
        opts.cache,
        http,
        opts.offline,
    )?;
    let locked_sources: Vec<LockedSource> = fetched.iter().map(|f| f.locked.clone()).collect();
    locked_sources_map
        .lock()
        .unwrap()
        .insert(node.key.clone(), locked_sources.clone());

    // 2. Collect dependency fingerprints & compute this node's fingerprint.
    let dep_fps: Vec<String> = {
        let guard = fingerprints.lock().unwrap();
        node.edges
            .iter()
            .filter_map(|e| guard.get(&e.target).cloned())
            .collect()
    };
    let local_dir_for_hash = if node.is_local_dir_source {
        Some(node.manifest_dir.as_path())
    } else {
        None
    };
    let fp = compute_fingerprint(&FingerprintInput {
        manifest: &node.manifest,
        resolved_sources: &locked_sources,
        local_dir: local_dir_for_hash,
        features: &node.features.values,
        profile,
        is_host,
        dep_fingerprints: &dep_fps,
    })?;

    if !opts.force
        && files_manifest.exists()
        && read_stamp(&stamp_path).as_deref() == Some(fp.as_str())
    {
        fingerprints
            .lock()
            .unwrap()
            .insert(node.key.clone(), fp);
        summary.lock().unwrap().skipped.push(node.key.clone());
        return Ok(());
    }

    // 3. Prepare source tree and staging dir.
    let source_dir = if node.manifest.build.sources.is_empty() {
        node.manifest_dir.clone()
    } else {
        let unpacked = build_dir.join("_src");
        prepare_sources(&fetched, &unpacked)?;
        unpacked
    };

    if staging_dir.exists() {
        fs::remove_dir_all(&staging_dir).map_err(|e| CraftError::io(&staging_dir, e))?;
    }
    fs::create_dir_all(&staging_dir).map_err(|e| CraftError::io(&staging_dir, e))?;
    fs::create_dir_all(&build_dir).map_err(|e| CraftError::io(&build_dir, e))?;

    // 4. Resolve adapter, translate features, build env.
    let eff_src = match node.manifest.build.subdir {
        Some(ref sub) => source_dir.join(sub),
        None => source_dir.clone(),
    };
    let adapter = resolve_adapter(node.manifest.build.adapter, &eff_src)?;
    let feature_args = node.features.render_adapter_args(
        &node.manifest.features,
        adapter.kind(),
        |name, val| adapter.feature_args(name, val),
    );
    let (feat_cflags, feat_ldflags, mut feat_env) =
        node.features.render_flags_and_env(&node.manifest.features);
    for (k, v) in &node.manifest.build.env {
        feat_env.insert(k.clone(), v.clone());
    }

    let env = build_env(
        profile,
        opts.layout,
        is_host,
        &feat_cflags,
        &feat_ldflags,
        &feat_env,
    );

    let ctx = BuildContext {
        package_name: &node.key.name,
        source_dir: &source_dir,
        build_dir: &build_dir,
        staging_dir: &staging_dir,
        host_prefix: &opts.layout.host_prefix,
        target_sysroot: &opts.layout.target_sysroot,
        profile,
        is_host_build: is_host,
        jobs: opts.jobs.max(1),
        offline: opts.offline,
        config: &node.manifest.build,
        feature_args: &feature_args,
        env: &env,
    };

    eprintln!(
        "  Building {} v{} [{}] ({})",
        node.key.name,
        node.key.version,
        node.key.platform,
        adapter.kind()
    );

    adapter.run(&ctx).map_err(|e| {
        CraftError::build(format!("{}@{}", node.key.name, node.key.version), e.to_string())
    })?;

    // 5. Strip libtool `.la` files from staging before merging.
    let _removed_la = strip_libtool_la_files(&staging_dir)?;

    // 6. Mutex-guarded install into shared prefix/sysroot.
    let warnings = {
        let _guard = install_lock.lock().expect("install lock poisoned");
        install_staging(&staging_dir, prefix, &node.key.name, &node.key.version.to_string())?
    };

    write_stamp(&stamp_path, &fp)?;
    fingerprints
        .lock()
        .unwrap()
        .insert(node.key.clone(), fp);
    {
        let mut sum = summary.lock().unwrap();
        sum.built.push(node.key.clone());
        sum.warnings.extend(warnings);
    }

    Ok(())
}

/// Removes all libtool `*.la` archive files inside `staging_dir` so hardcoded paths never leak into sysroots.
pub fn strip_libtool_la_files(staging_dir: &Path) -> Result<usize> {
    let mut removed = 0usize;
    let mut to_remove = Vec::new();
    for entry in WalkDir::new(staging_dir).follow_links(false) {
        let entry = entry.map_err(|e| CraftError::Other(e.to_string()))?;
        if entry.file_type().is_file() || entry.file_type().is_symlink() {
            if entry
                .path()
                .extension()
                .is_some_and(|ext| ext == "la")
            {
                to_remove.push(entry.into_path());
            }
        }
    }
    for path in to_remove {
        fs::remove_file(&path).map_err(|e| CraftError::io(&path, e))?;
        removed += 1;
    }
    Ok(removed)
}

pub fn files_manifest_path(prefix: &Path, pkg: &str, ver: &str) -> PathBuf {
    prefix
        .join(META_DIR)
        .join(format!("{pkg}-{ver}.craft-files"))
}

/// Atomically-serialized (caller holds mutex) merge of `staging_dir` into `prefix`:
/// 1. Removes stale files from the package's previous `.craft-files` manifest.
/// 2. Detects cross-package file collisions (ignoring benign metadata like `share/info/dir`).
/// 3. Copies `staging_dir` contents into `prefix` and writes the new `.craft-files` manifest.
pub fn install_staging(
    staging_dir: &Path,
    prefix: &Path,
    pkg: &str,
    ver: &str,
) -> Result<Vec<String>> {
    fs::create_dir_all(prefix).map_err(|e| CraftError::io(prefix, e))?;
    let meta_dir = prefix.join(META_DIR);
    fs::create_dir_all(&meta_dir).map_err(|e| CraftError::io(&meta_dir, e))?;

    let manifest_path = files_manifest_path(prefix, pkg, ver);
    let my_id = format!("{pkg}-{ver}");

    // 1. Clean old files from previous install of this package (handles feature toggles cleanly).
    if manifest_path.exists() {
        let old_list = fs::read_to_string(&manifest_path).map_err(|e| CraftError::io(&manifest_path, e))?;
        for line in old_list.lines() {
            let rel = line.trim();
            if rel.is_empty() {
                continue;
            }
            let target = prefix.join(rel);
            if target.exists() || target.symlink_metadata().is_ok() {
                let _ = fs::remove_file(&target);
            }
            prune_empty_parents(&target, prefix);
        }
    }

    // 2. Collect incoming non-directory paths.
    let mut incoming = Vec::new();
    for entry in WalkDir::new(staging_dir).follow_links(false) {
        let entry = entry.map_err(|e| CraftError::Other(e.to_string()))?;
        if entry.file_type().is_dir() {
            continue;
        }
        let rel = entry
            .path()
            .strip_prefix(staging_dir)
            .map_err(|e| CraftError::Other(e.to_string()))?
            .to_string_lossy()
            .replace('\\', "/");
        if !rel.is_empty() {
            incoming.push(rel);
        }
    }
    incoming.sort();

    // 3. Check collisions against other packages' `.craft-files` manifests.
    let mut owners: BTreeMap<String, String> = BTreeMap::new();
    for entry in fs::read_dir(&meta_dir).map_err(|e| CraftError::io(&meta_dir, e))? {
        let entry = entry.map_err(|e| CraftError::io(&meta_dir, e))?;
        let path = entry.path();
        let fname = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Some(owner) = fname.strip_suffix(".craft-files") else {
            continue;
        };
        if owner == my_id {
            continue;
        }
        if let Ok(content) = fs::read_to_string(&path) {
            for line in content.lines() {
                let rel = line.trim();
                if !rel.is_empty() {
                    owners.insert(rel.to_string(), owner.to_string());
                }
            }
        }
    }

    let mut warnings = Vec::new();
    for rel in &incoming {
        if IGNORED_COLLISIONS.contains(&rel.as_str()) {
            let ignored_file = staging_dir.join(rel);
            let _ = fs::remove_file(&ignored_file);
            continue;
        }
        if let Some(other) = owners.get(rel) {
            let msg = format!(
                "file collision: `{rel}` installed by both `{other}` and `{my_id}`"
            );
            eprintln!("warning: {msg}");
            warnings.push(msg);
        }
    }

    // 4. Copy staged files into prefix.
    copy_tree(staging_dir, prefix)?;

    // 5. Write new `.craft-files` manifest (excluding ignored shared metadata).
    let kept: Vec<&str> = incoming
        .iter()
        .map(String::as_str)
        .filter(|rel| !IGNORED_COLLISIONS.contains(rel))
        .collect();
    let content = if kept.is_empty() {
        String::new()
    } else {
        format!("{}\n", kept.join("\n"))
    };
    fs::write(&manifest_path, content).map_err(|e| CraftError::io(&manifest_path, e))?;

    Ok(warnings)
}

fn prune_empty_parents(path: &Path, stop_at: &Path) {
    let mut cur = path.parent();
    while let Some(dir) = cur {
        if dir == stop_at || !dir.starts_with(stop_at) {
            break;
        }
        if fs::remove_dir(dir).is_err() {
            break;
        }
        cur = dir.parent();
    }
}
