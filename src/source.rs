use crate::cache::{CacheDirs, sha256_file};
use crate::error::{CraftError, Result};
use crate::http::HttpClient;
use crate::lockfile::LockedSource;
use crate::manifest::SourceSpec;
use crate::process::{CmdSpec, run, tool_exists};
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Debug, Clone)]
pub struct FetchedSource {
    pub spec: SourceSpec,
    pub local_path: PathBuf,
    pub locked: LockedSource,
}

/// Fetches and verifies all declared `[build].sources` for a package.
pub fn fetch_all(
    specs: &[SourceSpec],
    manifest_dir: &Path,
    cache: &CacheDirs,
    http: &dyn HttpClient,
    offline: bool,
) -> Result<Vec<FetchedSource>> {
    let mut fetched = Vec::with_capacity(specs.len());
    for spec in specs {
        fetched.push(fetch_one(spec, manifest_dir, cache, http, offline)?);
    }
    Ok(fetched)
}

fn fetch_one(
    spec: &SourceSpec,
    manifest_dir: &Path,
    cache: &CacheDirs,
    http: &dyn HttpClient,
    offline: bool,
) -> Result<FetchedSource> {
    if let Some(ref uri) = spec.uri {
        let dest = cache.archive_path(uri, spec.sha256.as_deref());
        if !dest.exists() {
            if offline {
                return Err(CraftError::source(format!(
                    "source `{uri}` is not cached and --offline was passed"
                )));
            }
            fs::create_dir_all(&cache.archives).map_err(|e| CraftError::io(&cache.archives, e))?;
            http.download(uri, &dest, None)?;
        }
        let actual = sha256_file(&dest).map_err(|e| CraftError::io(&dest, e))?;
        if let Some(ref expected) = spec.sha256 {
            if !actual.eq_ignore_ascii_case(expected) {
                let _ = fs::remove_file(&dest);
                return Err(CraftError::source(format!(
                    "sha256 mismatch for `{uri}`: expected {expected}, got {actual}"
                )));
            }
        }
        return Ok(FetchedSource {
            spec: spec.clone(),
            local_path: dest,
            locked: LockedSource {
                kind: if spec.patch { "patch" } else { "uri" }.to_string(),
                location: uri.clone(),
                sha256: Some(actual),
                commit: None,
            },
        });
    }

    if let Some(ref git_url) = spec.git {
        let mirror = fetch_git_mirror(git_url, cache, offline)?;
        let rev = resolve_git_rev(&mirror, spec.tag.as_deref(), spec.commit.as_deref(), spec.branch.as_deref())?;
        return Ok(FetchedSource {
            spec: spec.clone(),
            local_path: mirror,
            locked: LockedSource {
                kind: "git".to_string(),
                location: git_url.clone(),
                sha256: None,
                commit: Some(rev),
            },
        });
    }

    if let Some(ref rel) = spec.path {
        let full = if rel.is_absolute() {
            rel.clone()
        } else {
            manifest_dir.join(rel)
        };
        if !full.exists() {
            return Err(CraftError::source(format!(
                "local source path does not exist: {}",
                full.display()
            )));
        }
        let sha256 = if full.is_file() {
            let actual = sha256_file(&full).map_err(|e| CraftError::io(&full, e))?;
            if let Some(ref expected) = spec.sha256 {
                if !actual.eq_ignore_ascii_case(expected) {
                    return Err(CraftError::source(format!(
                        "sha256 mismatch for `{}`: expected {expected}, got {actual}",
                        full.display()
                    )));
                }
            }
            Some(actual)
        } else {
            None
        };
        return Ok(FetchedSource {
            spec: spec.clone(),
            local_path: full,
            locked: LockedSource {
                kind: if spec.patch { "patch" } else { "path" }.to_string(),
                location: rel.to_string_lossy().into_owned(),
                sha256,
                commit: None,
            },
        });
    }

    Err(CraftError::source("source entry has no uri, git, or path"))
}

/// Fetches a git repository into a local mirror cache and returns the resolved commit SHA.
pub fn fetch_git_mirror(url: &str, cache: &CacheDirs, offline: bool) -> Result<PathBuf> {
    let mirror = cache.git_mirror_path(url);
    if mirror.join(".git").exists() {
        if !offline {
            run(&CmdSpec::new("git")
                .arg("-C")
                .arg(mirror.to_string_lossy().into_owned())
                .arg("fetch")
                .arg("--all")
                .arg("--tags")
                .arg("--prune"))?;
        }
        return Ok(mirror);
    }

    if offline {
        return Err(CraftError::source(format!(
            "git source `{url}` is not cached and --offline was passed"
        )));
    }
    if let Some(parent) = mirror.parent() {
        fs::create_dir_all(parent).map_err(|e| CraftError::io(parent, e))?;
    }
    run(&CmdSpec::new("git")
        .arg("clone")
        .arg("--no-checkout")
        .arg(url)
        .arg(mirror.to_string_lossy().into_owned()))?;
    Ok(mirror)
}

