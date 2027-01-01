use craft::adapter::get_adapter;
use craft::features::{
    FeatureOrigin, FeatureRequest, ResolvedFeatures, parse_feature_assignment,
};
use craft::manifest::{AdapterKind, FeatureDeps, FeatureDetail, FeatureSpec, FeatureValue};
use std::collections::BTreeMap;

#[test]
fn default_adapter_feature_translation() {
    let bool_false = FeatureValue::Bool(false);
    let bool_true = FeatureValue::Bool(true);
    let tls_val = FeatureValue::Str("openssl".to_string());
    let tls_none = FeatureValue::Str("none".to_string());

    let meson = get_adapter(AdapterKind::Meson).unwrap();
    assert_eq!(meson.feature_args("static", &bool_false), vec!["-Dstatic=false"]);
    assert_eq!(meson.feature_args("tls", &tls_val), vec!["-Dtls=openssl"]);

    let cmake = get_adapter(AdapterKind::Cmake).unwrap();
    assert_eq!(
        cmake.feature_args("BUILD_SHARED_LIBS", &bool_false),
        vec!["-DBUILD_SHARED_LIBS=OFF"]
    );
    assert_eq!(cmake.feature_args("tls", &tls_val), vec!["-Dtls=openssl"]);

    let auto = get_adapter(AdapterKind::Autotools).unwrap();
    assert_eq!(auto.feature_args("static", &bool_false), vec!["--disable-static"]);
    assert_eq!(auto.feature_args("static", &bool_true), vec!["--enable-static"]);
    assert_eq!(auto.feature_args("tls", &tls_val), vec!["--with-tls=openssl"]);
    assert_eq!(auto.feature_args("tls", &tls_none), vec!["--without-tls"]);

    let make = get_adapter(AdapterKind::Make).unwrap();
    assert_eq!(make.feature_args("static-lib", &bool_true), vec!["STATIC_LIB=1"]);
    assert_eq!(make.feature_args("tls", &tls_val), vec!["TLS=openssl"]);

    let cargo = get_adapter(AdapterKind::Cargo).unwrap();
    assert_eq!(cargo.feature_args("tls", &bool_true), vec!["--features", "tls"]);
    assert!(cargo.feature_args("tls", &bool_false).is_empty());

    let go = get_adapter(AdapterKind::Go).unwrap();
    assert_eq!(go.feature_args("netgo", &bool_true), vec!["-tags", "netgo"]);
    assert!(go.feature_args("netgo", &bool_false).is_empty());
}

#[test]
fn structured_feature_templates_adapters_and_depends() {
    let mut adapters = BTreeMap::new();
    adapters.insert(AdapterKind::Meson, vec!["-Dtls_backend={value}".to_string()]);

    let mut by_value = BTreeMap::new();
    by_value.insert("openssl".to_string(), vec!["openssl".to_string()]);
    by_value.insert("gnutls".to_string(), vec!["gnutls".to_string()]);

    let mut env_map = BTreeMap::new();
    env_map.insert("TLS_MODE".to_string(), "{value}".to_string());

    let specs = BTreeMap::from([(
        "tls".to_string(),
        FeatureSpec::Detailed(FeatureDetail {
            default: FeatureValue::Str("openssl".to_string()),
            values: vec!["openssl".into(), "gnutls".into(), "none".into()],
            option: vec!["-Dtls={value}".to_string()],
            disabled_option: vec!["-Dtls=disabled".to_string()],
            adapters,
            depends: Some(FeatureDeps::ByValue(by_value)),
            cflags: vec!["-DUSE_TLS={value}".to_string()],
            ldflags: vec![],
            env: env_map,
        }),
    )]);

    let mut resolved = ResolvedFeatures::default();
    resolved
        .apply(FeatureRequest {
            name: "tls".into(),
            value: FeatureValue::Str("gnutls".into()),
            origin: FeatureOrigin::Explicit,
            requester: "app".into(),
        })
        .unwrap();

    assert_eq!(resolved.active_depends(&specs), vec!["gnutls"]);
    assert_eq!(
        resolved.render_adapter_args(&specs, AdapterKind::Meson, |_, _| vec![]),
        vec!["-Dtls_backend=gnutls"]
    );
    assert_eq!(
        resolved.render_adapter_args(&specs, AdapterKind::Cmake, |_, _| vec![]),
        vec!["-Dtls=gnutls"]
    );

    let (cflags, _ldflags, env) = resolved.render_flags_and_env(&specs);
    assert_eq!(cflags, vec!["-DUSE_TLS=gnutls"]);
    assert_eq!(env.get("CRAFT_FEATURE_TLS").unwrap(), "gnutls");
    assert_eq!(env.get("TLS_MODE").unwrap(), "gnutls");

    // Verify disabled_option activates for "none".
    let mut disabled = ResolvedFeatures::default();
    disabled
        .apply(FeatureRequest {
            name: "tls".into(),
            value: FeatureValue::Str("none".into()),
            origin: FeatureOrigin::Explicit,
            requester: "app".into(),
        })
        .unwrap();
    assert!(disabled.active_depends(&specs).is_empty());
    assert_eq!(
        disabled.render_adapter_args(&specs, AdapterKind::Cmake, |_, _| vec![]),
        vec!["-Dtls=disabled"]
    );
}

