use crate::builder::{BuildOptions, build_graph, fetch_graph};
use crate::cache::CacheDirs;
use crate::config::Config;
use crate::error::{CraftError, Result};
use crate::http::CurlClient;
use crate::lockfile::{LOCKFILE_NAME, Lockfile};
use crate::manifest::{AdapterKind, MANIFEST_NAME, Manifest};
use crate::registry::RegistrySet;
use crate::resolver::{ResolveOptions, resolve_workspace};
use crate::target::{Layout, TargetProfile, detect_host_triple};
use crate::tree::render_tree;
use crate::workspace::Workspace;
use clap::{Args, Parser, Subcommand};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Parser)]
#[command(
    name = "craft",
    version,
    about = "A universal build system"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Scaffold a new Craft.toml in the current directory
    Init(InitArgs),
    /// Resolve dependencies and download all sources without building
    Fetch(CommonArgs),
    /// Resolve, fetch, build, stage, and install dependencies and selected package(s)
    Build(BuildArgs),
    /// Display the resolved dependency graph
    Tree(CommonArgs),
    /// Clean build/staging/target directories
    Clean(CleanArgs),
    /// Manage target triples and profiles
    Target {
        #[command(subcommand)]
        command: TargetCommands,
    },
}

#[derive(Debug, Args)]
pub struct InitArgs {
    /// Package name (defaults to current directory name)
    #[arg(long)]
    pub name: Option<String>,
    /// Build adapter (auto, meson, cmake, autotools, make, cargo, go, script)
    #[arg(long, default_value = "auto")]
    pub adapter: String,
    /// Scaffold a virtual workspace Craft.toml instead of a single package
    #[arg(long)]
    pub workspace: bool,
}

#[derive(Debug, Args, Clone)]
pub struct CommonArgs {
    /// Operate on all members in the workspace
    #[arg(long)]
    pub workspace: bool,
    /// Specific workspace member package(s) to operate on
    #[arg(short, long = "package")]
    pub packages: Vec<String>,
    /// Target triple (defaults to host triple or configured default)
    #[arg(long)]
    pub target: Option<String>,
    /// Comma-separated features (`static`, `-static`, `static=false`, `tls=gnutls`)
    #[arg(long = "features", value_delimiter = ',')]
    pub features: Vec<String>,
    /// Disable default feature values declared in Craft.toml
    #[arg(long)]
    pub no_default_features: bool,
    /// Fail if Craft.lock is missing or needs updating
    #[arg(long)]
    pub locked: bool,
    /// Do not access the network; require cached registries and sources
    #[arg(long)]
    pub offline: bool,
}

#[derive(Debug, Args)]
pub struct BuildArgs {
    #[command(flatten)]
    pub common: CommonArgs,
    /// Maximum parallel build jobs
    #[arg(short, long)]
    pub jobs: Option<usize>,
    /// Force rebuilding even when fingerprints match
    #[arg(long)]
    pub force: bool,
}

#[derive(Debug, Args)]
pub struct CleanArgs {
    /// Also remove the entire target/ directory including installed prefixes
    #[arg(long)]
    pub all: bool,
}

#[derive(Debug, Subcommand)]
pub enum TargetCommands {
    /// Show detected host triple and configured cross-compilation profiles
    List,
}

pub fn run() -> Result<()> {
    let cli = Cli::parse();
    let cwd = std::env::current_dir().map_err(|e| CraftError::io(".", e))?;

    match cli.command {
        Commands::Init(args) => cmd_init(&cwd, args),
        Commands::Fetch(args) => cmd_fetch(&cwd, &args),
        Commands::Build(args) => cmd_build(&cwd, &args),
        Commands::Tree(args) => cmd_tree(&cwd, &args),
        Commands::Clean(args) => cmd_clean(&cwd, &args),
        Commands::Target { command } => cmd_target(&cwd, command),
    }
}

