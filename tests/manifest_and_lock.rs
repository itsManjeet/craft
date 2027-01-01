use craft::lockfile::{LockedPackage, LockedSource, Lockfile};
use craft::manifest::{AdapterKind, FeatureDeps, FeatureSpec, FeatureValue, Manifest};
use semver::Version;
use std::collections::BTreeMap;

#[test]
fn parse_minimal_manifest() {
    let raw = r#"
[package]
name = "hello"
version = "0.1.0"
about = "A tiny package"
"#;
    let manifest: Manifest = toml::from_str(raw).unwrap();
    manifest.validate().unwrap();
    let pkg = manifest.package_meta().unwrap();
    assert_eq!(pkg.name, "hello");
    assert_eq!(pkg.version, Version::new(0, 1, 0));
    assert_eq!(manifest.build.adapter, AdapterKind::Auto);
    assert!(manifest.build.sources.is_empty());
}

#[test]
fn parse_full_manifest_multi_source_and_typed_features() {
    let raw = r#"
[package]
name = "curl-demo"
version = "8.11.0"
about = "Demo manifest"
license = "MIT"

[dependencies]
zlib = "^1.3"
openssl = { version = "^3.0", optional = true, features = ["static=false"] }
gnutls = { version = "^3.8", optional = true }
local_lib = { path = "../local_lib" }
git_lib = { git = "https://example.com/lib.git", tag = "v1.0" }

[build-dependencies]
linux-headers = "6.6"

[host-dependencies]
meson = ">=1.3"

[feature-overrides]
openssl = { static = false }

[features]
static = false
compression = "zlib"

[features.tls]
default = "openssl"
values = ["openssl", "gnutls", "none"]
option = ["-Dtls={value}"]
disabled_option = ["-Dtls=none"]
depends = { openssl = ["openssl"], gnutls = ["gnutls"] }
cflags = ["-DUSE_TLS"]
env = { TLS_BACKEND = "{value}" }

[features.tls.adapters]
autotools = ["--with-tls={value}"]
meson = ["-Dtls={value}"]

[build]
adapter = "auto"
configure = ["--foo"]
sources = [
    { uri = "https://example.com/pkg.tar.xz", sha256 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef", strip = 1 },
    { git = "https://example.com/extra.git", commit = "deadbeef", dest = "extra" },
    { path = "patches/0001-fix.patch", patch = true },
    { uri = "https://example.com/cacert.pem", noextract = true, dest = "certs/cacert.pem" },
]
"#;
    let manifest: Manifest = toml::from_str(raw).unwrap();
    manifest.validate().unwrap();
    assert_eq!(manifest.build.sources.len(), 4);
    assert!(manifest.build.sources[2].patch);
    assert!(manifest.build.sources[3].noextract);

    match manifest.features.get("tls").unwrap() {
        FeatureSpec::Detailed(d) => {
            assert_eq!(d.default, FeatureValue::Str("openssl".to_string()));
            assert!(matches!(d.depends, Some(FeatureDeps::ByValue(_))));
            assert_eq!(
                d.adapters.get(&AdapterKind::Autotools).unwrap(),
                &vec!["--with-tls={value}".to_string()]
            );
        }
        other => panic!("expected detailed feature, got {other:?}"),
    }

    assert_eq!(
        manifest.feature_overrides["openssl"]["static"],
        FeatureValue::Bool(false)
    );
}

#[test]
fn reject_invalid_source_and_feature_values() {
    let bad_source = r#"
[package]
name = "bad"
version = "0.1.0"

[build]
sources = [
    { uri = "https://example.com/a.tar.gz", git = "https://example.com/a.git" },
]
"#;
    let m: Manifest = toml::from_str(bad_source).unwrap();
    assert!(m.validate().is_err());

    let bad_patch_git = r#"
[package]
name = "bad"
version = "0.1.0"

[build]
sources = [
    { git = "https://example.com/a.git", patch = true },
]
"#;
    let m: Manifest = toml::from_str(bad_patch_git).unwrap();
    assert!(m.validate().is_err());

    let bad_feature = r#"
[package]
name = "bad"
version = "0.1.0"

[features.tls]
default = "boringssl"
values = ["openssl", "gnutls", "none"]
"#;
    let m: Manifest = toml::from_str(bad_feature).unwrap();
    assert!(m.validate().is_err());

    let bad_dep_key = r#"
[package]
name = "bad"
version = "0.1.0"

[features.tls]
default = "openssl"
values = ["openssl", "none"]
depends = { gnutls = ["gnutls"] }
"#;
    let m: Manifest = toml::from_str(bad_dep_key).unwrap();
    assert!(m.validate().is_err());
}

#[test]
fn lockfile_roundtrip_and_locked_check() {
    let p1 = LockedPackage {
        name: "zlib".to_string(),
        version: Version::new(1, 3, 1),
        source: "registry+local".to_string(),
        sources: vec![LockedSource {
            kind: "uri".to_string(),
            location: "https://example.com/zlib.tar.xz".to_string(),
            sha256: Some("abcd".repeat(16)),
            commit: None,
        }],
        features: BTreeMap::from([("static".to_string(), FeatureValue::Bool(false))]),
        dependencies: vec![],
        build_dependencies: vec![],
        host_dependencies: vec![],
    };
    let p2 = LockedPackage {
        name: "app".to_string(),
        version: Version::new(0, 1, 0),
        source: "root".to_string(),
        sources: vec![],
        features: BTreeMap::new(),
        dependencies: vec!["zlib 1.3.1".to_string(), "zlib 1.3.1".to_string()],
        build_dependencies: vec![],
        host_dependencies: vec![],
    };

    let lock = Lockfile::new(vec![p1, p2]);
    assert_eq!(lock.packages[0].name, "app");
    assert_eq!(lock.packages[0].dependencies.len(), 1);

    let encoded = lock.to_toml_string().unwrap();
    assert!(!encoded.contains("sources = []"));
    assert!(!encoded.contains("build-dependencies = []"));
    assert!(!encoded.contains("host-dependencies = []"));
    assert!(!encoded.contains("[package.features]\n\n"));
    let decoded: Lockfile = toml::from_str(&encoded).unwrap();
    assert_eq!(lock, decoded);
    assert!(lock.ensure_matches(Some(&decoded)).is_ok());
    assert!(lock.ensure_matches(None).is_err());
}