pub fn resolve_git_rev(
    repo: &Path,
    tag: Option<&str>,
    commit: Option<&str>,
    branch: Option<&str>,
) -> Result<String> {
    let refspec = if let Some(c) = commit {
        c.to_string()
    } else if let Some(t) = tag {
        format!("refs/tags/{t}^{{commit}}")
    } else if let Some(b) = branch {
        format!("refs/remotes/origin/{b}")
    } else {
        "HEAD".to_string()
    };

    let out = run(&CmdSpec::new("git")
        .arg("-C")
        .arg(repo.to_string_lossy().into_owned())
        .arg("rev-parse")
        .arg("--verify")
        .arg(&refspec))
    .or_else(|_| {
        // Fallback when `branch` refers to a local branch in a local repo mirror.
        let fallback = branch.or(tag).or(commit).unwrap_or("HEAD");
        run(&CmdSpec::new("git")
            .arg("-C")
            .arg(repo.to_string_lossy().into_owned())
            .arg("rev-parse")
            .arg("--verify")
            .arg(fallback))
    })?;

    Ok(out.stdout.trim().to_string())
}

pub fn checkout_git_rev(mirror: &Path, rev: &str, dest: &Path) -> Result<()> {
    if dest.exists() {
        fs::remove_dir_all(dest).map_err(|e| CraftError::io(dest, e))?;
    }
    fs::create_dir_all(dest).map_err(|e| CraftError::io(dest, e))?;
    // Export clean tree via `git archive` into `dest` using a temp tar pipe? Better: clone local + checkout detached.
    run(&CmdSpec::new("git")
        .arg("clone")
        .arg("--local")
        .arg("--no-checkout")
        .arg(mirror.to_string_lossy().into_owned())
        .arg(dest.to_string_lossy().into_owned()))?;
    run(&CmdSpec::new("git")
        .arg("-C")
        .arg(dest.to_string_lossy().into_owned())
        .arg("checkout")
        .arg("--detach")
        .arg("--quiet")
        .arg(rev))?;
    Ok(())
}

/// Prepares `source_dir` by unpacking/copying all non-patch sources, then applying patches in order.
pub fn prepare_sources(fetched: &[FetchedSource], source_dir: &Path) -> Result<()> {
    if source_dir.exists() {
        fs::remove_dir_all(source_dir).map_err(|e| CraftError::io(source_dir, e))?;
    }
    fs::create_dir_all(source_dir).map_err(|e| CraftError::io(source_dir, e))?;

    let mut patches = Vec::new();
    for item in fetched {
        if item.spec.patch {
            patches.push(item);
            continue;
        }
        let target_dir = match item.spec.dest {
            Some(ref d) => source_dir.join(d),
            None => source_dir.to_path_buf(),
        };

        if item.spec.git.is_some() {
            let rev = item
                .locked
                .commit
                .as_deref()
                .ok_or_else(|| CraftError::source("missing resolved git commit"))?;
            checkout_git_rev(&item.local_path, rev, &target_dir)?;
            continue;
        }

        if item.spec.noextract {
            copy_noextract(&item.local_path, source_dir, item.spec.dest.as_deref())?;
            continue;
        }

        if item.local_path.is_dir() {
            copy_tree(&item.local_path, &target_dir)?;
            continue;
        }

        let strip = item.spec.strip.unwrap_or(1);
        extract_archive(&item.local_path, &target_dir, strip)?;
    }

    for patch in patches {
        let strip = patch.spec.strip.unwrap_or(1);
        apply_patch(&patch.local_path, source_dir, strip)?;
    }

    Ok(())
}

fn copy_noextract(src: &Path, source_dir: &Path, dest: Option<&Path>) -> Result<()> {
    let target = match dest {
        Some(rel) => source_dir.join(rel),
        None => {
            let name = src
                .file_name()
                .ok_or_else(|| CraftError::source(format!("invalid source path {}", src.display())))?;
            source_dir.join(name)
        }
    };
    if src.is_dir() {
        copy_tree(src, &target)?;
    } else {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| CraftError::io(parent, e))?;
        }
        fs::copy(src, &target).map_err(|e| CraftError::io(&target, e))?;
    }
    Ok(())
}