fn cmd_init(cwd: &Path, args: InitArgs) -> Result<()> {
    let manifest_path = cwd.join(MANIFEST_NAME);
    if manifest_path.exists() {
        return Err(CraftError::manifest(format!(
            "`{MANIFEST_NAME}` already exists in {}",
            cwd.display()
        )));
    }
    if args.workspace {
        let content = Manifest::scaffold_workspace();
        fs::write(&manifest_path, content).map_err(|e| CraftError::io(&manifest_path, e))?;
        println!("Created virtual workspace {MANIFEST_NAME}");
        return Ok(());
    }
    let name = args.name.unwrap_or_else(|| {
        cwd.file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "app".to_string())
    });
    let adapter = AdapterKind::parse(&args.adapter)?;
    let content = Manifest::scaffold(&name, adapter);
    fs::write(&manifest_path, content).map_err(|e| CraftError::io(&manifest_path, e))?;
    println!("Created {MANIFEST_NAME} for `{name}` (adapter: {adapter})");
    Ok(())
}

fn load_context(
    cwd: &Path,
    args: &CommonArgs,
) -> Result<(Workspace, Vec<String>, Config, CacheDirs, String, String)> {
    let ws = Workspace::discover(cwd)?;
    let selected = ws.select_targets(cwd, &args.packages, args.workspace)?;
    let config = Config::load(&ws.root_dir)?;
    let cache = CacheDirs::default_location();
    let host_triple = detect_host_triple();
    let target_triple = args
        .target
        .clone()
        .or_else(|| config.build.target.clone())
        .unwrap_or_else(|| host_triple.clone());
    Ok((ws, selected, config, cache, host_triple, target_triple))
}

fn selected_roots<'a>(ws: &'a Workspace, names: &[String]) -> Vec<(&'a Manifest, &'a Path)> {
    names
        .iter()
        .filter_map(|name| ws.members.get(name))
        .map(|m| (&m.manifest, m.dir.as_path()))
        .collect()
}

fn cmd_fetch(cwd: &Path, args: &CommonArgs) -> Result<()> {
    let (ws, selected, config, cache, host_triple, target_triple) = load_context(cwd, args)?;
    let http = Arc::new(CurlClient::new());
    let registries = RegistrySet::from_config(&config, &cache, http.clone(), args.offline)?;
    registries.refresh_all(args.offline)?;
    let existing_lock = Lockfile::load_optional(&ws.root_dir)?;

    let roots = selected_roots(&ws, &selected);
    let mut graph = resolve_workspace(
        &roots,
        Some(&ws),
        &ResolveOptions {
            root_dir: &ws.root_dir,
            host_triple: &host_triple,
            target_triple: &target_triple,
            cli_features: &args.features,
            no_default_features: args.no_default_features,
            registries: &registries,
            cache: &cache,
            lockfile: existing_lock.as_ref(),
            offline: args.offline,
        },
    )?;

    fetch_graph(&mut graph, &cache, http.as_ref(), args.offline)?;
    let lock = graph.to_lockfile();
    if args.locked {
        lock.ensure_matches(existing_lock.as_ref())?;
    } else {
        lock.save(&ws.root_dir.join(LOCKFILE_NAME))?;
    }
    println!("Fetched {} package node(s)", graph.nodes.len());
    Ok(())
}

