use crate::adapter::{Adapter, BuildContext};
use crate::error::Result;
use crate::features::to_upper_snake;
use crate::manifest::{AdapterKind, FeatureValue};
use crate::process::{CmdSpec, run};

pub struct MakeAdapter;

impl Adapter for MakeAdapter {
    fn kind(&self) -> AdapterKind {
        AdapterKind::Make
    }

    fn default_out_of_tree(&self) -> bool {
        false
    }

    fn feature_args(&self, name: &str, value: &FeatureValue) -> Vec<String> {
        let key = to_upper_snake(name);
        let v = match value {
            FeatureValue::Bool(true) => "1",
            FeatureValue::Bool(false) => "0",
            FeatureValue::Str(s) => s.as_str(),
        };
        vec![format!("{key}={v}")]
    }

    fn run(&self, ctx: &BuildContext<'_>) -> Result<()> {
        let work_dir = ctx.work_dir(self.default_out_of_tree());

        let build = CmdSpec::new("make")
            .cwd(&work_dir)
            .arg(format!("-j{}", ctx.jobs))
            .args(ctx.feature_args.iter().cloned())
            .args(ctx.config.configure.iter().cloned())
            .args(ctx.config.build.iter().cloned())
            .env(ctx.env);
        run(&build)?;

        if ctx.config.check {
            run(&CmdSpec::new("make").cwd(&work_dir).arg("check").env(ctx.env))?;
        }

        let install = CmdSpec::new("make")
            .cwd(&work_dir)
            .arg("PREFIX=/usr")
            .arg(format!("DESTDIR={}", ctx.staging_dir.display()))
            .arg("install")
            .args(ctx.config.install.iter().cloned())
            .env(ctx.env);
        run(&install)?;

        Ok(())
    }
}
