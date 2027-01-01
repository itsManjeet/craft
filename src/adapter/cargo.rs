use crate::adapter::{Adapter, BuildContext};
use crate::error::{CraftError, Result};
use crate::features::to_upper_snake;
use crate::manifest::{AdapterKind, FeatureValue};
use crate::process::{CmdSpec, run};
use std::fs;

pub struct CargoAdapter;

impl Adapter for CargoAdapter {
    fn kind(&self) -> AdapterKind {
        AdapterKind::Cargo
    }

    fn default_out_of_tree(&self) -> bool {
        false
    }

    fn feature_args(&self, name: &str, value: &FeatureValue) -> Vec<String> {
        match value {
            FeatureValue::Bool(true) => vec!["--features".to_string(), name.to_string()],
            FeatureValue::Bool(false) => Vec::new(),
            FeatureValue::Str(s) if value.is_enabled() => {
                vec!["--features".to_string(), format!("{name}-{s}")]
            }
            FeatureValue::Str(_) => Vec::new(),
        }
    }

    fn run(&self, ctx: &BuildContext<'_>) -> Result<()> {
        let src_dir = ctx.effective_source_dir();
        let mut env = ctx.env.clone();

        let mut cmd = CmdSpec::new("cargo")
            .cwd(&src_dir)
            .arg("install")
            .arg("--path")
            .arg(".")
            .arg("--root")
            .arg(ctx.staging_dir.join("usr").to_string_lossy().into_owned())
            .arg("--jobs")
            .arg(ctx.jobs.to_string());

        if ctx.offline {
            cmd = cmd.arg("--offline");
        }

        if ctx.is_cross_build() {
            cmd = cmd.arg("--target").arg(&ctx.profile.rust_target);
            let linker_env = format!(
                "CARGO_TARGET_{}_LINKER",
                to_upper_snake(&ctx.profile.rust_target)
            );
            env.insert(linker_env, ctx.profile.cc.clone());
        }

        fs::create_dir_all(ctx.staging_dir.join("usr"))
            .map_err(|e| CraftError::io(ctx.staging_dir.join("usr"), e))?;

        cmd = cmd
            .args(ctx.feature_args.iter().cloned())
            .args(ctx.config.configure.iter().cloned())
            .args(ctx.config.build.iter().cloned())
            .env(&env);
        run(&cmd)?;

        Ok(())
    }
}