fn cmd_build(cwd: &Path, args: &BuildArgs) -> Result<()> {
    let (ws, selected, config, cache, host_triple, target_triple) =
        load_context(cwd, &args.common)?;
    let http = Arc::new(CurlClient::new());
    let registries =
        RegistrySet::from_config(&config, &cache, http.clone(), args.common.offline)?;
    registries.refresh_all(args.common.offline)?;
    let existing_lock = Lockfile::load_optional(&ws.root_dir)?;

    let roots = selected_roots(&ws, &selected);
    let mut graph = resolve_workspace(
        &roots,
        Some(&ws),
        &ResolveOptions {
            root_dir: &ws.root_dir,
            host_triple: &host_triple,
            target_triple: &target_triple,
            cli_features: &args.common.features,
            no_default_features: args.common.no_default_features,
            registries: &registries,
            cache: &cache,
            lockfile: existing_lock.as_ref(),
            offline: args.common.offline,
        },
    )?;

    let host_profile = TargetProfile::native(&host_triple, config.target.get(&host_triple));
    let target_profile =
        TargetProfile::for_target(&target_triple, &host_triple, config.target.get(&target_triple));
    let layout = Layout::new(&ws.root_dir, &host_triple, &target_triple);

    let jobs = args.jobs.or(config.build.jobs).unwrap_or_else(|| {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
    });

    let summary = build_graph(
        &mut graph,
        &BuildOptions {
            layout: &layout,
            host_profile: &host_profile,
            target_profile: &target_profile,
            cache: &cache,
            http,
            jobs,
            offline: args.common.offline,
            force: args.force,
        },
    )?;

    let lock = graph.to_lockfile();
    if args.common.locked {
        lock.ensure_matches(existing_lock.as_ref())?;
    } else {
        lock.save(&ws.root_dir.join(LOCKFILE_NAME))?;
    }

    println!(
        "Finished build for `{target_triple}`: {} built, {} up-to-date, {} warning(s)",
        summary.built.len(),
        summary.skipped.len(),
        summary.warnings.len()
    );
    Ok(())
}

fn cmd_tree(cwd: &Path, args: &CommonArgs) -> Result<()> {
    let (ws, selected, config, cache, host_triple, target_triple) = load_context(cwd, args)?;
    let http = Arc::new(CurlClient::new());
    let registries = RegistrySet::from_config(&config, &cache, http, args.offline)?;
    let existing_lock = Lockfile::load_optional(&ws.root_dir)?;

    let roots = selected_roots(&ws, &selected);
    let graph = resolve_workspace(
        &roots,
        Some(&ws),
        &ResolveOptions {
            root_dir: &ws.root_dir,
            host_triple: &host_triple,
            target_triple: &target_triple,
            cli_features: &args.features,
            no_default_features: args.no_default_features,
            registries: &registries,
            cache: &cache,
            lockfile: existing_lock.as_ref(),
            offline: args.offline,
        },
    )?;

    print!("{}", render_tree(&graph));
    Ok(())
}

fn cmd_clean(cwd: &Path, args: &CleanArgs) -> Result<()> {
    let root = Workspace::discover(cwd)
        .map(|ws| ws.root_dir)
        .unwrap_or_else(|_| cwd.to_path_buf());
    let target_dir = root.join("target");
    if !target_dir.exists() {
        println!("Nothing to clean.");
        return Ok(());
    }
    if args.all {
        fs::remove_dir_all(&target_dir).map_err(|e| CraftError::io(&target_dir, e))?;
        println!("Removed {}", target_dir.display());
        return Ok(());
    }
    for entry in fs::read_dir(&target_dir).map_err(|e| CraftError::io(&target_dir, e))? {
        let entry = entry.map_err(|e| CraftError::io(&target_dir, e))?;
        let path: PathBuf = entry.path();
        if path.is_dir() {
            for sub in ["build", "staging", "stamps"] {
                let p = path.join(sub);
                if p.exists() {
                    fs::remove_dir_all(&p).map_err(|e| CraftError::io(&p, e))?;
                }
            }
        }
    }
    println!("Cleaned build, staging, and stamp directories under target/");
    Ok(())
}

fn cmd_target(cwd: &Path, command: TargetCommands) -> Result<()> {
    match command {
        TargetCommands::List => {
            let host = detect_host_triple();
            let config_root = Workspace::discover(cwd)
                .map(|ws| ws.root_dir)
                .unwrap_or_else(|_| cwd.to_path_buf());
            let config = Config::load(&config_root).unwrap_or_default();
            println!("host: {host}");
            if config.target.is_empty() {
                println!("configured targets: (none)");
            } else {
                println!("configured targets:");
                for (triple, cfg) in &config.target {
                    let cc = cfg.cc.as_deref().unwrap_or("(default)");
                    let sysroot = cfg
                        .sysroot
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "(workspace sysroot)".to_string());
                    println!("  {triple}  cc={cc}  sysroot={sysroot}");
                }
            }
            Ok(())
        }
    }
}
