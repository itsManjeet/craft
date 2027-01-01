use crate::cache::hex_encode;
use crate::error::{CraftError, Result};
use crate::lockfile::LockedSource;
use crate::manifest::Manifest;
use crate::target::TargetProfile;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use walkdir::WalkDir;

pub struct FingerprintInput<'a> {
    pub manifest: &'a Manifest,
    pub resolved_sources: &'a [LockedSource],
    pub local_dir: Option<&'a Path>,
    pub features: &'a BTreeMap<String, crate::manifest::FeatureValue>,
    pub profile: &'a TargetProfile,
    pub is_host: bool,
    pub dep_fingerprints: &'a [String],
}

pub fn compute_fingerprint(input: &FingerprintInput<'_>) -> Result<String> {
    let mut hasher = Sha256::new();

    // 1. Manifest serialized deterministically (serde uses BTreeMap for maps).
    let manifest_toml = toml::to_string(input.manifest)?;
    hasher.update(b"manifest\0");
    hasher.update(manifest_toml.as_bytes());

    // 2. Target profile and platform role.
    hasher.update(b"\nprofile\0");
    hasher.update(input.profile.fingerprint_string().as_bytes());
    hasher.update(if input.is_host {
        b"|host".as_slice()
    } else {
        b"|target".as_slice()
    });

    // 3. Resolved feature values.
    hasher.update(b"\nfeatures\0");
    for (k, v) in input.features {
        hasher.update(k.as_bytes());
        hasher.update(b"=");
        hasher.update(v.as_token().as_bytes());
        hasher.update(b"\n");
    }

    // 4. Resolved remote/path/patch sources.
    hasher.update(b"\nsources\0");
    for src in input.resolved_sources {
        hasher.update(src.kind.as_bytes());
        hasher.update(b"|");
        hasher.update(src.location.as_bytes());
        hasher.update(b"|");
        if let Some(ref s) = src.sha256 {
            hasher.update(s.as_bytes());
        }
        if let Some(ref c) = src.commit {
            hasher.update(c.as_bytes());
        }
        hasher.update(b"\n");
    }

    // 5. Local directory content hash (for path sources & no-source root projects).
    if let Some(dir) = input.local_dir {
        hasher.update(b"\nlocal_tree\0");
        hash_directory_contents(dir, &mut hasher)?;
    }

    // 6. Sorted dependency fingerprints.
    let mut deps = input.dep_fingerprints.to_vec();
    deps.sort();
    hasher.update(b"\ndeps\0");
    for d in deps {
        hasher.update(d.as_bytes());
        hasher.update(b"\n");
    }

    Ok(hex_encode(&hasher.finalize()))
}

/// Deterministically hashes a local source tree (skipping `target/`, `.git/`, and `Craft.lock`).
pub fn hash_directory_contents(root: &Path, hasher: &mut Sha256) -> Result<()> {
    let mut entries = Vec::new();
    for entry in WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            !(e.depth() > 0 && matches!(name.as_ref(), "target" | ".git" | ".craft"))
        })
    {
        let entry = entry.map_err(|e| CraftError::Other(format!("walk error: {e}")))?;
        let rel = entry
            .path()
            .strip_prefix(root)
            .map_err(|e| CraftError::Other(e.to_string()))?;
        if rel.as_os_str().is_empty() || rel.to_string_lossy() == "Craft.lock" {
            continue;
        }
        entries.push((rel.to_path_buf(), entry.into_path()));
    }

    entries.sort_by(|a, b| a.0.cmp(&b.0));

    for (rel, full) in entries {
        let meta = fs::symlink_metadata(&full).map_err(|e| CraftError::io(&full, e))?;
        hasher.update(rel.to_string_lossy().as_bytes());
        hasher.update(b"\0");
        if meta.file_type().is_symlink() {
            hasher.update(b"L:");
            let target = fs::read_link(&full).map_err(|e| CraftError::io(&full, e))?;
            hasher.update(target.to_string_lossy().as_bytes());
        } else if meta.is_file() {
            hasher.update(b"F:");
            hasher.update(meta.len().to_le_bytes());
            hasher.update(b":");
            let mut file = fs::File::open(&full).map_err(|e| CraftError::io(&full, e))?;
            std::io::copy(&mut file, hasher).map_err(|e| CraftError::io(&full, e))?;
        } else {
            hasher.update(b"D");
        }
        hasher.update(b"\n");
    }

    Ok(())
}

pub fn read_stamp(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

pub fn write_stamp(path: &Path, fingerprint: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| CraftError::io(parent, e))?;
    }
    fs::write(path, fingerprint).map_err(|e| CraftError::io(path, e))
}
