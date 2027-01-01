use crate::config::TargetProfileConfig;
use crate::process::{CmdSpec, run_allow_fail};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Platform {
    /// Build machine (host tools).
    Host,
    /// Final target machine.
    Target(String),
}

impl Platform {
    pub fn is_host(&self) -> bool {
        matches!(self, Self::Host)
    }

    pub fn label<'a>(&'a self, host_triple: &'a str) -> String {
        match self {
            Self::Host => format!("host ({host_triple})"),
            Self::Target(t) => t.clone(),
        }
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Host => f.write_str("host"),
            Self::Target(t) => f.write_str(t),
        }
    }
}

#[derive(Debug, Clone)]
pub struct TargetProfile {
    pub triple: String,
    pub host_triple: String,
    pub is_cross: bool,
    pub cc: String,
    pub cxx: String,
    pub ar: String,
    pub ranlib: String,
    pub ld: Option<String>,
    pub strip: String,
    pub pkg_config: String,
    pub sysroot: Option<PathBuf>,
    pub rust_target: String,
    pub go_os: String,
    pub go_arch: String,
    pub cpu_family: String,
    pub cpu: String,
    pub system: String,
    pub endian: String,
    pub extra_env: BTreeMap<String, String>,
}

impl TargetProfile {
    pub fn native(host_triple: &str, cfg: Option<&TargetProfileConfig>) -> Self {
        let (cpu_family, cpu, system, go_os, go_arch) = parse_triple_hints(host_triple);
        let mut profile = Self {
            triple: host_triple.to_string(),
            host_triple: host_triple.to_string(),
            is_cross: false,
            cc: std::env::var("CC").unwrap_or_else(|_| "cc".to_string()),
            cxx: std::env::var("CXX").unwrap_or_else(|_| "c++".to_string()),
            ar: std::env::var("AR").unwrap_or_else(|_| "ar".to_string()),
            ranlib: std::env::var("RANLIB").unwrap_or_else(|_| "ranlib".to_string()),
            ld: std::env::var("LD").ok(),
            strip: std::env::var("STRIP").unwrap_or_else(|_| "strip".to_string()),
            pkg_config: std::env::var("PKG_CONFIG").unwrap_or_else(|_| "pkg-config".to_string()),
            sysroot: None,
            rust_target: host_triple.to_string(),
            go_os,
            go_arch,
            cpu_family,
            cpu,
            system,
            endian: "little".to_string(),
            extra_env: BTreeMap::new(),
        };
        if let Some(c) = cfg {
            profile.apply_override(c);
        }
        profile
    }

    pub fn for_target(
        target_triple: &str,
        host_triple: &str,
        cfg: Option<&TargetProfileConfig>,
    ) -> Self {
        if target_triple == host_triple {
            return Self::native(host_triple, cfg);
        }
        let (cpu_family, cpu, system, go_os, go_arch) = parse_triple_hints(target_triple);
        let prefix = format!("{target_triple}-");
        let mut profile = Self {
            triple: target_triple.to_string(),
            host_triple: host_triple.to_string(),
            is_cross: true,
            cc: format!("{prefix}gcc"),
            cxx: format!("{prefix}g++"),
            ar: format!("{prefix}ar"),
            ranlib: format!("{prefix}ranlib"),
            ld: Some(format!("{prefix}ld")),
            strip: format!("{prefix}strip"),
            pkg_config: "pkg-config".to_string(),
            sysroot: None,
            rust_target: infer_rust_target(target_triple),
            go_os,
            go_arch,
            cpu_family,
            cpu,
            system,
            endian: "little".to_string(),
            extra_env: BTreeMap::new(),
        };
        if let Some(c) = cfg {
            profile.apply_override(c);
        }
        profile
    }

