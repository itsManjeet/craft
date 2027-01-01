use craft::builder::{BuildOptions, build_graph};
use craft::cache::CacheDirs;
use craft::http::{HttpClient, HttpResponse};
use craft::manifest::{FeatureValue, Manifest};
use craft::registry::RegistrySet;
use craft::registry::local::LocalDirRegistry;
use craft::registry::shard_path;
use craft::resolver::{ResolveOptions, resolve_workspace};
use craft::target::{Layout, TargetProfile};
use craft::tree::render_tree;
use craft::workspace::{Workspace, expand_member_globs};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;

struct NoopHttp;
impl HttpClient for NoopHttp {
    fn download(
        &self,
        _url: &str,
        _dest: &Path,
        _if_none_match: Option<&str>,
    ) -> craft::error::Result<HttpResponse> {
        unreachable!("offline test")
    }
}

fn make_temp_dir(label: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!(
        "craft-ws-{label}-{}-{}",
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

fn write_file(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

#[test]
fn manifest_validation_for_workspace_and_inherited_deps() {
    let empty: Manifest = toml::from_str("").unwrap();
    assert!(empty.validate().is_err());

    let virtual_ws: Manifest = toml::from_str(
        r#"
[workspace]
members = ["packages/*"]
exclude = ["packages/old"]
default-members = ["packages/app"]

[workspace.dependencies]
zlib = "^1.3"
"#,
    )
    .unwrap();
    virtual_ws.validate().unwrap();
    assert!(virtual_ws.is_virtual_workspace());
    assert!(virtual_ws.package_meta().is_err());

    let bad_inherit: Manifest = toml::from_str(
        r#"
[package]
name = "app"
version = "0.1.0"

[dependencies]
zlib = { workspace = true, version = "1.3" }
"#,
    )
    .unwrap();
    assert!(bad_inherit.validate().is_err());

    let ok_inherit: Manifest = toml::from_str(
        r#"
[package]
name = "app"
version = "0.1.0"

[dependencies]
zlib = { workspace = true, optional = true, features = ["static=false"] }
"#,
    )
    .unwrap();
    ok_inherit.validate().unwrap();
}

#[test]
fn glob_expansion_excludes_and_duplicate_detection() {
    let tmp = make_temp_dir("globs");
    write_file(&tmp.join("packages/liba/Craft.toml"), "[package]\nname = \"liba\"\nversion = \"0.1.0\"\n");
    write_file(&tmp.join("packages/app/Craft.toml"), "[package]\nname = \"app\"\nversion = \"0.1.0\"\n");
    write_file(&tmp.join("packages/skip/Craft.toml"), "[package]\nname = \"skip\"\nversion = \"0.1.0\"\n");
    write_file(&tmp.join("libs/nested/sub/Craft.toml"), "[package]\nname = \"sub\"\nversion = \"0.1.0\"\n");

    let expanded = expand_member_globs(
        &tmp,
        &["packages/*".into(), "libs/**".into()],
        &["packages/skip".into()],
    )
    .unwrap();
    assert_eq!(expanded.len(), 3);
    assert!(expanded.iter().all(|p| !p.ends_with("skip")));

    // Duplicate package name across two member dirs must fail.
    write_file(&tmp.join("packages/dup/Craft.toml"), "[package]\nname = \"liba\"\nversion = \"0.2.0\"\n");
    write_file(&tmp.join("Craft.toml"), "[workspace]\nmembers = [\"packages/*\"]\n");
    assert!(Workspace::discover(&tmp).is_err());

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn virtual_workspace_discovery_inheritance_build_and_selection() {
    let tmp = make_temp_dir("e2e");
    let reg_root = tmp.join("registry");
    let ws_root = tmp.join("ws");
    let cache = CacheDirs::from_root(tmp.join("cache"));

    // Shared registry dependency `common`.
    write_file(
        &reg_root.join(shard_path("common")),
        r#"
[[releases]]
name = "common"
version = "1.0.0"
[releases.features]
static = false
[releases.build]
adapter = "script"
script = """
mkdir -p "$CRAFT_STAGING_DIR/usr/share/common"
echo "common-static=$CRAFT_FEATURE_STATIC" > "$CRAFT_STAGING_DIR/usr/share/common/info"
"""
"#,
    );

    // Virtual workspace root.
    write_file(
        &ws_root.join("Craft.toml"),
        r#"
[workspace]
members = ["packages/*"]
default-members = ["packages/app"]

[workspace.dependencies]
common = "1.0"
libfoo = { path = "packages/libfoo" }

[workspace.feature-overrides]
common = { static = false }
"#,
    );

    // Member `libfoo` uses workspace-inherited `common` and explicitly asks for `static=true`.
    write_file(
        &ws_root.join("packages/libfoo/Craft.toml"),
        r#"
[package]
name = "libfoo"
version = "0.1.0"
[dependencies]
common = { workspace = true, features = ["static=true"] }
[build]
adapter = "script"
script = """
mkdir -p "$CRAFT_STAGING_DIR/usr/share/libfoo"
echo "libfoo-ok" > "$CRAFT_STAGING_DIR/usr/share/libfoo/marker"
"""
"#,
    );

    // Member `app` uses workspace-inherited `libfoo` + `common` (`static=false`).
    // Without `[workspace.feature-overrides]`, this would conflict with `libfoo`!
    write_file(
        &ws_root.join("packages/app/Craft.toml"),
        r#"
[package]
name = "app"
version = "0.1.0"
[dependencies]
libfoo = { workspace = true }
common = { workspace = true, features = ["static=false"] }
[build]
adapter = "script"
script = """
mkdir -p "$CRAFT_STAGING_DIR/usr/bin"
cat "$CRAFT_SYSROOT/usr/share/libfoo/marker" > "$CRAFT_STAGING_DIR/usr/bin/app.out"
cat "$CRAFT_SYSROOT/usr/share/common/info" >> "$CRAFT_STAGING_DIR/usr/bin/app.out"
"""
"#,
    );

    // Standalone member `tool`.
    write_file(
        &ws_root.join("packages/tool/Craft.toml"),
        r#"
[package]
name = "tool"
version = "0.1.0"
[dependencies]
common = { workspace = true }
[build]
adapter = "script"
script = """
mkdir -p "$CRAFT_STAGING_DIR/usr/bin"
echo "tool-ok" > "$CRAFT_STAGING_DIR/usr/bin/tool.out"
"""
"#,
    );

    // Upward discovery from inside `packages/tool`.
    let ws_from_member = Workspace::discover(&ws_root.join("packages/tool")).unwrap();
    assert_eq!(ws_from_member.root_dir, ws_root.canonicalize().unwrap());
    assert_eq!(ws_from_member.members.len(), 3);
    assert_eq!(
        ws_from_member
            .select_targets(&ws_root.join("packages/tool"), &[], false)
            .unwrap(),
        vec!["tool"]
    );
    assert_eq!(
        ws_from_member.select_targets(&ws_root, &[], false).unwrap(),
        vec!["app"]
    );
    assert_eq!(
        ws_from_member
            .select_targets(&ws_root, &["libfoo".into()], false)
            .unwrap(),
        vec!["libfoo"]
    );
    assert_eq!(
        ws_from_member.select_targets(&ws_root, &[], true).unwrap(),
        vec!["app", "libfoo", "tool"]
    );

    // Multi-root resolve & build across entire workspace.
    let mut regs: BTreeMap<String, Box<dyn craft::registry::Registry>> = BTreeMap::new();
    regs.insert(
        "local".to_string(),
        Box::new(LocalDirRegistry::new("local", &reg_root)),
    );
    let reg_set = RegistrySet::from_registries(regs, Some("local".to_string()));
    let all_names = ws_from_member.select_targets(&ws_root, &[], true).unwrap();
    let roots: Vec<(&Manifest, &Path)> = all_names
        .iter()
        .map(|n| {
            let m = &ws_from_member.members[n];
            (&m.manifest, m.dir.as_path())
        })
        .collect();

    let host_triple = "x86_64-unknown-linux-gnu";
    let mut graph = resolve_workspace(
        &roots,
        Some(&ws_from_member),
        &ResolveOptions {
            root_dir: &ws_root,
            host_triple,
            target_triple: host_triple,
            cli_features: &[],
            no_default_features: false,
            registries: &reg_set,
            cache: &cache,
            lockfile: None,
            offline: true,
        },
    )
    .unwrap();

    // `common` exists once in the graph and honors `[workspace.feature-overrides]`.
    assert_eq!(graph.nodes.len(), 4);
    let common_node = graph.nodes.values().find(|n| n.key.name == "common").unwrap();
    assert_eq!(
        common_node.features.values["static"],
        FeatureValue::Bool(false)
    );

    let tree = render_tree(&graph);
    assert!(tree.contains("app v0.1.0"));
    assert!(tree.contains("tool v0.1.0"));
    assert!(tree.contains("(*)"));

    let host_profile = TargetProfile::native(host_triple, None);
    let layout = Layout::new(&ws_root, host_triple, host_triple);
    let summary = build_graph(
        &mut graph,
        &BuildOptions {
            layout: &layout,
            host_profile: &host_profile,
            target_profile: &host_profile,
            cache: &cache,
            http: Arc::new(NoopHttp),
            jobs: 2,
            offline: true,
            force: false,
        },
    )
    .unwrap();
    assert_eq!(summary.built.len(), 4);

    let app_out = fs::read_to_string(layout.target_sysroot.join("usr/bin/app.out")).unwrap();
    assert!(app_out.contains("libfoo-ok"));
    assert!(app_out.contains("common-static=0"));
    assert!(layout.target_sysroot.join("usr/bin/tool.out").exists());

    // Single lockfile captures all 4 workspace/dependency packages.
    let lock = graph.to_lockfile();
    assert_eq!(lock.packages.len(), 4);

    let _ = fs::remove_dir_all(&tmp);
}
