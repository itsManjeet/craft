use crate::adapter::{Adapter, BuildContext};
use crate::error::{CraftError, Result};
use crate::manifest::{AdapterKind, FeatureValue};
use crate::process::{CmdSpec, run};
use crate::target::TargetProfile;
use std::fs;
use std::path::Path;

pub struct CMakeAdapter;

impl Adapter for CMakeAdapter {
    fn kind(&self) -> AdapterKind {
        AdapterKind::Cmake
    }

    fn default_out_of_tree(&self) -> bool {
        true
    }

    fn feature_args(&self, name: &str, value: &FeatureValue) -> Vec<String> {
        let v = match value {
            FeatureValue::Bool(true) => "ON",
            FeatureValue::Bool(false) => "OFF",
            FeatureValue::Str(s) => s.as_str(),
        };
        // Preserve exact key casing because CMake `-D` variables are case-sensitive.
        vec![format!("-D{name}={v}")]
    }

    fn run(&self, ctx: &BuildContext<'_>) -> Result<()> {
        let src_dir = ctx.effective_source_dir();
        let build_dir = ctx.work_dir(self.default_out_of_tree());
        fs::create_dir_all(&build_dir).map_err(|e| CraftError::io(&build_dir, e))?;

        let mut cfg = CmdSpec::new("cmake")
            .arg("-S")
            .arg(src_dir.to_string_lossy().into_owned())
            .arg("-B")
            .arg(build_dir.to_string_lossy().into_owned())
            .arg("-DCMAKE_INSTALL_PREFIX=/usr")
            .arg("-DCMAKE_BUILD_TYPE=Release");

        if ctx.is_cross_build() {
            let toolchain = build_dir.join("craft-toolchain.cmake");
            let content = render_toolchain_file(ctx.profile, ctx.target_sysroot);
            fs::write(&toolchain, content).map_err(|e| CraftError::io(&toolchain, e))?;
            cfg = cfg.arg(format!("-DCMAKE_TOOLCHAIN_FILE={}", toolchain.display()));
        } else {
            cfg = cfg.arg(format!(
                "-DCMAKE_PREFIX_PATH={}",
                ctx.host_prefix.display()
            ));
        }

        cfg = cfg
            .args(ctx.feature_args.iter().cloned())
            .args(ctx.config.configure.iter().cloned())
            .env(ctx.env);
        run(&cfg)?;

        let build = CmdSpec::new("cmake")
            .arg("--build")
            .arg(build_dir.to_string_lossy().into_owned())
            .arg("--parallel")
            .arg(ctx.jobs.to_string())
            .args(ctx.config.build.iter().cloned())
            .env(ctx.env);
        run(&build)?;

        if ctx.config.check {
            let test = CmdSpec::new("ctest")
                .arg("--test-dir")
                .arg(build_dir.to_string_lossy().into_owned())
                .arg("--output-on-failure")
                .env(ctx.env);
            run(&test)?;
        }

        let mut install_env = ctx.env.clone();
        install_env.insert(
            "DESTDIR".to_string(),
            ctx.staging_dir.to_string_lossy().into_owned(),
        );
        let install = CmdSpec::new("cmake")
            .arg("--install")
            .arg(build_dir.to_string_lossy().into_owned())
            .args(ctx.config.install.iter().cloned())
            .env(&install_env);
        run(&install)?;

        Ok(())
    }
}

pub fn render_toolchain_file(profile: &TargetProfile, default_sysroot: &Path) -> String {
    let sysroot = profile.sysroot.as_deref().unwrap_or(default_sysroot);
    let system_name = match profile.system.as_str() {
        "darwin" => "Darwin",
        "windows" => "Windows",
        "freebsd" => "FreeBSD",
        _ => "Linux",
    };
    format!(
        "set(CMAKE_SYSTEM_NAME {system_name})\n\
set(CMAKE_SYSTEM_PROCESSOR {cpu})\n\
set(CMAKE_C_COMPILER {cc})\n\
set(CMAKE_CXX_COMPILER {cxx})\n\
set(CMAKE_SYSROOT \"{sysroot}\")\n\
set(CMAKE_FIND_ROOT_PATH \"{sysroot}\")\n\
set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)\n\
set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)\n\
set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)\n\
set(CMAKE_FIND_ROOT_PATH_MODE_PACKAGE ONLY)\n",
        cpu = profile.cpu,
        cc = profile.cc,
        cxx = profile.cxx,
        sysroot = sysroot.display(),
    )
}
