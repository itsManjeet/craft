use craft::builder::{BuildOptions, build_graph, files_manifest_path, install_staging, strip_libtool_la_files};
use craft::cache::CacheDirs;
use craft::http::{HttpClient, HttpResponse, fetch_with_etag, parse_last_etag};
use craft::manifest::Manifest;
use craft::process::tool_exists;
use craft::registry::RegistrySet;
use craft::registry::local::LocalDirRegistry;
use craft::registry::shard_path;
use craft::resolver::{ResolveOptions, resolve};
use craft::target::{Layout, TargetProfile};
use craft::tree::render_tree;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

fn make_temp_dir(label: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!(
        "craft-e2e-{label}-{}-{}",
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

struct MockHttp {
    seen_if_none_match: Mutex<Vec<Option<String>>>,
}

impl HttpClient for MockHttp {
    fn download(
        &self,
        _url: &str,
        dest: &Path,
        if_none_match: Option<&str>,
    ) -> craft::error::Result<HttpResponse> {
        self.seen_if_none_match
            .lock()
            .unwrap()
            .push(if_none_match.map(ToOwned::to_owned));
        if if_none_match == Some("\"v1\"") {
            return Ok(HttpResponse {
                status: 304,
                not_modified: true,
                etag: Some("\"v1\"".to_string()),
            });
        }
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(dest, "hello-from-mock").unwrap();
        Ok(HttpResponse {
            status: 200,
            not_modified: false,
            etag: Some("\"v1\"".to_string()),
        })
    }
}

#[test]
fn http_etag_manual_caching_and_304_handling() {
    assert_eq!(
        parse_last_etag("HTTP/1.1 302 Found\r\nETag: \"old\"\r\n\r\nHTTP/1.1 200 OK\r\netag: \"new\"\r\n"),
        Some("\"new\"".to_string())
    );

    let tmp = make_temp_dir("etag");
    let dest = tmp.join("index.toml");
    let client = MockHttp {
        seen_if_none_match: Mutex::new(Vec::new()),
    };

    let r1 = fetch_with_etag(&client, "https://example.com/index.toml", &dest).unwrap();
    assert_eq!(r1.status, 200);
    assert!(!r1.not_modified);

    let r2 = fetch_with_etag(&client, "https://example.com/index.toml", &dest).unwrap();
    assert_eq!(r2.status, 304);
    assert!(r2.not_modified);
    assert_eq!(
        *client.seen_if_none_match.lock().unwrap(),
        vec![None, Some("\"v1\"".to_string())]
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn simulated_cross_build_host_and_target_prefixes_plus_incremental_and_patch() {
    let tmp = make_temp_dir("simcross");
    let ws = tmp.join("ws");
    let reg_root = tmp.join("registry");
    let cache = CacheDirs::from_root(tmp.join("cache"));
    fs::create_dir_all(&ws).unwrap();

    // Create a tarball source + patch file for target build-dependency `libhdr`.
    let upstream = tmp.join("libhdr-1.0.0");
    fs::create_dir_all(&upstream).unwrap();
    fs::write(upstream.join("hdr.h"), "#define GREETING \"unpatched\"\n").unwrap();
    let tarball = tmp.join("libhdr-1.0.0.tar.gz");
    let st = Command::new("tar")
        .args([
            "-czf",
            tarball.to_str().unwrap(),
            "-C",
            tmp.to_str().unwrap(),
            "libhdr-1.0.0",
        ])
        .status()
        .unwrap();
    assert!(st.success());

    let patch_file = tmp.join("fix.patch");
    fs::write(
        &patch_file,
        "--- a/hdr.h\n+++ b/hdr.h\n@@ -1 +1 @@\n-#define GREETING \"unpatched\"\n+#define GREETING \"patched\"\n",
    )
    .unwrap();

    let reg_libhdr = reg_root.join(shard_path("libhdr"));
    fs::create_dir_all(reg_libhdr.parent().unwrap()).unwrap();
    let patch_flag = if tool_exists("patch") {
        format!(", {{ path = \"{}\", patch = true }}", patch_file.display())
    } else {
        String::new()
    };
    fs::write(
        &reg_libhdr,
        format!(
            r#"
[[releases]]
name = "libhdr"
version = "1.0.0"

[releases.build]
adapter = "script"
sources = [{{ path = "{}" }}{patch_flag}]
script = """
mkdir -p "$CRAFT_STAGING_DIR/usr/include" "$CRAFT_STAGING_DIR/usr/lib"
cp "$CRAFT_SOURCE_DIR/hdr.h" "$CRAFT_STAGING_DIR/usr/include/hdr.h"
printf "fake la" > "$CRAFT_STAGING_DIR/usr/lib/libhdr.la"
"""
"#,
            tarball.display()
        ),
    )
    .unwrap();

    // Host tool dependency `codegen`.
    let reg_codegen = reg_root.join(shard_path("codegen"));
    fs::create_dir_all(reg_codegen.parent().unwrap()).unwrap();
    fs::write(
        &reg_codegen,
        r#"
[[releases]]
name = "codegen"
version = "1.0.0"

[releases.build]
adapter = "script"
script = """
mkdir -p "$CRAFT_STAGING_DIR/usr/bin"
printf '#!/bin/sh\necho generated-by-host-codegen\n' > "$CRAFT_STAGING_DIR/usr/bin/mygen"
chmod +x "$CRAFT_STAGING_DIR/usr/bin/mygen"
"""
"#,
    )
    .unwrap();

    // Root project (local directory source) consumes host tool AND target sysroot header!
    fs::write(ws.join("data.txt"), "v1").unwrap();
    let root_manifest_raw = r#"
[package]
name = "app"
version = "0.1.0"

[build-dependencies]
libhdr = "1.0"

[host-dependencies]
codegen = "1.0"

[features]
tls = "openssl"

[build]
adapter = "script"
script = """
mkdir -p "$CRAFT_STAGING_DIR/usr/bin"
mygen > "$CRAFT_STAGING_DIR/usr/bin/out.txt"
cat "$CRAFT_SYSROOT/usr/include/hdr.h" >> "$CRAFT_STAGING_DIR/usr/bin/out.txt"
echo "tls=$CRAFT_FEATURE_TLS" >> "$CRAFT_STAGING_DIR/usr/bin/out.txt"
cat "$CRAFT_SOURCE_DIR/data.txt" >> "$CRAFT_STAGING_DIR/usr/bin/out.txt"
"""
"#;
    fs::write(ws.join("Craft.toml"), root_manifest_raw).unwrap();
    let root_manifest = Manifest::load(&ws.join("Craft.toml")).unwrap();

    let mut regs: BTreeMap<String, Box<dyn craft::registry::Registry>> = BTreeMap::new();
    regs.insert(
        "local".to_string(),
        Box::new(LocalDirRegistry::new("local", &reg_root)),
    );
    let reg_set = RegistrySet::from_registries(regs, Some("local".to_string()));
    let http: Arc<dyn HttpClient> = Arc::new(MockHttp {
        seen_if_none_match: Mutex::new(Vec::new()),
    });

    let host_triple = "x86_64-unknown-linux-gnu";
    let target_triple = "mock-linux-gnu";
    let host_profile = TargetProfile::native(host_triple, None);
    let target_profile = TargetProfile::for_target(target_triple, host_triple, None);
    let layout = Layout::new(&ws, host_triple, target_triple);

    let mut graph = resolve(
        &root_manifest,
        &ResolveOptions {
            root_dir: &ws,
            host_triple,
            target_triple,
            cli_features: &[],
            no_default_features: false,
            registries: &reg_set,
            cache: &cache,
            lockfile: None,
            offline: true,
        },
    )
    .unwrap();

    let tree = render_tree(&graph);
    assert!(tree.contains("[host] codegen v1.0.0 [host]"));
    assert!(tree.contains("[build] libhdr v1.0.0 [mock-linux-gnu]"));

    let opts = BuildOptions {
        layout: &layout,
        host_profile: &host_profile,
        target_profile: &target_profile,
        cache: &cache,
        http: Arc::clone(&http),
        jobs: 2,
        offline: true,
        force: false,
    };

    // First build builds all 3 packages.
    let s1 = build_graph(&mut graph, &opts).unwrap();
    assert_eq!(s1.built.len(), 3);
    assert!(layout.host_prefix.join("usr/bin/mygen").exists());
    assert!(layout.target_sysroot.join("usr/include/hdr.h").exists());
    // `.la` file must be stripped!
    assert!(!layout.target_sysroot.join("usr/lib/libhdr.la").exists());

    let out = fs::read_to_string(layout.target_sysroot.join("usr/bin/out.txt")).unwrap();
    assert!(out.contains("generated-by-host-codegen"));
    if tool_exists("patch") {
        assert!(out.contains("patched"));
    }
    assert!(out.contains("tls=openssl"));
    assert!(out.contains("v1"));

    // Lockfile check.
    let lock = graph.to_lockfile();
    assert_eq!(lock.packages.len(), 3);
    assert!(lock.ensure_matches(Some(&lock)).is_ok());

    // Second build skips all 3 packages (incremental!).
    let s2 = build_graph(&mut graph, &opts).unwrap();
    assert_eq!(s2.built.len(), 0);
    assert_eq!(s2.skipped.len(), 3);

    // Editing a local source file invalidates fingerprint and rebuilds root `app` only!
    fs::write(ws.join("data.txt"), "v2").unwrap();
    let s3 = build_graph(&mut graph, &opts).unwrap();
    assert_eq!(s3.built.len(), 1);
    assert_eq!(s3.built[0].name, "app");
    let out_v2 = fs::read_to_string(layout.target_sysroot.join("usr/bin/out.txt")).unwrap();
    assert!(out_v2.contains("v2"));

    // `--force` rebuilds everything.
    let force_opts = BuildOptions { force: true, ..opts };
    let s4 = build_graph(&mut graph, &force_opts).unwrap();
    assert_eq!(s4.built.len(), 3);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn staging_install_cleans_stale_files_strips_la_and_warns_on_collisions() {
    let tmp = make_temp_dir("staging");
    let prefix = tmp.join("prefix");
    let stg_a = tmp.join("stg_a");
    let stg_b = tmp.join("stg_b");

    fs::create_dir_all(stg_a.join("usr/include")).unwrap();
    fs::create_dir_all(stg_a.join("usr/lib")).unwrap();
    fs::create_dir_all(stg_a.join("usr/share/info")).unwrap();
    fs::write(stg_a.join("usr/include/old.h"), "old").unwrap();
    fs::write(stg_a.join("usr/include/shared.h"), "from-a").unwrap();
    fs::write(stg_a.join("usr/lib/foo.la"), "la").unwrap();
    fs::write(stg_a.join("usr/share/info/dir"), "info-a").unwrap();

    assert_eq!(strip_libtool_la_files(&stg_a).unwrap(), 1);
    assert!(!stg_a.join("usr/lib/foo.la").exists());

    let w1 = install_staging(&stg_a, &prefix, "pkg-a", "1.0.0").unwrap();
    assert!(w1.is_empty());
    assert!(prefix.join("usr/include/old.h").exists());
    // Benign shared metadata ignored.
    assert!(!prefix.join("usr/share/info/dir").exists());
    assert!(files_manifest_path(&prefix, "pkg-a", "1.0.0").exists());

    // Reinstall pkg-a without `old.h` -> stale file removed!
    let stg_a2 = tmp.join("stg_a2");
    fs::create_dir_all(stg_a2.join("usr/include")).unwrap();
    fs::write(stg_a2.join("usr/include/shared.h"), "from-a2").unwrap();
    install_staging(&stg_a2, &prefix, "pkg-a", "1.0.0").unwrap();
    assert!(!prefix.join("usr/include/old.h").exists());
    assert!(prefix.join("usr/include/shared.h").exists());

    // pkg-b collides on `usr/include/shared.h` -> warns!
    fs::create_dir_all(stg_b.join("usr/include")).unwrap();
    fs::write(stg_b.join("usr/include/shared.h"), "from-b").unwrap();
    let w2 = install_staging(&stg_b, &prefix, "pkg-b", "1.0.0").unwrap();
    assert_eq!(w2.len(), 1);
    assert!(w2[0].contains("file collision"));

    let _ = fs::remove_dir_all(&tmp);
}
