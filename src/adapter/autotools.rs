use crate::adapter::{Adapter, BuildContext};
use crate::error::{CraftError, Result};
use crate::manifest::{AdapterKind, FeatureValue};
use crate::process::{CmdSpec, run};
use std::fs;

pub struct AutotoolsAdapter;

impl Adapter for AutotoolsAdapter {
    fn kind(&self) -> AdapterKind {
        AdapterKind::Autotools
    }

    /// Defaults to in-tree because several upstream Autotools repos break VPATH builds.
    fn default_out_of_tree(&self) -> bool {
        false
    }

    fn feature_args(&self, name: &str, value: &FeatureValue) -> Vec<String> {
        match value {
            FeatureValue::Bool(true) => vec![format!("--enable-{name}")],
            FeatureValue::Bool(false) => vec![format!("--disable-{name}")],
            FeatureValue::Str(s) if !value.is_enabled() => vec![format!("--without-{name}")],
            FeatureValue::Str(s) => vec![format!("--with-{name}={s}")],
        }
    }

    fn run(&self, ctx: &BuildContext<'_>) -> Result<()> {
        let src_dir = ctx.effective_source_dir();
        let configure_path = src_dir.join("configure");
        if !configure_path.exists() && src_dir.join("configure.ac").exists() {
            run(&CmdSpec::new("autoreconf")
                .cwd(&src_dir)
                .arg("-fi")
                .env(ctx.env))?;
        }

        let work_dir = ctx.work_dir(self.default_out_of_tree());
        fs::create_dir_all(&work_dir).map_err(|e| CraftError::io(&work_dir, e))?;

        let mut cfg = CmdSpec::new("sh")
            .cwd(&work_dir)
            .arg(configure_path.to_string_lossy().into_owned())
            .arg("--prefix=/usr");

        if ctx.is_cross_build() {
            cfg = cfg
                .arg(format!("--build={}", ctx.profile.host_triple))
                .arg(format!("--host={}", ctx.profile.triple));
        }

        cfg = cfg
            .args(ctx.feature_args.iter().cloned())
            .args(ctx.config.configure.iter().cloned())
            .env(ctx.env);
        run(&cfg)?;

        let make = CmdSpec::new("make")
            .cwd(&work_dir)
            .arg(format!("-j{}", ctx.jobs))
            .args(ctx.config.build.iter().cloned())
            .env(ctx.env);
        run(&make)?;

        if ctx.config.check {
            run(&CmdSpec::new("make").cwd(&work_dir).arg("check").env(ctx.env))?;
        }

        let install = CmdSpec::new("make")
            .cwd(&work_dir)
            .arg(format!("DESTDIR={}", ctx.staging_dir.display()))
            .arg("install")
            .args(ctx.config.install.iter().cloned())
            .env(ctx.env);
        run(&install)?;

        Ok(())
    }
}
