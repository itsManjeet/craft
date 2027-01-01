use craft::cache::CacheDirs;
use craft::manifest::Manifest;
use craft::registry::RegistrySet;
use craft::registry::local::LocalDirRegistry;
use craft::registry::shard_path;
use craft::resolver::{DepKind, ResolveOptions, resolve};
use craft::target::Platform;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

fn write_index_entry(reg_root: &Path, name: &str, toml_body: &str) {
    let dest = reg_root.join(shard_path(name));
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    fs::write(dest, toml_body).unwrap();
}

fn make_temp_dir(label: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!(
        "craft-res-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn make_registry_set(reg_root: &Path) -> RegistrySet {
    let mut regs: BTreeMap<String, Box<dyn craft::registry::Registry>> = BTreeMap::new();
    regs.insert(
        "local".to_string(),
        Box::new(LocalDirRegistry::new("local", reg_root)),
    );
    RegistrySet::from_registries(regs, Some("local".to_string()))
}

#[test]
fn native_unifies_host_and_target_while_cross_splits_and_propagates_host() {
    let tmp = make_temp_dir("split");
    let reg_root = tmp.join("registry");
    let cache = CacheDirs::from_root(tmp.join("cache"));

    // common_util is depended on by both target runtime (libfoo) AND host tool (codegen).
    write_index_entry(
        &reg_root,
        "common",
        r#"
[[releases]]
name = "common"
version = "1.0.0"
"#,
    );
    write_index_entry(
        &reg_root,
        "codegen",
        r#"
[[releases]]
name = "codegen"
version = "1.0.0"
[releases.dependencies]
common = "1.0"
"#,
    );
    write_index_entry(
        &reg_root,
        "headers",
        r#"
[[releases]]
name = "headers"
version = "1.0.0"
"#,
    );

    let root_manifest: Manifest = toml::from_str(
        r#"
[package]
name = "app"
version = "0.1.0"

[dependencies]
common = "1.0"

[build-dependencies]
headers = "1.0"

[host-dependencies]
codegen = "1.0"
"#,
    )
    .unwrap();

    let regs = make_registry_set(&reg_root);

    // 1. Native build: everything unifies to Platform::Host (4 nodes total).
    let native = resolve(
        &root_manifest,
        &ResolveOptions {
            root_dir: &tmp,
            host_triple: "x86_64-unknown-linux-gnu",
            target_triple: "x86_64-unknown-linux-gnu",
            cli_features: &[],
            no_default_features: false,
            registries: &regs,
            cache: &cache,
            lockfile: None,
            offline: true,
        },
    )
    .unwrap();
    assert!(!native.is_cross());
    assert_eq!(native.nodes.len(), 4);
    assert!(native.nodes.keys().all(|k| k.platform == Platform::Host));

    // 2. Cross build: `common` exists on BOTH Host (via codegen) and Target (via app)!
    let cross = resolve(
        &root_manifest,
        &ResolveOptions {
            root_dir: &tmp,
            host_triple: "x86_64-unknown-linux-gnu",
            target_triple: "aarch64-linux-gnu",
            cli_features: &[],
            no_default_features: false,
            registries: &regs,
            cache: &cache,
            lockfile: None,
            offline: true,
        },
    )
    .unwrap();
    assert!(cross.is_cross());
    assert_eq!(cross.nodes.len(), 5);

    let common_platforms: Vec<_> = cross
        .nodes
        .keys()
        .filter(|k| k.name == "common")
        .map(|k| &k.platform)
        .collect();
    assert!(common_platforms.contains(&&Platform::Host));
    assert!(common_platforms.contains(&&Platform::Target("aarch64-linux-gnu".to_string())));

    let headers_node = cross
        .nodes
        .keys()
        .find(|k| k.name == "headers")
        .unwrap();
    assert_eq!(
        headers_node.platform,
        Platform::Target("aarch64-linux-gnu".to_string())
    );

    let codegen_node = cross
        .nodes
        .values()
        .find(|n| n.key.name == "codegen")
        .unwrap();
    assert_eq!(codegen_node.key.platform, Platform::Host);
    assert_eq!(codegen_node.edges[0].kind, DepKind::Runtime);
    assert_eq!(codegen_node.edges[0].target.platform, Platform::Host);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn root_feature_overrides_break_diamond_conflict() {
    let tmp = make_temp_dir("override");
    let reg_root = tmp.join("registry");
    let cache = CacheDirs::from_root(tmp.join("cache"));

    write_index_entry(
        &reg_root,
        "base",
        r#"
[[releases]]
name = "base"
version = "1.0.0"
[releases.features]
static = false
"#,
    );
    write_index_entry(
        &reg_root,
        "left",
        r#"
[[releases]]
name = "left"
version = "1.0.0"
[releases.dependencies]
base = { version = "1.0", features = ["static=true"] }
"#,
    );
    write_index_entry(
        &reg_root,
        "right",
        r#"
[[releases]]
name = "right"
version = "1.0.0"
[releases.dependencies]
base = { version = "1.0", features = ["static=false"] }
"#,
    );

    let regs = make_registry_set(&reg_root);

    let conflicting: Manifest = toml::from_str(
        r#"
[package]
name = "app"
version = "0.1.0"
[dependencies]
left = "1.0"
right = "1.0"
"#,
    )
    .unwrap();
    assert!(resolve(
        &conflicting,
        &ResolveOptions {
            root_dir: &tmp,
            host_triple: "x86_64-unknown-linux-gnu",
            target_triple: "x86_64-unknown-linux-gnu",
            cli_features: &[],
            no_default_features: false,
            registries: &regs,
            cache: &cache,
            lockfile: None,
            offline: true,
        },
    )
    .is_err());

    let overridden: Manifest = toml::from_str(
        r#"
[package]
name = "app"
version = "0.1.0"
[dependencies]
left = "1.0"
right = "1.0"
[feature-overrides]
base = { static = false }
"#,
    )
    .unwrap();
    let graph = resolve(
        &overridden,
        &ResolveOptions {
            root_dir: &tmp,
            host_triple: "x86_64-unknown-linux-gnu",
            target_triple: "x86_64-unknown-linux-gnu",
            cli_features: &[],
            no_default_features: false,
            registries: &regs,
            cache: &cache,
            lockfile: None,
            offline: true,
        },
    )
    .unwrap();
    let base_node = graph.nodes.values().find(|n| n.key.name == "base").unwrap();
    assert_eq!(
        base_node.features.values["static"],
        craft::manifest::FeatureValue::Bool(false)
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn value_keyed_feature_depends_activates_selected_backend_only() {
    let tmp = make_temp_dir("valdep");
    let reg_root = tmp.join("registry");
    let cache = CacheDirs::from_root(tmp.join("cache"));

    write_index_entry(
        &reg_root,
        "openssl",
        "[[releases]]\nname = \"openssl\"\nversion = \"3.0.0\"\n",
    );
    write_index_entry(
        &reg_root,
        "gnutls",
        "[[releases]]\nname = \"gnutls\"\nversion = \"3.8.0\"\n",
    );

    let root: Manifest = toml::from_str(
        r#"
[package]
name = "app"
version = "0.1.0"
[dependencies]
openssl = { version = "3.0", optional = true }
gnutls = { version = "3.8", optional = true }
[features.tls]
default = "openssl"
values = ["openssl", "gnutls", "none"]
depends = { openssl = ["openssl"], gnutls = ["gnutls"] }
"#,
    )
    .unwrap();
    let regs = make_registry_set(&reg_root);

    let graph = resolve(
        &root,
        &ResolveOptions {
            root_dir: &tmp,
            host_triple: "x86_64-unknown-linux-gnu",
            target_triple: "x86_64-unknown-linux-gnu",
            cli_features: &["tls=gnutls".to_string()],
            no_default_features: false,
            registries: &regs,
            cache: &cache,
            lockfile: None,
            offline: true,
        },
    )
    .unwrap();
    let names: Vec<_> = graph.nodes.keys().map(|k| k.name.as_str()).collect();
    assert!(names.contains(&"gnutls"));
    assert!(!names.contains(&"openssl"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn detects_dependency_cycles() {
    let tmp = make_temp_dir("cycle");
    let reg_root = tmp.join("registry");
    let cache = CacheDirs::from_root(tmp.join("cache"));

    write_index_entry(
        &reg_root,
        "a",
        r#"
[[releases]]
name = "a"
version = "1.0.0"
[releases.dependencies]
b = "1.0"
"#,
    );
    write_index_entry(
        &reg_root,
        "b",
        r#"
[[releases]]
name = "b"
version = "1.0.0"
[releases.dependencies]
a = "1.0"
"#,
    );

    let root: Manifest = toml::from_str(
        r#"
[package]
name = "root"
version = "0.1.0"
[dependencies]
a = "1.0"
"#,
    )
    .unwrap();
    let regs = make_registry_set(&reg_root);
    let err = resolve(
        &root,
        &ResolveOptions {
            root_dir: &tmp,
            host_triple: "x86_64-unknown-linux-gnu",
            target_triple: "x86_64-unknown-linux-gnu",
            cli_features: &[],
            no_default_features: false,
            registries: &regs,
            cache: &cache,
            lockfile: None,
            offline: true,
        },
    )
    .unwrap_err();
    assert!(err.to_string().contains("cycle"));

    let _ = fs::remove_dir_all(&tmp);
}