    fn apply_override(&mut self, cfg: &TargetProfileConfig) {
        if let Some(ref v) = cfg.cc {
            self.cc = v.clone();
        }
        if let Some(ref v) = cfg.cxx {
            self.cxx = v.clone();
        }
        if let Some(ref v) = cfg.ar {
            self.ar = v.clone();
        }
        if let Some(ref v) = cfg.ranlib {
            self.ranlib = v.clone();
        }
        if let Some(ref v) = cfg.ld {
            self.ld = Some(v.clone());
        }
        if let Some(ref v) = cfg.strip {
            self.strip = v.clone();
        }
        if let Some(ref v) = cfg.pkg_config {
            self.pkg_config = v.clone();
        }
        if let Some(ref v) = cfg.sysroot {
            self.sysroot = Some(v.clone());
        }
        if let Some(ref v) = cfg.rust_target {
            self.rust_target = v.clone();
        }
        if let Some(ref v) = cfg.go_os {
            self.go_os = v.clone();
        }
        if let Some(ref v) = cfg.go_arch {
            self.go_arch = v.clone();
        }
        if let Some(ref v) = cfg.cpu_family {
            self.cpu_family = v.clone();
        }
        if let Some(ref v) = cfg.cpu {
            self.cpu = v.clone();
        }
        if let Some(ref v) = cfg.system {
            self.system = v.clone();
        }
        if let Some(ref v) = cfg.endian {
            self.endian = v.clone();
        }
        for (k, v) in &cfg.env {
            self.extra_env.insert(k.clone(), v.clone());
        }
    }

    pub fn fingerprint_string(&self) -> String {
        format!(
            "triple={}|cross={}|cc={}|cxx={}|ar={}|sysroot={}|rust={}|go={}/{}",
            self.triple,
            self.is_cross,
            self.cc,
            self.cxx,
            self.ar,
            self.sysroot
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            self.rust_target,
            self.go_os,
            self.go_arch
        )
    }
}

#[derive(Debug, Clone)]
pub struct Layout {
    pub target_root: PathBuf,
    pub host_prefix: PathBuf,
    pub target_sysroot: PathBuf,
    pub host_build_root: PathBuf,
    pub target_build_root: PathBuf,
    pub host_staging_root: PathBuf,
    pub target_staging_root: PathBuf,
    pub host_stamps: PathBuf,
    pub target_stamps: PathBuf,
    pub is_cross: bool,
}

impl Layout {
    pub fn new(workspace_root: &Path, host_triple: &str, target_triple: &str) -> Self {
        let target_root = workspace_root.join("target");
        let is_cross = host_triple != target_triple;

        if !is_cross {
            let base = target_root.join(host_triple);
            let prefix = base.join("prefix");
            let build = base.join("build");
            let staging = base.join("staging");
            let stamps = base.join("stamps");
            Self {
                target_root,
                host_prefix: prefix.clone(),
                target_sysroot: prefix,
                host_build_root: build.clone(),
                target_build_root: build,
                host_staging_root: staging.clone(),
                target_staging_root: staging,
                host_stamps: stamps.clone(),
                target_stamps: stamps,
                is_cross: false,
            }
        } else {
            let host_base = target_root.join("host");
            let tgt_base = target_root.join(target_triple);
            Self {
                target_root,
                host_prefix: host_base.join("prefix"),
                target_sysroot: tgt_base.join("sysroot"),
                host_build_root: host_base.join("build"),
                target_build_root: tgt_base.join("build"),
                host_staging_root: host_base.join("staging"),
                target_staging_root: tgt_base.join("staging"),
                host_stamps: host_base.join("stamps"),
                target_stamps: tgt_base.join("stamps"),
                is_cross: true,
            }
        }
    }

    pub fn prefix_for(&self, platform: &Platform) -> &Path {
        if platform.is_host() {
            &self.host_prefix
        } else {
            &self.target_sysroot
        }
    }

    pub fn build_dir_for(&self, platform: &Platform, pkg: &str, ver: &str) -> PathBuf {
        let root = if platform.is_host() {
            &self.host_build_root
        } else {
            &self.target_build_root
        };
        root.join(format!("{pkg}-{ver}"))
    }

