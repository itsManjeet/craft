use crate::adapter::{Adapter, BuildContext};
use crate::error::{CraftError, Result};
use crate::manifest::{AdapterKind, FeatureValue};
use crate::process::{CmdSpec, run};
use crate::target::TargetProfile;
use std::fs;
use std::path::Path;

pub struct MesonAdapter;

impl Adapter for MesonAdapter {
    fn kind(&self) -> AdapterKind {
        AdapterKind::Meson
    }

    fn default_out_of_tree(&self) -> bool {
        true
    }

    fn feature_args(&self, name: &str, value: &FeatureValue) -> Vec<String> {
        vec![format!("-D{name}={}", value.as_token())]
    }

    fn run(&self, ctx: &BuildContext<'_>) -> Result<()> {
        let src_dir = ctx.effective_source_dir();
        let build_dir = ctx.work_dir(self.default_out_of_tree());
        fs::create_dir_all(&build_dir).map_err(|e| CraftError::io(&build_dir, e))?;

        let mut setup = CmdSpec::new("meson")
            .arg("setup")
            .arg("--wipe")
            .arg("--prefix=/usr")
            .arg("--buildtype=release");

        if ctx.is_cross_build() {
            let cross_file = build_dir.join("craft-cross.ini");
            let content = render_cross_file(ctx.profile, ctx.target_sysroot);
            fs::write(&cross_file, content).map_err(|e| CraftError::io(&cross_file, e))?;
            setup = setup
                .arg("--cross-file")
                .arg(cross_file.to_string_lossy().into_owned());
        }

        setup = setup
            .args(ctx.feature_args.iter().cloned())
            .args(ctx.config.configure.iter().cloned())
            .arg(build_dir.to_string_lossy().into_owned())
            .arg(src_dir.to_string_lossy().into_owned())
            .env(ctx.env);
        run(&setup)?;

        let compile = CmdSpec::new("meson")
            .arg("compile")
            .arg("-C")
            .arg(build_dir.to_string_lossy().into_owned())
            .arg("-j")
            .arg(ctx.jobs.to_string())
            .args(ctx.config.build.iter().cloned())
            .env(ctx.env);
        run(&compile)?;

        if ctx.config.check {
            let test = CmdSpec::new("meson")
                .arg("test")
                .arg("-C")
                .arg(build_dir.to_string_lossy().into_owned())
                .env(ctx.env);
            run(&test)?;
        }

        let mut install_env = ctx.env.clone();
        install_env.insert(
            "DESTDIR".to_string(),
            ctx.staging_dir.to_string_lossy().into_owned(),
        );
        let install = CmdSpec::new("meson")
            .arg("install")
            .arg("-C")
            .arg(build_dir.to_string_lossy().into_owned())
            .args(ctx.config.install.iter().cloned())
            .env(&install_env);
        run(&install)?;

        Ok(())
    }
}

pub fn render_cross_file(profile: &TargetProfile, default_sysroot: &Path) -> String {
    let sysroot = profile.sysroot.as_deref().unwrap_or(default_sysroot);
    format!(
        "[binaries]\n\
c = '{cc}'\n\
cpp = '{cxx}'\n\
ar = '{ar}'\n\
strip = '{strip}'\n\
pkgconfig = '{pkg_config}'\n\
\n\
[properties]\n\
sys_root = '{sysroot}'\n\
\n\
[host_machine]\n\
system = '{system}'\n\
cpu_family = '{cpu_family}'\n\
cpu = '{cpu}'\n\
endian = '{endian}'\n",
        cc = profile.cc,
        cxx = profile.cxx,
        ar = profile.ar,
        strip = profile.strip,
        pkg_config = profile.pkg_config,
        sysroot = sysroot.display(),
        system = profile.system,
        cpu_family = profile.cpu_family,
        cpu = profile.cpu,
        endian = profile.endian,
    )
}