pub fn extract_archive(archive: &Path, dest: &Path, strip: usize) -> Result<()> {
    fs::create_dir_all(dest).map_err(|e| CraftError::io(dest, e))?;
    let name = archive
        .file_name()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();

    if name.ends_with(".zip") {
        if !tool_exists("unzip") {
            return Err(CraftError::source(format!(
                "cannot extract `{}`: `unzip` is not installed",
                archive.display()
            )));
        }
        extract_zip(archive, dest, strip)
    } else {
        run(&CmdSpec::new("tar")
            .arg("-xf")
            .arg(archive.to_string_lossy().into_owned())
            .arg("-C")
            .arg(dest.to_string_lossy().into_owned())
            .arg(format!("--strip-components={strip}")))?;
        Ok(())
    }
}

fn extract_zip(archive: &Path, dest: &Path, strip: usize) -> Result<()> {
    let tmp = dest.parent().unwrap_or(dest).join(format!(
        ".craft-unzip-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&tmp).map_err(|e| CraftError::io(&tmp, e))?;
    let res = run(&CmdSpec::new("unzip")
        .arg("-q")
        .arg("-o")
        .arg(archive.to_string_lossy().into_owned())
        .arg("-d")
        .arg(tmp.to_string_lossy().into_owned()));
    if let Err(err) = res {
        let _ = fs::remove_dir_all(&tmp);
        return Err(err);
    }

    let copy_res = copy_tree_stripped(&tmp, dest, strip);
    let _ = fs::remove_dir_all(&tmp);
    copy_res
}

fn copy_tree_stripped(src: &Path, dest: &Path, strip: usize) -> Result<()> {
    for entry in WalkDir::new(src).follow_links(false) {
        let entry = entry.map_err(|e| CraftError::source(e.to_string()))?;
        let rel = entry
            .path()
            .strip_prefix(src)
            .map_err(|e| CraftError::source(e.to_string()))?;
        let comps: Vec<_> = rel.components().collect();
        if comps.len() <= strip {
            continue;
        }
        let target_rel: PathBuf = comps[strip..].iter().collect();
        let target = dest.join(target_rel);
        copy_entry(entry.path(), &target, entry.file_type())?;
    }
    Ok(())
}

pub fn copy_tree(src: &Path, dest: &Path) -> Result<()> {
    fs::create_dir_all(dest).map_err(|e| CraftError::io(dest, e))?;
    for entry in WalkDir::new(src).follow_links(false) {
        let entry = entry.map_err(|e| CraftError::source(e.to_string()))?;
        let rel = entry
            .path()
            .strip_prefix(src)
            .map_err(|e| CraftError::source(e.to_string()))?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let target = dest.join(rel);
        copy_entry(entry.path(), &target, entry.file_type())?;
    }
    Ok(())
}

#[cfg(unix)]
fn copy_entry(src: &Path, dest: &Path, ft: fs::FileType) -> Result<()> {
    use std::os::unix::fs::symlink;
    if ft.is_dir() {
        fs::create_dir_all(dest).map_err(|e| CraftError::io(dest, e))?;
    } else if ft.is_symlink() {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| CraftError::io(parent, e))?;
        }
        if dest.exists() || dest.symlink_metadata().is_ok() {
            let _ = fs::remove_file(dest);
        }
        let target = fs::read_link(src).map_err(|e| CraftError::io(src, e))?;
        symlink(&target, dest).map_err(|e| CraftError::io(dest, e))?;
    } else if ft.is_file() {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| CraftError::io(parent, e))?;
        }
        fs::copy(src, dest).map_err(|e| CraftError::io(dest, e))?;
        let perms = fs::metadata(src).map_err(|e| CraftError::io(src, e))?.permissions();
        fs::set_permissions(dest, perms).map_err(|e| CraftError::io(dest, e))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn copy_entry(src: &Path, dest: &Path, ft: fs::FileType) -> Result<()> {
    if ft.is_dir() {
        fs::create_dir_all(dest).map_err(|e| CraftError::io(dest, e))?;
    } else if ft.is_file() {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| CraftError::io(parent, e))?;
        }
        fs::copy(src, dest).map_err(|e| CraftError::io(dest, e))?;
    }
    Ok(())
}

fn apply_patch(patch_file: &Path, source_dir: &Path, strip: usize) -> Result<()> {
    if !tool_exists("patch") {
        return Err(CraftError::source(format!(
            "cannot apply patch `{}`: `patch` utility is not installed",
            patch_file.display()
        )));
    }
    run(&CmdSpec::new("patch")
        .cwd(source_dir)
        .arg(format!("-p{strip}"))
        .arg("--batch")
        .arg("--forward")
        .arg("-i")
        .arg(patch_file.to_string_lossy().into_owned()))?;
    Ok(())
}