    pub fn staging_dir_for(&self, platform: &Platform, pkg: &str, ver: &str) -> PathBuf {
        let root = if platform.is_host() {
            &self.host_staging_root
        } else {
            &self.target_staging_root
        };
        root.join(format!("{pkg}-{ver}"))
    }

    pub fn stamp_path_for(&self, platform: &Platform, pkg: &str, ver: &str) -> PathBuf {
        let root = if platform.is_host() {
            &self.host_stamps
        } else {
            &self.target_stamps
        };
        root.join(format!("{pkg}-{ver}.stamp"))
    }
}

pub fn detect_host_triple() -> String {
    if let Ok(out) = run_allow_fail(&CmdSpec::new("rustc").arg("-vV")) {
        if out.status_code == Some(0) {
            for line in out.stdout.lines() {
                if let Some(rest) = line.strip_prefix("host:") {
                    let triple = rest.trim();
                    if !triple.is_empty() {
                        return triple.to_string();
                    }
                }
            }
        }
    }
    let arch = std::env::consts::ARCH;
    let os = match std::env::consts::OS {
        "linux" => "unknown-linux-gnu",
        "macos" => "apple-darwin",
        "windows" => "pc-windows-msvc",
        other => other,
    };
    format!("{arch}-{os}")
}

/// Constructs build environment variables implementing the agreed prefix/sysroot/RPATH strategy.
pub fn build_env(
    profile: &TargetProfile,
    layout: &Layout,
    is_host_build: bool,
    extra_cflags: &[String],
    extra_ldflags: &[String],
    extra_env: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();

    // Always prepend host-prefix bin dirs so host-dependencies are runnable.
    let current_path = std::env::var("PATH").unwrap_or_default();
    let host_usr_bin = layout.host_prefix.join("usr").join("bin");
    let host_bin = layout.host_prefix.join("bin");
    env.insert(
        "PATH".to_string(),
        format!(
            "{}:{}:{current_path}",
            host_usr_bin.display(),
            host_bin.display()
        ),
    );

    let host_usr_lib = layout.host_prefix.join("usr").join("lib");
    let host_lib = layout.host_prefix.join("lib");
    let lib_var = if cfg!(target_os = "macos") {
        "DYLD_LIBRARY_PATH"
    } else {
        "LD_LIBRARY_PATH"
    };
    let prev_lib = std::env::var(lib_var).unwrap_or_default();
    let host_lib_path = if prev_lib.is_empty() {
        format!("{}:{}", host_usr_lib.display(), host_lib.display())
    } else {
        format!(
            "{}:{}:{prev_lib}",
            host_usr_lib.display(),
            host_lib.display()
        )
    };
    env.insert(lib_var.to_string(), host_lib_path);

    let mut cflags = extra_cflags.to_vec();
    let mut ldflags = extra_ldflags.to_vec();

    if is_host_build || !profile.is_cross {
        // Host/native builds: ensure tools in prefix/usr/bin locate prefix/usr/lib via $ORIGIN/../lib.
        if !ldflags.iter().any(|f| f.contains("-rpath")) {
            ldflags.push("-Wl,-rpath,$ORIGIN/../lib".to_string());
        }
        let pc_libdir = format!(
            "{}:{}:{}",
            layout.host_prefix.join("usr/lib/pkgconfig").display(),
            layout.host_prefix.join("lib/pkgconfig").display(),
            layout.host_prefix.join("usr/share/pkgconfig").display(),
        );
        env.insert("PKG_CONFIG_LIBDIR".to_string(), pc_libdir);
        env.insert(
            "PKG_CONFIG_SYSROOT_DIR".to_string(),
            layout.host_prefix.display().to_string(),
        );
    } else {
        // Cross target builds: isolate pkg-config & compiler flags to the target sysroot.
        let sysroot = profile
            .sysroot
            .as_deref()
            .unwrap_or(&layout.target_sysroot);
        let pc_libdir = format!(
            "{}:{}:{}",
            sysroot.join("usr/lib/pkgconfig").display(),
            sysroot.join("lib/pkgconfig").display(),
            sysroot.join("usr/share/pkgconfig").display(),
        );
        env.insert("PKG_CONFIG_DIR".to_string(), String::new());
        env.insert("PKG_CONFIG_LIBDIR".to_string(), pc_libdir);
        env.insert(
            "PKG_CONFIG_SYSROOT_DIR".to_string(),
            sysroot.display().to_string(),
        );
        if profile.sysroot.is_some() {
            cflags.push(format!("--sysroot={}", sysroot.display()));
            ldflags.push(format!("--sysroot={}", sysroot.display()));
        }
    }

    env.insert("CC".to_string(), profile.cc.clone());
    env.insert("CXX".to_string(), profile.cxx.clone());
    env.insert("AR".to_string(), profile.ar.clone());
    env.insert("RANLIB".to_string(), profile.ranlib.clone());
    env.insert("STRIP".to_string(), profile.strip.clone());
    env.insert("PKG_CONFIG".to_string(), profile.pkg_config.clone());
    if let Some(ref ld) = profile.ld {
        env.insert("LD".to_string(), ld.clone());
    }

    if !cflags.is_empty() {
        env.insert("CFLAGS".to_string(), cflags.join(" "));
        env.insert("CXXFLAGS".to_string(), cflags.join(" "));
    }
    if !ldflags.is_empty() {
        env.insert("LDFLAGS".to_string(), ldflags.join(" "));
    }

    env.insert("CRAFT_TARGET_TRIPLE".to_string(), profile.triple.clone());
    env.insert("CRAFT_HOST_TRIPLE".to_string(), profile.host_triple.clone());
    env.insert(
        "CRAFT_HOST_PREFIX".to_string(),
        layout.host_prefix.display().to_string(),
    );
    env.insert(
        "CRAFT_SYSROOT".to_string(),
        layout.target_sysroot.display().to_string(),
    );
    env.insert("CRAFT_PREFIX".to_string(), "/usr".to_string());

    for (k, v) in &profile.extra_env {
        env.insert(k.clone(), v.clone());
    }
    for (k, v) in extra_env {
        env.insert(k.clone(), v.clone());
    }

    env
}