#[test]
fn depends_list_supports_value_template() {
    let specs = BTreeMap::from([(
        "tls".to_string(),
        FeatureSpec::Detailed(FeatureDetail {
            default: FeatureValue::Str("openssl".to_string()),
            values: vec![],
            option: vec!["-Dtls={value}".to_string()],
            disabled_option: vec![],
            adapters: BTreeMap::new(),
            depends: Some(FeatureDeps::List(vec!["{value}".to_string()])),
            cflags: vec![],
            ldflags: vec![],
            env: BTreeMap::new(),
        }),
    )]);

    let mut r = ResolvedFeatures::default();
    r.apply(FeatureRequest {
        name: "tls".into(),
        value: FeatureValue::Str("openssl".into()),
        origin: FeatureOrigin::Default,
        requester: "pkg".into(),
    })
    .unwrap();
    assert_eq!(r.active_depends(&specs), vec!["openssl"]);

    let mut none_r = ResolvedFeatures::default();
    none_r
        .apply(FeatureRequest {
            name: "tls".into(),
            value: FeatureValue::Str("none".into()),
            origin: FeatureOrigin::Explicit,
            requester: "pkg".into(),
        })
        .unwrap();
    assert!(none_r.active_depends(&specs).is_empty());
}

#[test]
fn feature_origin_precedence_and_conflict_detection() {
    let mut rf = ResolvedFeatures::default();
    rf.apply(FeatureRequest {
        name: "static".into(),
        value: FeatureValue::Bool(false),
        origin: FeatureOrigin::Default,
        requester: "foo default".into(),
    })
    .unwrap();

    // Explicit overrides Default with no conflict.
    rf.apply(FeatureRequest {
        name: "static".into(),
        value: FeatureValue::Bool(true),
        origin: FeatureOrigin::Explicit,
        requester: "bar".into(),
    })
    .unwrap();
    assert_eq!(rf.values["static"], FeatureValue::Bool(true));

    // Conflicting Explicit errors cleanly.
    let err = rf
        .apply(FeatureRequest {
            name: "static".into(),
            value: FeatureValue::Bool(false),
            origin: FeatureOrigin::Explicit,
            requester: "baz".into(),
        })
        .unwrap_err();
    assert!(err.to_string().contains("conflicting explicit feature"));

    // RootOverride beats Explicit.
    rf.apply(FeatureRequest {
        name: "static".into(),
        value: FeatureValue::Bool(false),
        origin: FeatureOrigin::RootOverride,
        requester: "root".into(),
    })
    .unwrap();
    assert_eq!(rf.values["static"], FeatureValue::Bool(false));
}

#[test]
fn parse_feature_assignments() {
    assert_eq!(
        parse_feature_assignment("static").unwrap(),
        ("static".into(), FeatureValue::Bool(true))
    );
    assert_eq!(
        parse_feature_assignment("-static").unwrap(),
        ("static".into(), FeatureValue::Bool(false))
    );
    assert_eq!(
        parse_feature_assignment("static=false").unwrap(),
        ("static".into(), FeatureValue::Bool(false))
    );
    assert_eq!(
        parse_feature_assignment("tls=gnutls").unwrap(),
        ("tls".into(), FeatureValue::Str("gnutls".into()))
    );
}
