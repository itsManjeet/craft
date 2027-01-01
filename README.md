# craft

A universal build system written in Rust using `Craft.toml` manifests, with native and cross-compilation support.

## Features

- **Declarative `Craft.toml` manifests** with optional workspace support (`[workspace]` virtual and root-package layouts).
- **Clear cross-compilation dependency triad**:
  - `[dependencies]` — runtime dependencies for the **target** system
  - `[build-dependencies]` — build-time dependencies for the **target** system (headers, static libs, `.pc` files)
  - `[host-dependencies]` — build-time tools compiled and run on the **build machine**
- **Autodetected build adapters**: `meson`, `cmake`, `autotools`, `cargo`, `go`, `make`, and custom `script`.
- **Typed, adapter-aware `[features]`**: shorthand booleans/strings auto-translate to the active adapter (`--disable-static`, `-Dstatic=false`, `-Dstatic=OFF`, etc.), or use structured tables with `option`, `disabled_option`, per-adapter overrides, `depends` (flat list, `{value}`, or per-value map), `cflags`, `ldflags`, and `env`.
- **Multiple sources & patches** under `[build].sources`: remote archives (`tar.*`, `.zip`), Git repositories (`tag`/`commit`/`branch`), local paths, `noextract` files, and ordered `patch = true` application.
- **Registries & reproducible `Craft.lock`**: sharded static index supporting local directory, Git, and HTTP sparse backends (portable `curl` ETag caching), plus deterministic lockfiles omitting empty fields.
- **Parallel builds & safe prefix installs**: bounded parallel DAG execution, SHA-256 incremental fingerprinting (including local tree content hashing), automatic libtool `*.la` stripping, stale `.craft-files` cleanup on rebuild, and mutex-guarded installs with collision warnings.

## Requirements

- Rust toolchain (edition 2024)
- Runtime tools (used only for the features you invoke): `git`, `tar`, `unzip`, `patch`, `curl`, and the underlying build tools for your packages (`meson`, `cmake`, `make`, `autoconf`, `go`, etc.)

## Installation

```bash
cargo build --release
# binary is at target/release/craft
```

## Quick Start

```bash
craft init --name hello --adapter script
craft tree
craft build
```

For a virtual workspace:

```bash
craft init --workspace
craft tree --workspace
craft build --workspace
```

### CLI Commands

| Command                                                          | Description                                                    |
| ---------------------------------------------------------------- | -------------------------------------------------------------- |
| `craft init [--name <name>] [--adapter <adapter>] [--workspace]` | Scaffold a `Craft.toml` (package or virtual workspace)         |
| `craft fetch [options]`                                          | Resolve dependencies and download sources without building     |
| `craft build [options] [-j <n>] [--force]`                       | Resolve, fetch, build, stage, and install selected package(s)  |
| `craft tree [options]`                                           | Print the resolved dependency graph                            |
| `craft clean [--all]`                                            | Remove build/staging/stamps (or all of `target/` with `--all`) |
| `craft target list`                                              | Show detected host triple and configured cross profiles        |

Common options: `--workspace`, `-p / --package <name>`, `--target <triple>`, `--features <list>`, `--no-default-features`, `--locked`, `--offline`.

Feature CLI syntax: `--features static,-lto,tls=gnutls`.

## `Craft.toml` Example

```toml
[package]
name = "example"
version = "1.0.0"
about = "Example package"

[dependencies]
zlib = "^1.3"
openssl = { version = "^3.0", optional = true, features = ["static=false"] }
gnutls = { version = "^3.8", optional = true }

[build-dependencies]
linux-headers = "6.6"

[host-dependencies]
meson = ">=1.3"

[feature-overrides]
openssl = { static = false }

[features]
static = false

[features.tls]
default = "openssl"
values = ["openssl", "gnutls", "none"]
option = ["-Dtls={value}"]
disabled_option = ["-Dtls=none"]
depends = { openssl = ["openssl"], gnutls = ["gnutls"] }
env = { TLS_BACKEND = "{value}" }

[features.tls.adapters]
autotools = ["--with-tls={value}"]
meson = ["-Dtls={value}"]

[build]
adapter = "auto" # auto | meson | cmake | autotools | make | cargo | go | script
configure = []
check = false
sources = [
    { uri = "https://example.com/example-1.0.0.tar.xz", sha256 = "...", strip = 1 },
    { git = "https://example.com/extra.git", tag = "v1.0", dest = "extra" },
    { path = "patches/0001-cross-fix.patch", patch = true },
    { uri = "https://example.com/data.bin", noextract = true, dest = "assets/data.bin" },
]
```

### Workspaces

Put `[workspace]` in the root `Craft.toml` (virtual or alongside `[package]`):

```toml
[workspace]
members = ["packages/*", "tools/codegen"]
exclude = ["packages/experimental"]
default-members = ["packages/app"]

[workspace.dependencies]
zlib = "^1.3"
libfoo = { path = "packages/libfoo" }

[workspace.feature-overrides]
zlib = { static = false }
```

Members inherit shared entries with `{ workspace = true }`:

```toml
[dependencies]
zlib = { workspace = true }
libfoo = { workspace = true }
```

## Cross-Compilation & Config

Configure registries and target profiles in `.craft/config.toml` or `~/.config/craft/config.toml`:

```toml
[registries.main]
type = "local" # or "git" or "sparse"
path = "/path/to/registry-index"

[target.aarch64-linux-gnu]
cc = "aarch64-linux-gnu-gcc"
cxx = "aarch64-linux-gnu-g++"
ar = "aarch64-linux-gnu-ar"
sysroot = "/path/to/aarch64-sysroot"
```

Build layout:

- **Native** (`target == host`): `target/<host>/prefix/` (shared by host, build, and runtime deps)
- **Cross** (`target != host`):
  - `target/host/prefix/` — `host-dependencies` (prepended to `PATH`, with `LD_LIBRARY_PATH` and `-Wl,-rpath,$ORIGIN/../lib`)
  - `target/<target>/sysroot/` — `build-dependencies` and `dependencies` (configured via `PKG_CONFIG_SYSROOT_DIR` and `PKG_CONFIG_LIBDIR`)

## Registry Index Layout

Packages are sharded by name:

- 1 char: `1/<name>.toml`
- 2 chars: `2/<name>.toml`
- 3 chars: `3/<c1>/<name>.toml`
- 4+ chars: `<c1c2>/<c3c4>/<name>.toml`

Each file contains `[[releases]]` entries using the same `sources`, dependency sections, and `features` schema as `Craft.toml`.

## Known v0.1 Limitations

- Target packages share a single `target/<target>/sysroot/` (and host packages share `target/host/prefix/`). During parallel builds, a package's configure step can theoretically observe an undeclared dependency that finished earlier.
- `Craft.lock` enforces version pinning and `--locked` drift detection; strict lockfile verification of fetched archive/git hashes when omitted from `Craft.toml` is planned for a future release.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) and [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).

## License

`craft` is free software licensed under the [GNU General Public License v3.0 or later](LICENSE) (`GPL-3.0-or-later`).
