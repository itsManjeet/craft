use craft::adapter::{autodetect, cmake, get_adapter, meson};
use craft::manifest::AdapterKind;
use craft::target::TargetProfile;
use std::fs;
use std::path::Path;

fn make_temp_dir(label: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!(
        "craft-adp-{label}-{}-{}",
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

#[test]
fn autodetect_priority_and_empty_error() {
    let dir = make_temp_dir("detect");
    assert!(autodetect(&dir).is_err());

    fs::write(dir.join("Makefile"), "").unwrap();
    assert_eq!(autodetect(&dir).unwrap(), AdapterKind::Make);

    fs::write(dir.join("go.mod"), "").unwrap();
    assert_eq!(autodetect(&dir).unwrap(), AdapterKind::Go);

    fs::write(dir.join("Cargo.toml"), "").unwrap();
    assert_eq!(autodetect(&dir).unwrap(), AdapterKind::Cargo);

    fs::write(dir.join("configure.ac"), "").unwrap();
    assert_eq!(autodetect(&dir).unwrap(), AdapterKind::Autotools);

    fs::write(dir.join("CMakeLists.txt"), "").unwrap();
    assert_eq!(autodetect(&dir).unwrap(), AdapterKind::Cmake);

    fs::write(dir.join("meson.build"), "").unwrap();
    assert_eq!(autodetect(&dir).unwrap(), AdapterKind::Meson);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn default_out_of_tree_matches_adapter_expectations() {
    assert!(get_adapter(AdapterKind::Meson).unwrap().default_out_of_tree());
    assert!(get_adapter(AdapterKind::Cmake).unwrap().default_out_of_tree());
    assert!(!get_adapter(AdapterKind::Autotools).unwrap().default_out_of_tree());
    assert!(!get_adapter(AdapterKind::Make).unwrap().default_out_of_tree());
    assert!(!get_adapter(AdapterKind::Cargo).unwrap().default_out_of_tree());
    assert!(!get_adapter(AdapterKind::Go).unwrap().default_out_of_tree());
    assert!(!get_adapter(AdapterKind::Script).unwrap().default_out_of_tree());
}

#[test]
fn generates_meson_cross_and_cmake_toolchain_files() {
    let profile = TargetProfile::for_target("aarch64-linux-gnu", "x86_64-unknown-linux-gnu", None);
    let sysroot = Path::new("/work/target/aarch64-linux-gnu/sysroot");

    let cross_ini = meson::render_cross_file(&profile, sysroot);
    assert!(cross_ini.contains("c = 'aarch64-linux-gnu-gcc'"));
    assert!(cross_ini.contains("cpu_family = 'aarch64'"));
    assert!(cross_ini.contains("sys_root = '/work/target/aarch64-linux-gnu/sysroot'"));

    let toolchain = cmake::render_toolchain_file(&profile, sysroot);
    assert!(toolchain.contains("set(CMAKE_SYSTEM_NAME Linux)"));
    assert!(toolchain.contains("set(CMAKE_SYSTEM_PROCESSOR aarch64)"));
    assert!(toolchain.contains("set(CMAKE_C_COMPILER aarch64-linux-gnu-gcc)"));
    assert!(toolchain.contains("set(CMAKE_SYSROOT \"/work/target/aarch64-linux-gnu/sysroot\")"));
}