pub fn parse_triple_hints(triple: &str) -> (String, String, String, String, String) {
    let lower = triple.to_ascii_lowercase();
    let arch_part = lower.split('-').next().unwrap_or("x86_64");
    let (cpu_family, go_arch) = match arch_part {
        "x86_64" | "amd64" => ("x86_64", "amd64"),
        "aarch64" | "arm64" => ("aarch64", "arm64"),
        "arm" | "armv7" | "armv7l" => ("arm", "arm"),
        "i386" | "i586" | "i686" | "x86" => ("x86", "386"),
        "riscv64" | "riscv64gc" => ("riscv64", "riscv64"),
        other => (other, other),
    };
    let (system, go_os) = if lower.contains("darwin") {
        ("darwin", "darwin")
    } else if lower.contains("windows") {
        ("windows", "windows")
    } else if lower.contains("freebsd") {
        ("freebsd", "freebsd")
    } else {
        ("linux", "linux")
    };
    (
        cpu_family.to_string(),
        cpu_family.to_string(),
        system.to_string(),
        go_os.to_string(),
        go_arch.to_string(),
    )
}

fn infer_rust_target(triple: &str) -> String {
    match triple {
        "x86_64-linux-gnu" => "x86_64-unknown-linux-gnu".to_string(),
        "x86_64-linux-musl" => "x86_64-unknown-linux-musl".to_string(),
        "aarch64-linux-gnu" => "aarch64-unknown-linux-gnu".to_string(),
        "aarch64-linux-musl" => "aarch64-unknown-linux-musl".to_string(),
        "riscv64-linux-gnu" => "riscv64gc-unknown-linux-gnu".to_string(),
        "arm-linux-gnueabihf" => "armv7-unknown-linux-gnueabihf".to_string(),
        other => other.to_string(),
    }
}
