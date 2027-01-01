use crate::adapter::{Adapter, BuildContext};
use crate::error::{CraftError, Result};
use crate::manifest::AdapterKind;
use crate::process::{CmdSpec, run};
use std::fs;

pub struct ScriptAdapter;

impl Adapter for ScriptAdapter {
    fn kind(&self) -> AdapterKind {
        AdapterKind::Script
    }

    fn default_out_of_tree(&self) -> bool {
        false
    }

    fn run(&self, ctx: &BuildContext<'_>) -> Result<()> {
        let script = ctx.config.script.as_deref().ok_or_else(|| {
            CraftError::build(ctx.package_name, "missing `build.script` for script adapter")
        })?;
        let src_dir = ctx.effective_source_dir();
        let build_dir = ctx.work_dir(self.default_out_of_tree());
        fs::create_dir_all(&build_dir).map_err(|e| CraftError::io(&build_dir, e))?;

        let mut env = ctx.env.clone();
        env.insert(
            "CRAFT_SOURCE_DIR".to_string(),
            src_dir.to_string_lossy().into_owned(),
        );
        env.insert(
            "CRAFT_BUILD_DIR".to_string(),
            ctx.build_dir.to_string_lossy().into_owned(),
        );
        env.insert(
            "CRAFT_STAGING_DIR".to_string(),
            ctx.staging_dir.to_string_lossy().into_owned(),
        );
        env.insert("CRAFT_JOBS".to_string(), ctx.jobs.to_string());
        env.insert(
            "CRAFT_PACKAGE_NAME".to_string(),
            ctx.package_name.to_string(),
        );

        run(&CmdSpec::new("sh")
            .cwd(&work_or_src(&build_dir, &src_dir))
            .arg("-euc")
            .arg(script)
            .env(&env))?;

        Ok(())
    }
}

fn work_or_src(build_dir: &std::path::Path, src_dir: &std::path::Path) -> std::path::PathBuf {
    if build_dir.exists() {
        build_dir.to_path_buf()
    } else {
        src_dir.to_path_buf()
    }
}
