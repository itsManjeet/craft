use crate::adapter::{Adapter, BuildContext};
use crate::error::{CraftError, Result};
use crate::manifest::{AdapterKind, FeatureValue};
use crate::process::{CmdSpec, run};
use std::fs;

pub struct GoAdapter;

impl Adapter for GoAdapter {
    fn kind(&self) -> AdapterKind {
        AdapterKind::Go
    }

    fn default_out_of_tree(&self) -> bool {
        false
    }

    fn feature_args(&self, name: &str, value: &FeatureValue) -> Vec<String> {
        match value {
            FeatureValue::Bool(true) => vec!["-tags".to_string(), name.to_string()],
            FeatureValue::Bool(false) => Vec::new(),
            FeatureValue::Str(s) if value.is_enabled() => {
                vec!["-tags".to_string(), s.clone()]
            }
            FeatureValue::Str(_) => Vec::new(),
        }
    }

    fn run(&self, ctx: &BuildContext<'_>) -> Result<()> {
        let src_dir = ctx.effective_source_dir();
        let bin_dir = ctx.staging_dir.join("usr").join("bin");
        fs::create_dir_all(&bin_dir).map_err(|e| CraftError::io(&bin_dir, e))?;

        let mut env = ctx.env.clone();
        env.insert("GOOS".to_string(), ctx.profile.go_os.clone());
        env.insert("GOARCH".to_string(), ctx.profile.go_arch.clone());
        env.entry("CGO_ENABLED".to_string())
            .or_insert_with(|| "1".to_string());
        if let Some(cflags) = ctx.env.get("CFLAGS") {
            env.entry("CGO_CFLAGS".to_string())
                .or_insert_with(|| cflags.clone());
        }
        if let Some(ldflags) = ctx.env.get("LDFLAGS") {
            env.entry("CGO_LDFLAGS".to_string())
                .or_insert_with(|| ldflags.clone());
        }

        let out_bin = bin_dir.join(ctx.package_name);
        let cmd = CmdSpec::new("go")
            .cwd(&src_dir)
            .arg("build")
            .arg("-o")
            .arg(out_bin.to_string_lossy().into_owned())
            .args(ctx.feature_args.iter().cloned())
            .args(ctx.config.configure.iter().cloned())
            .args(ctx.config.build.iter().cloned())
            .env(&env);
        run(&cmd)?;

        if ctx.config.check {
            run(&CmdSpec::new("go").cwd(&src_dir).arg("test").arg("./...").env(&env))?;
        }

        Ok(())
    }
}
