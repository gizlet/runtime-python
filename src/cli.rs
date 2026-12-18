//! CLI parsing, path validation, and launch planning for `launch`.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

pub const DEFAULT_RUNTIME_1: &str = "/data/device/runtime/1";
pub const RUNTIME_1_CANDIDATES: [&str; 3] = [
    "/run/gizlet-ota-runtime",
    "/data/device/runtime/1-current",
    DEFAULT_RUNTIME_1,
];

pub const USAGE: &str = "\
usage: launch run --dir=<dir> --entry=<relpath> --save=<save_dir> \
[--gptk=<relpath>] [-- [--gptk=<relpath>] <app_args...>]";

/// Relevant environment inputs captured for deterministic testing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnvConfig {
    pub app_dir: Option<PathBuf>,
    pub save_dir: Option<PathBuf>,
    pub runtime_1: Option<PathBuf>,
    pub runner_root: Option<PathBuf>,
    pub payload_root: Option<PathBuf>,
    pub ld_library_path: Option<OsString>,
    pub ld_preload: Option<OsString>,
    pub openssl_modules: Option<OsString>,
    pub python_tzpath: Option<OsString>,
    pub tzdir: Option<OsString>,
}

/// Validated Gizlet Launcher invocation (`launch run --dir=... --entry=... --save=...`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunConfig {
    pub dir: PathBuf,
    pub entry: String,
    pub save: PathBuf,
    pub gptk: Option<String>,
    pub args: Vec<OsString>,
    pub env: EnvConfig,
}

/// Writable per-app directory layout created under canonical `--save`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WritableDirs {
    pub save_root: PathBuf,
    pub home: PathBuf,
    pub tmp: PathBuf,
    pub cache: PathBuf,
    pub mesa_cache: PathBuf,
    pub config: PathBuf,
    pub data: PathBuf,
    pub pycache: PathBuf,
}

/// Resolved executable + arguments to invoke a Runtime 1-linked binary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoaderInvocation {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub openssl_modules: Option<PathBuf>,
}

/// Planned subprocess execution (program, argv, environment overrides, cwd).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchSpec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub env: Vec<(String, OsString)>,
    pub current_dir: PathBuf,
}

fn non_empty_os(map: &HashMap<String, OsString>, key: &str) -> Option<OsString> {
    map.get(key).filter(|v| !v.is_empty()).cloned()
}

fn non_empty_path(map: &HashMap<String, OsString>, key: &str) -> Option<PathBuf> {
    non_empty_os(map, key).map(PathBuf::from)
}

pub fn env_config_from_map(map: &HashMap<String, OsString>) -> EnvConfig {
    EnvConfig {
        app_dir: non_empty_path(map, "GIZLET_APP_DIR"),
        save_dir: non_empty_path(map, "GIZLET_SAVE_DIR"),
        runtime_1: non_empty_path(map, "GIZLET_RUNTIME_1"),
        runner_root: non_empty_path(map, "GIZLET_RUNNER_ROOT"),
        payload_root: non_empty_path(map, "GIZLET_PAYLOAD_ROOT"),
        ld_library_path: non_empty_os(map, "LD_LIBRARY_PATH"),
        ld_preload: non_empty_os(map, "LD_PRELOAD"),
        openssl_modules: non_empty_os(map, "OPENSSL_MODULES"),
        python_tzpath: non_empty_os(map, "PYTHONTZPATH"),
        tzdir: non_empty_os(map, "TZDIR"),
    }
}

pub fn env_config_from_process() -> EnvConfig {
    let map: HashMap<String, OsString> = std::env::vars_os()
        .filter_map(|(k, v)| k.into_string().ok().map(|ks| (ks, v)))
        .collect();
    env_config_from_map(&map)
}

fn strip_flag_prefix<'a>(arg: &'a OsStr, prefix: &str) -> Option<&'a OsStr> {
    arg.as_bytes()
        .strip_prefix(prefix.as_bytes())
        .map(OsStr::from_bytes)
}

fn require_utf8(flag: &str, val: &OsStr) -> Result<String, String> {
    val.to_str()
        .map(ToOwned::to_owned)
        .ok_or_else(|| format!("{flag} must be valid UTF-8"))
}

/// Validates a relative POSIX file path with no leading `/`, `\`, `\0`, `:`,
/// empty segments, `.`, or `..`.
pub fn validate_relpath(flag: &str, value: &str) -> Result<String, String> {
    if value.is_empty() {
        return Err(format!("{flag} must not be empty"));
    }
    if value.starts_with('/') || value.contains(['\\', '\0', ':']) {
        return Err(format!("{flag} {value:?} must be a relative POSIX path"));
    }
    for seg in value.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(format!(
                "{flag} {value:?} must not contain empty, '.' or '..' segments"
            ));
        }
    }
    Ok(value.to_string())
}

/// Validates a relative POSIX path for `--entry`, allowing a regular file or a
/// directory (for `__main__.py` packages: strips trailing `/`, allows `"."`).
pub fn validate_entry_relpath(flag: &str, value: &str) -> Result<String, String> {
    if value.is_empty() {
        return Err(format!("{flag} must not be empty"));
    }
    if value.starts_with('/') || value.contains(['\\', '\0', ':']) {
        return Err(format!("{flag} {value:?} must be a relative POSIX path"));
    }
    let stripped = value.trim_end_matches('/');
    if stripped == "." {
        return Ok(".".to_string());
    }
    validate_relpath(flag, stripped)
}

/// Parses `argv[1..]` for `launch`.
///
/// `--gptk` is accepted both before `--` and as a leading option after `--`
/// (stopping at a second `--`, which is consumed, or at the first unrecognized
/// argument, which is forwarded verbatim with all trailing args).
pub fn parse_args(args: &[OsString], env: EnvConfig) -> Result<RunConfig, String> {
    if args.first().map(|a| a.as_bytes()) != Some(b"run") {
        return Err(format!("expected 'run' subcommand\n{USAGE}"));
    }

    let mut dir: Option<PathBuf> = None;
    let mut entry: Option<String> = None;
    let mut save: Option<PathBuf> = None;
    let mut gptk: Option<String> = None;
    let mut pass_args: Vec<OsString> = Vec::new();

    let rest = &args[1..];
    let mut i = 0;
    while i < rest.len() {
        let arg = &rest[i];
        if arg.as_bytes() == b"--" {
            let tail = &rest[i + 1..];
            let mut j = 0;
            while j < tail.len() {
                let targ = &tail[j];
                if targ.as_bytes() == b"--" {
                    j += 1;
                    break;
                }
                if let Some(val) = strip_flag_prefix(targ, "--gptk=") {
                    gptk = Some(require_utf8("--gptk", val)?);
                } else if targ.as_bytes() == b"--gptk" {
                    j += 1;
                    let val = tail.get(j).ok_or("--gptk requires a value")?;
                    gptk = Some(require_utf8("--gptk", val)?);
                } else {
                    break;
                }
                j += 1;
            }
            pass_args.extend(tail[j..].iter().cloned());
            break;
        }

        if let Some(val) = strip_flag_prefix(arg, "--dir=") {
            if val.is_empty() {
                return Err("--dir must not be empty".into());
            }
            dir = Some(PathBuf::from(val));
        } else if arg.as_bytes() == b"--dir" {
            i += 1;
            let val = rest.get(i).ok_or("--dir requires a value")?;
            if val.is_empty() {
                return Err("--dir must not be empty".into());
            }
            dir = Some(PathBuf::from(val));
        } else if let Some(val) = strip_flag_prefix(arg, "--entry=") {
            entry = Some(require_utf8("--entry", val)?);
        } else if arg.as_bytes() == b"--entry" {
            i += 1;
            let val = rest.get(i).ok_or("--entry requires a value")?;
            entry = Some(require_utf8("--entry", val)?);
        } else if let Some(val) = strip_flag_prefix(arg, "--save=") {
            if val.is_empty() {
                return Err("--save must not be empty".into());
            }
            save = Some(PathBuf::from(val));
        } else if arg.as_bytes() == b"--save" {
            i += 1;
            let val = rest.get(i).ok_or("--save requires a value")?;
            if val.is_empty() {
                return Err("--save must not be empty".into());
            }
            save = Some(PathBuf::from(val));
        } else if let Some(val) = strip_flag_prefix(arg, "--gptk=") {
            gptk = Some(require_utf8("--gptk", val)?);
        } else if arg.as_bytes() == b"--gptk" {
            i += 1;
            let val = rest.get(i).ok_or("--gptk requires a value")?;
            gptk = Some(require_utf8("--gptk", val)?);
        } else {
            return Err(format!("unexpected argument {arg:?}\n{USAGE}"));
        }
        i += 1;
    }

    let dir = dir
        .or_else(|| env.payload_root.clone())
        .or_else(|| env.app_dir.clone())
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            format!("missing --dir (or GIZLET_PAYLOAD_ROOT / GIZLET_APP_DIR)\n{USAGE}")
        })?;
    let entry_raw = entry.ok_or_else(|| format!("missing --entry\n{USAGE}"))?;
    let entry = validate_entry_relpath("--entry", &entry_raw)?;
    let gptk = match gptk {
        Some(raw) => Some(validate_relpath("--gptk", &raw)?),
        None => None,
    };
    let save = save
        .or_else(|| env.save_dir.clone())
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| format!("missing --save (or GIZLET_SAVE_DIR)\n{USAGE}"))?;

    Ok(RunConfig {
        dir,
        entry,
        save,
        gptk,
        args: pass_args,
        env,
    })
}

/// Resolves the active Gizlet OS Runtime 1 root.
/// When `GIZLET_RUNTIME_1` is set, uses it strictly; otherwise probes the
/// standard Gizlet OS Runtime 1 mount points in priority order.
pub fn resolve_runtime_1<F>(env_rt1: Option<&Path>, is_exec: F) -> PathBuf
where
    F: Fn(&Path) -> bool,
{
    if let Some(rt) = env_rt1.filter(|p| !p.as_os_str().is_empty()) {
        return rt.to_path_buf();
    }
    for cand in RUNTIME_1_CANDIDATES {
        let root = Path::new(cand);
        if is_exec(&root.join("bin/gizlet-run"))
            || is_exec(&root.join("lib/ld-linux-aarch64.so.1"))
        {
            return root.to_path_buf();
        }
    }
    PathBuf::from(DEFAULT_RUNTIME_1)
}

/// Locates `libexec/python3.11` from `GIZLET_RUNNER_ROOT` (mounted
/// `runtime.sqfs`) or alongside `self_exe` (`/proc/self/exe`), returning
/// `(runner_root, python_bin)`.
pub fn resolve_python_bin<F>(
    runner_root: Option<&Path>,
    self_exe: Option<&Path>,
    is_exec: F,
) -> Result<(PathBuf, PathBuf), String>
where
    F: Fn(&Path) -> bool,
{
    let mut roots = Vec::new();
    if let Some(root) = runner_root.filter(|p| !p.as_os_str().is_empty()) {
        roots.push(root.to_path_buf());
    }
    if let Some(exe_dir) = self_exe.and_then(Path::parent) {
        if exe_dir.file_name().and_then(OsStr::to_str) == Some("bin") {
            if let Some(parent) = exe_dir.parent()
                && !parent.as_os_str().is_empty()
                && !roots.iter().any(|r| r == parent)
            {
                roots.push(parent.to_path_buf());
            }
        } else if !exe_dir.as_os_str().is_empty() && !roots.iter().any(|r| r == exe_dir) {
            roots.push(exe_dir.to_path_buf());
        }
    }

    let mut tried = Vec::new();
    for root in roots {
        let cand = root.join("libexec/python3.11");
        if is_exec(&cand) {
            return Ok((root, cand));
        }
        tried.push(cand);
    }

    let list = tried
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Err(format!(
        "could not locate libexec/python3.11 binary (checked: {list}); set GIZLET_RUNNER_ROOT to the mounted runtime.sqfs root"
    ))
}

/// Prepends `entry` to a colon-separated environment variable unless already first.
pub fn prepend_colon_path(entry: &Path, existing: Option<&OsStr>) -> OsString {
    let mut out = entry.as_os_str().to_os_string();
    if let Some(prev) = existing.filter(|v| !v.is_empty()) {
        let eb = entry.as_os_str().as_bytes();
        let pb = prev.as_bytes();
        if pb == eb || pb.strip_prefix(eb).is_some_and(|rest| rest.starts_with(b":")) {
            return prev.to_os_string();
        }
        out.push(":");
        out.push(prev);
    }
    out
}

/// Builds a colon-separated `--library-path` from `leading` entries followed by
/// non-empty segments from `existing`, preserving order and skipping duplicates.
pub fn join_library_paths(leading: &[&Path], existing: Option<&OsStr>) -> OsString {
    let mut out = OsString::new();
    let mut seen: Vec<&[u8]> = Vec::new();
    for path in leading {
        let bytes = path.as_os_str().as_bytes();
        if bytes.is_empty() || seen.contains(&bytes) {
            continue;
        }
        if !out.is_empty() {
            out.push(":");
        }
        out.push(path.as_os_str());
        seen.push(bytes);
    }
    if let Some(prev) = existing.filter(|v| !v.is_empty()) {
        for seg in prev.as_bytes().split(|&b| b == b':') {
            if seg.is_empty() || seen.contains(&seg) {
                continue;
            }
            if !out.is_empty() {
                out.push(":");
            }
            out.push(OsStr::from_bytes(seg));
            seen.push(seg);
        }
    }
    out
}

/// Plans how to execute `target_bin` against `runtime_1`: prefers `bin/gizlet-run`
/// when executable, otherwise invokes `lib/ld-linux-aarch64.so.1 --library-path ...`.
///
/// When `argv0` is set, `--argv0 <argv0>` is inserted immediately before `target_bin`
/// on both paths. `gizlet/os/runtime/gizlet-run.c` copies `argv[1..]` verbatim after
/// `ld-linux-aarch64.so.1 --library-path <libpath>`, so glibc's `ld.so` parses
/// `--argv0` directly, matching `engine/package_python.sh` and keeping `sys.executable`
/// pointed at the relocatable `bin/python3` wrapper for `subprocess` and
/// `multiprocessing` (`spawn`).
#[allow(clippy::too_many_arguments)]
pub fn build_loader_invocation<F>(
    runtime_1: &Path,
    extra_lib_dir: Option<&Path>,
    existing_ld_library_path: Option<&OsStr>,
    argv0: Option<&Path>,
    target_bin: &Path,
    target_args: &[OsString],
    is_exec: F,
) -> Result<LoaderInvocation, String>
where
    F: Fn(&Path) -> bool,
{
    let argv0 = argv0.filter(|p| !p.as_os_str().is_empty());
    let argv0_len = if argv0.is_some() { 2 } else { 0 };

    let gizlet_run = runtime_1.join("bin/gizlet-run");
    if is_exec(&gizlet_run) {
        let mut args = Vec::with_capacity(argv0_len + 1 + target_args.len());
        if let Some(name) = argv0 {
            args.push(OsString::from("--argv0"));
            args.push(name.as_os_str().to_os_string());
        }
        args.push(target_bin.as_os_str().to_os_string());
        args.extend(target_args.iter().cloned());
        return Ok(LoaderInvocation {
            program: gizlet_run,
            args,
            openssl_modules: None,
        });
    }

    let loader = runtime_1.join("lib/ld-linux-aarch64.so.1");
    if is_exec(&loader) {
        let rt1_lib = runtime_1.join("lib");
        let mut leading = vec![rt1_lib.as_path()];
        if let Some(extra) = extra_lib_dir.filter(|p| !p.as_os_str().is_empty()) {
            leading.push(extra);
        }
        let lib_path = join_library_paths(&leading, existing_ld_library_path);
        let mut args = Vec::with_capacity(3 + argv0_len + target_args.len());
        args.push(OsString::from("--library-path"));
        args.push(lib_path);
        if let Some(name) = argv0 {
            args.push(OsString::from("--argv0"));
            args.push(name.as_os_str().to_os_string());
        }
        args.push(target_bin.as_os_str().to_os_string());
        args.extend(target_args.iter().cloned());
        return Ok(LoaderInvocation {
            program: loader,
            args,
            openssl_modules: Some(runtime_1.join("lib/ossl-modules")),
        });
    }

    Err(format!(
        "Runtime 1 at {} has neither bin/gizlet-run nor lib/ld-linux-aarch64.so.1",
        runtime_1.display()
    ))
}

fn push_common_env<FD>(
    env: &mut Vec<(String, OsString)>,
    cfg: &RunConfig,
    canon_dir: &Path,
    dirs: &WritableDirs,
    runtime_1: &Path,
    loader: &LoaderInvocation,
    is_dir: &FD,
) where
    FD: Fn(&Path) -> bool,
{
    env.push((
        "GIZLET_RUNTIME_1".into(),
        runtime_1.as_os_str().to_os_string(),
    ));
    env.push(("HOME".into(), dirs.home.as_os_str().to_os_string()));
    env.push(("TMPDIR".into(), dirs.tmp.as_os_str().to_os_string()));
    env.push((
        "XDG_CACHE_HOME".into(),
        dirs.cache.as_os_str().to_os_string(),
    ));
    env.push((
        "XDG_CONFIG_HOME".into(),
        dirs.config.as_os_str().to_os_string(),
    ));
    env.push(("XDG_DATA_HOME".into(), dirs.data.as_os_str().to_os_string()));
    env.push((
        "GIZLET_SAVE_DIR".into(),
        dirs.save_root.as_os_str().to_os_string(),
    ));
    env.push((
        "MESA_SHADER_CACHE_DIR".into(),
        dirs.mesa_cache.as_os_str().to_os_string(),
    ));
    if cfg.env.app_dir.is_none() {
        env.push(("GIZLET_APP_DIR".into(), canon_dir.as_os_str().to_os_string()));
    }
    if let Some(ossl_dir) = &loader.openssl_modules
        && cfg.env.openssl_modules.is_none()
        && is_dir(ossl_dir)
    {
        env.push((
            "OPENSSL_MODULES".into(),
            ossl_dir.as_os_str().to_os_string(),
        ));
    }
}

/// Plans launching `libexec/python3.11 <canon_entry> [app_args...]` via Runtime 1.
#[allow(clippy::too_many_arguments)]
pub fn plan_engine_launch<FE, FD>(
    cfg: &RunConfig,
    canon_dir: &Path,
    canon_entry: &Path,
    dirs: &WritableDirs,
    runtime_1: &Path,
    runner_root: &Path,
    python_bin: &Path,
    is_exec: FE,
    is_dir: FD,
) -> Result<LaunchSpec, String>
where
    FE: Fn(&Path) -> bool,
    FD: Fn(&Path) -> bool,
{
    let python_wrapper = runner_root.join("bin/python3");
    if !is_exec(&python_wrapper) {
        return Err(format!(
            "relocatable Python wrapper {} is missing or not executable",
            python_wrapper.display()
        ));
    }

    let mut python_args = Vec::with_capacity(1 + cfg.args.len());
    python_args.push(canon_entry.as_os_str().to_os_string());
    python_args.extend(cfg.args.iter().cloned());

    let runner_lib = runner_root.join("lib");
    let has_runner_lib = is_dir(&runner_lib);
    let loader = build_loader_invocation(
        runtime_1,
        has_runner_lib.then_some(runner_lib.as_path()),
        cfg.env.ld_library_path.as_deref(),
        Some(&python_wrapper),
        python_bin,
        &python_args,
        is_exec,
    )?;

    let mut env = Vec::new();
    push_common_env(&mut env, cfg, canon_dir, dirs, runtime_1, &loader, &is_dir);
    env.push((
        "GIZLET_RUNNER_ROOT".into(),
        runner_root.as_os_str().to_os_string(),
    ));
    env.push(("PYTHONHOME".into(), runner_root.as_os_str().to_os_string()));
    env.push((
        "PYTHONPYCACHEPREFIX".into(),
        dirs.pycache.as_os_str().to_os_string(),
    ));

    let zoneinfo = runner_root.join("share/zoneinfo");
    if is_dir(&zoneinfo) {
        if cfg.env.python_tzpath.is_none() {
            env.push(("PYTHONTZPATH".into(), zoneinfo.as_os_str().to_os_string()));
        }
        if cfg.env.tzdir.is_none() {
            env.push(("TZDIR".into(), zoneinfo.as_os_str().to_os_string()));
        }
    }

    if has_runner_lib {
        env.push((
            "LD_LIBRARY_PATH".into(),
            prepend_colon_path(&runner_lib, cfg.env.ld_library_path.as_deref()),
        ));
    }

    Ok(LaunchSpec {
        program: loader.program,
        args: loader.args,
        env,
        current_dir: canon_dir.to_path_buf(),
    })
}

/// Plans the optional `gptokeyb2` companion child command.
#[allow(clippy::too_many_arguments)]
pub fn plan_gptokeyb_launch<FE, FF, FD>(
    cfg: &RunConfig,
    canon_dir: &Path,
    canon_gptk: &Path,
    dirs: &WritableDirs,
    runtime_1: &Path,
    is_exec: FE,
    is_file: FF,
    is_dir: FD,
) -> Result<LaunchSpec, String>
where
    FE: Fn(&Path) -> bool,
    FF: Fn(&Path) -> bool,
    FD: Fn(&Path) -> bool,
{
    let gptokeyb = runtime_1.join("bin/gptokeyb2");
    if !is_exec(&gptokeyb) {
        return Err(format!(
            "Runtime 1 at {} lacks executable bin/gptokeyb2 (required by --gptk)",
            runtime_1.display()
        ));
    }

    let target_args = vec![
        OsString::from("python3.11"),
        OsString::from("-c"),
        canon_gptk.as_os_str().to_os_string(),
    ];
    let loader =
        build_loader_invocation(runtime_1, None, None, None, &gptokeyb, &target_args, is_exec)?;

    let mut env = Vec::new();
    push_common_env(&mut env, cfg, canon_dir, dirs, runtime_1, &loader, &is_dir);

    let interpose = runtime_1.join("lib/libinterpose.aarch64.so");
    if is_file(&interpose) {
        env.push((
            "LD_PRELOAD".into(),
            prepend_colon_path(&interpose, cfg.env.ld_preload.as_deref()),
        ));
    }

    Ok(LaunchSpec {
        program: loader.program,
        args: loader.args,
        env,
        current_dir: canon_dir.to_path_buf(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    fn sample_dirs() -> WritableDirs {
        WritableDirs {
            save_root: PathBuf::from("/save"),
            home: PathBuf::from("/save/home"),
            tmp: PathBuf::from("/save/tmp"),
            cache: PathBuf::from("/save/cache"),
            mesa_cache: PathBuf::from("/save/cache/mesa"),
            config: PathBuf::from("/save/config"),
            data: PathBuf::from("/save/data"),
            pycache: PathBuf::from("/save/pycache"),
        }
    }

    fn env_lookup<'a>(spec: &'a LaunchSpec, key: &str) -> Option<&'a OsStr> {
        spec.env
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_os_str())
    }

    #[test]
    fn parses_equals_and_space_flags_before_and_after_dash() {
        let cfg = parse_args(
            &os(&[
                "run",
                "--dir=/data/apps/demo",
                "--entry",
                "game/main.py",
                "--save",
                "/data/saves/demo",
                "--",
                "--gptk=controls.gptk",
                "--fullscreen",
                "--level",
                "3",
                "--",
                "--user-flag",
            ]),
            EnvConfig::default(),
        )
        .unwrap();

        assert_eq!(cfg.dir, PathBuf::from("/data/apps/demo"));
        assert_eq!(cfg.entry, "game/main.py");
        assert_eq!(cfg.save, PathBuf::from("/data/saves/demo"));
        assert_eq!(cfg.gptk.as_deref(), Some("controls.gptk"));
        assert_eq!(
            cfg.args,
            os(&["--fullscreen", "--level", "3", "--", "--user-flag"])
        );

        let cfg2 = parse_args(
            &os(&[
                "run",
                "--dir=/app",
                "--entry=main.py",
                "--save=/save",
                "--",
                "--gptk",
                "cfg/pad.gptk",
                "-v",
            ]),
            EnvConfig::default(),
        )
        .unwrap();
        assert_eq!(cfg2.gptk.as_deref(), Some("cfg/pad.gptk"));
        assert_eq!(cfg2.args, os(&["-v"]));
    }

    #[test]
    fn parses_runner_options_before_dash_and_stops_at_second_dash() {
        let cfg = parse_args(
            &os(&[
                "run",
                "--dir=/app",
                "--entry=main.py",
                "--save=/save",
                "--gptk",
                "input/pad.gptk",
                "--",
                "--",
                "--gptk=forwarded.gptk",
            ]),
            EnvConfig::default(),
        )
        .unwrap();

        assert_eq!(cfg.gptk.as_deref(), Some("input/pad.gptk"));
        assert_eq!(cfg.args, os(&["--gptk=forwarded.gptk"]));
    }

    #[test]
    fn stops_consuming_runner_options_after_first_unknown_flag() {
        let cfg = parse_args(
            &os(&[
                "run",
                "--dir=/app",
                "--entry=main.py",
                "--save=/save",
                "--",
                "--fullscreen",
                "--gptk=not-runner.gptk",
            ]),
            EnvConfig::default(),
        )
        .unwrap();

        assert_eq!(cfg.gptk, None);
        assert_eq!(cfg.args, os(&["--fullscreen", "--gptk=not-runner.gptk"]));
    }

    #[test]
    fn env_fallbacks_work() {
        let mut map = HashMap::new();
        map.insert("GIZLET_PAYLOAD_ROOT".into(), "/run/gizlet/payload".into());
        map.insert("GIZLET_APP_DIR".into(), "/data/apps/demo".into());
        map.insert("GIZLET_SAVE_DIR".into(), "/data/saves/demo".into());
        let env = env_config_from_map(&map);

        let cfg = parse_args(&os(&["run", "--entry=main.py"]), env).unwrap();
        assert_eq!(cfg.dir, PathBuf::from("/run/gizlet/payload"));
        assert_eq!(cfg.save, PathBuf::from("/data/saves/demo"));

        map.remove("GIZLET_PAYLOAD_ROOT");
        let cfg2 = parse_args(&os(&["run", "--entry=main.py"]), env_config_from_map(&map)).unwrap();
        assert_eq!(cfg2.dir, PathBuf::from("/data/apps/demo"));
    }

    #[test]
    fn rejects_invalid_subcommand_missing_or_unknown_flags() {
        let env = EnvConfig::default();
        assert!(parse_args(&[], env.clone()).is_err());
        assert!(parse_args(&os(&["--version"]), env.clone()).is_err());
        assert!(parse_args(&os(&["run", "--dir=/a", "--save=/s"]), env.clone()).is_err());
        assert!(parse_args(&os(&["run", "--entry=m.py", "--save=/s"]), env.clone()).is_err());
        assert!(parse_args(&os(&["run", "--dir=/a", "--entry=m.py"]), env.clone()).is_err());
        assert!(
            parse_args(
                &os(&["run", "--dir=", "--entry=m.py", "--save=/s"]),
                env.clone()
            )
            .is_err()
        );
        assert!(
            parse_args(
                &os(&["run", "--dir=/a", "--entry=m.py", "--save="]),
                env.clone()
            )
            .is_err()
        );
        assert!(parse_args(&os(&["run", "--dir"]), env.clone()).is_err());
        assert!(
            parse_args(
                &os(&["run", "--dir=/a", "--entry=m.py", "--save=/s", "--gptk"]),
                env.clone()
            )
            .is_err()
        );
        assert!(
            parse_args(
                &os(&[
                    "run",
                    "--dir=/a",
                    "--entry=m.py",
                    "--save=/s",
                    "--",
                    "--gptk",
                ]),
                env.clone()
            )
            .is_err()
        );
        assert!(
            parse_args(
                &os(&["run", "--dir=/a", "--entry=m.py", "--save=/s", "--unknown"]),
                env
            )
            .is_err()
        );
    }

    #[test]
    fn validates_entry_and_gptk_relpaths() {
        assert_eq!(
            validate_entry_relpath("--entry", "main.py").unwrap(),
            "main.py"
        );
        assert_eq!(
            validate_entry_relpath("--entry", "game/main.py").unwrap(),
            "game/main.py"
        );
        assert_eq!(validate_entry_relpath("--entry", ".").unwrap(), ".");
        assert_eq!(validate_entry_relpath("--entry", "./").unwrap(), ".");
        assert_eq!(validate_entry_relpath("--entry", "pkg/").unwrap(), "pkg");
        assert_eq!(
            validate_entry_relpath("--entry", "a/pkg///").unwrap(),
            "a/pkg"
        );

        for bad in [
            "",
            "/",
            "///",
            "/etc/passwd",
            "..",
            "../",
            "../escape.py",
            "a/../b.py",
            "./main.py",
            "./.",
            "a/./b.py",
            "a//b.py",
            "a\\b.py",
            "C:main.py",
            "bad\0.py",
        ] {
            assert!(validate_entry_relpath("--entry", bad).is_err(), "{bad:?}");
            assert!(validate_relpath("--gptk", bad).is_err(), "{bad:?}");
            assert!(
                parse_args(
                    &os(&["run", "--dir=/a", &format!("--entry={bad}"), "--save=/s"]),
                    EnvConfig::default()
                )
                .is_err(),
                "{bad:?}"
            );
            assert!(
                parse_args(
                    &os(&[
                        "run",
                        "--dir=/a",
                        "--entry=main.py",
                        "--save=/s",
                        "--",
                        &format!("--gptk={bad}"),
                    ]),
                    EnvConfig::default()
                )
                .is_err(),
                "{bad:?}"
            );
        }

        // `--gptk` remains strictly a regular file path (no "." or trailing "/").
        for bad_gptk in [".", "./", "pad.gptk/"] {
            assert!(
                validate_relpath("--gptk", bad_gptk).is_err(),
                "{bad_gptk:?}"
            );
        }
        assert_eq!(
            validate_relpath("--gptk", "cfg/my pad.gptk").unwrap(),
            "cfg/my pad.gptk"
        );
    }

    #[test]
    fn resolves_python_bin_from_runner_root_or_self_exe() {
        let (root, bin) = resolve_python_bin(
            Some(Path::new("/mnt/python")),
            Some(Path::new("/pkg/bin/launch")),
            |p| p == Path::new("/mnt/python/libexec/python3.11"),
        )
        .unwrap();
        assert_eq!(root, PathBuf::from("/mnt/python"));
        assert_eq!(bin, PathBuf::from("/mnt/python/libexec/python3.11"));

        let (root2, bin2) = resolve_python_bin(
            None,
            Some(Path::new("/mnt/python/bin/launch")),
            |p| p == Path::new("/mnt/python/libexec/python3.11"),
        )
        .unwrap();
        assert_eq!(root2, PathBuf::from("/mnt/python"));
        assert_eq!(bin2, PathBuf::from("/mnt/python/libexec/python3.11"));

        let (root3, bin3) =
            resolve_python_bin(None, Some(Path::new("/mnt/python/launch")), |p| {
                p == Path::new("/mnt/python/libexec/python3.11")
            })
            .unwrap();
        assert_eq!(root3, PathBuf::from("/mnt/python"));
        assert_eq!(bin3, PathBuf::from("/mnt/python/libexec/python3.11"));

        assert!(resolve_python_bin(None, Some(Path::new("/pkg/bin/launch")), |_| false).is_err());
    }

    #[test]
    fn plans_python_launch_via_gizlet_run_and_python_env() {
        let dirs = sample_dirs();
        let mut map = HashMap::new();
        map.insert("LD_LIBRARY_PATH".into(), "/extra/ld".into());
        map.insert("PYTHONTZPATH".into(), "".into()); // empty -> filled
        map.insert("TZDIR".into(), "".into()); // empty -> filled
        let cfg = parse_args(
            &os(&[
                "run",
                "--dir=/app",
                "--entry=main.py",
                "--save=/save",
                "--",
                "--flag",
                "val",
            ]),
            env_config_from_map(&map),
        )
        .unwrap();

        let spec = plan_engine_launch(
            &cfg,
            Path::new("/app"),
            Path::new("/app/main.py"),
            &dirs,
            Path::new("/rt1"),
            Path::new("/mnt/py"),
            Path::new("/mnt/py/libexec/python3.11"),
            |p| p == Path::new("/rt1/bin/gizlet-run") || p == Path::new("/mnt/py/bin/python3"),
            |p| p == Path::new("/mnt/py/lib") || p == Path::new("/mnt/py/share/zoneinfo"),
        )
        .unwrap();

        assert_eq!(spec.program, PathBuf::from("/rt1/bin/gizlet-run"));
        assert_eq!(
            spec.args,
            os(&[
                "--argv0",
                "/mnt/py/bin/python3",
                "/mnt/py/libexec/python3.11",
                "/app/main.py",
                "--flag",
                "val",
            ])
        );
        assert_eq!(spec.current_dir, PathBuf::from("/app"));
        assert_eq!(env_lookup(&spec, "PYTHONHOME"), Some(OsStr::new("/mnt/py")));
        assert_eq!(
            env_lookup(&spec, "PYTHONPYCACHEPREFIX"),
            Some(OsStr::new("/save/pycache"))
        );
        assert_eq!(
            env_lookup(&spec, "PYTHONTZPATH"),
            Some(OsStr::new("/mnt/py/share/zoneinfo"))
        );
        assert_eq!(
            env_lookup(&spec, "TZDIR"),
            Some(OsStr::new("/mnt/py/share/zoneinfo"))
        );
        assert_eq!(
            env_lookup(&spec, "LD_LIBRARY_PATH"),
            Some(OsStr::new("/mnt/py/lib:/extra/ld"))
        );
        assert_eq!(
            env_lookup(&spec, "MESA_SHADER_CACHE_DIR"),
            Some(OsStr::new("/save/cache/mesa"))
        );
        assert_eq!(
            env_lookup(&spec, "GIZLET_RUNTIME_1"),
            Some(OsStr::new("/rt1"))
        );
        assert_eq!(
            env_lookup(&spec, "GIZLET_RUNNER_ROOT"),
            Some(OsStr::new("/mnt/py"))
        );
        assert_eq!(
            env_lookup(&spec, "GIZLET_SAVE_DIR"),
            Some(OsStr::new("/save"))
        );
        assert_eq!(env_lookup(&spec, "LD_PRELOAD"), None);

        // Existing non-empty PYTHONTZPATH/TZDIR are preserved; missing runner lib/zoneinfo omitted.
        let mut map2 = HashMap::new();
        map2.insert("PYTHONTZPATH".into(), "/custom/tz".into());
        map2.insert("TZDIR".into(), "/custom/tzdir".into());
        let cfg2 = parse_args(
            &os(&["run", "--dir=/app", "--entry=.", "--save=/save"]),
            env_config_from_map(&map2),
        )
        .unwrap();
        let spec2 = plan_engine_launch(
            &cfg2,
            Path::new("/app"),
            Path::new("/app"),
            &dirs,
            Path::new("/rt1"),
            Path::new("/mnt/py"),
            Path::new("/mnt/py/libexec/python3.11"),
            |p| p == Path::new("/rt1/bin/gizlet-run") || p == Path::new("/mnt/py/bin/python3"),
            |_| false,
        )
        .unwrap();
        assert_eq!(env_lookup(&spec2, "PYTHONHOME"), Some(OsStr::new("/mnt/py")));
        assert_eq!(env_lookup(&spec2, "PYTHONTZPATH"), None);
        assert_eq!(env_lookup(&spec2, "TZDIR"), None);
        assert_eq!(env_lookup(&spec2, "LD_LIBRARY_PATH"), None);

        // Even when zoneinfo exists, non-empty caller values are preserved.
        let spec3 = plan_engine_launch(
            &cfg2,
            Path::new("/app"),
            Path::new("/app"),
            &dirs,
            Path::new("/rt1"),
            Path::new("/mnt/py"),
            Path::new("/mnt/py/libexec/python3.11"),
            |p| p == Path::new("/rt1/bin/gizlet-run") || p == Path::new("/mnt/py/bin/python3"),
            |p| p == Path::new("/mnt/py/share/zoneinfo"),
        )
        .unwrap();
        assert_eq!(env_lookup(&spec3, "PYTHONTZPATH"), None);
        assert_eq!(env_lookup(&spec3, "TZDIR"), None);
    }

    #[test]
    fn plans_python_launch_via_ldso_fallback() {
        let dirs = sample_dirs();
        let env = EnvConfig {
            ld_library_path: Some(OsString::from("/extra/ld")),
            ..EnvConfig::default()
        };
        let cfg = parse_args(
            &os(&[
                "run",
                "--dir=/app",
                "--entry=pkg/",
                "--save=/save",
                "--",
                "--headless",
            ]),
            env,
        )
        .unwrap();

        let spec = plan_engine_launch(
            &cfg,
            Path::new("/app"),
            Path::new("/app/pkg"),
            &dirs,
            Path::new("/rt1"),
            Path::new("/mnt/py"),
            Path::new("/mnt/py/libexec/python3.11"),
            |p| {
                p == Path::new("/rt1/lib/ld-linux-aarch64.so.1")
                    || p == Path::new("/mnt/py/bin/python3")
            },
            |p| p == Path::new("/mnt/py/lib") || p == Path::new("/rt1/lib/ossl-modules"),
        )
        .unwrap();

        assert_eq!(
            spec.program,
            PathBuf::from("/rt1/lib/ld-linux-aarch64.so.1")
        );
        assert_eq!(
            spec.args,
            os(&[
                "--library-path",
                "/rt1/lib:/mnt/py/lib:/extra/ld",
                "--argv0",
                "/mnt/py/bin/python3",
                "/mnt/py/libexec/python3.11",
                "/app/pkg",
                "--headless",
            ])
        );
        assert_eq!(
            env_lookup(&spec, "LD_LIBRARY_PATH"),
            Some(OsStr::new("/mnt/py/lib:/extra/ld"))
        );
        assert_eq!(
            env_lookup(&spec, "OPENSSL_MODULES"),
            Some(OsStr::new("/rt1/lib/ossl-modules"))
        );

        // Deduplicates already-present rt1/lib and runner/lib in --library-path.
        assert_eq!(
            join_library_paths(
                &[Path::new("/rt1/lib"), Path::new("/mnt/py/lib")],
                Some(OsStr::new("/rt1/lib::/extra:/mnt/py/lib:/more")),
            ),
            OsString::from("/rt1/lib:/mnt/py/lib:/extra:/more")
        );
        assert_eq!(
            join_library_paths(&[Path::new("/rt1/lib")], None),
            OsString::from("/rt1/lib")
        );

        // Without runner/lib or existing LD_LIBRARY_PATH.
        let cfg_min = parse_args(
            &os(&["run", "--dir=/app", "--entry=main.py", "--save=/save"]),
            EnvConfig::default(),
        )
        .unwrap();
        let spec_min = plan_engine_launch(
            &cfg_min,
            Path::new("/app"),
            Path::new("/app/main.py"),
            &dirs,
            Path::new("/rt1"),
            Path::new("/mnt/py"),
            Path::new("/mnt/py/libexec/python3.11"),
            |p| {
                p == Path::new("/rt1/lib/ld-linux-aarch64.so.1")
                    || p == Path::new("/mnt/py/bin/python3")
            },
            |_| false,
        )
        .unwrap();
        assert_eq!(
            spec_min.args,
            os(&[
                "--library-path",
                "/rt1/lib",
                "--argv0",
                "/mnt/py/bin/python3",
                "/mnt/py/libexec/python3.11",
                "/app/main.py",
            ])
        );
        assert_eq!(env_lookup(&spec_min, "LD_LIBRARY_PATH"), None);
        assert_eq!(env_lookup(&spec_min, "OPENSSL_MODULES"), None);
    }

    #[test]
    fn plans_gptokeyb_with_interpose_preload_and_ldso_fallback() {
        let dirs = sample_dirs();
        let env = EnvConfig {
            ld_preload: Some(OsString::from("/other/preload.so")),
            ..EnvConfig::default()
        };
        let cfg = parse_args(
            &os(&["run", "--dir=/app", "--entry=main.py", "--save=/save"]),
            env,
        )
        .unwrap();

        let spec = plan_gptokeyb_launch(
            &cfg,
            Path::new("/app"),
            Path::new("/app/controls.gptk"),
            &dirs,
            Path::new("/rt1"),
            |p| {
                p == Path::new("/rt1/bin/gptokeyb2")
                    || p == Path::new("/rt1/lib/ld-linux-aarch64.so.1")
            },
            |p| p == Path::new("/rt1/lib/libinterpose.aarch64.so"),
            |_| false,
        )
        .unwrap();

        assert_eq!(
            spec.program,
            PathBuf::from("/rt1/lib/ld-linux-aarch64.so.1")
        );
        assert_eq!(
            spec.args,
            os(&[
                "--library-path",
                "/rt1/lib",
                "/rt1/bin/gptokeyb2",
                "python3.11",
                "-c",
                "/app/controls.gptk",
            ])
        );
        assert_eq!(
            env_lookup(&spec, "LD_PRELOAD"),
            Some(OsStr::new(
                "/rt1/lib/libinterpose.aarch64.so:/other/preload.so"
            ))
        );
        assert_eq!(env_lookup(&spec, "PYTHONHOME"), None);

        let err = plan_gptokeyb_launch(
            &cfg,
            Path::new("/app"),
            Path::new("/app/controls.gptk"),
            &dirs,
            Path::new("/rt1"),
            |_| false,
            |_| false,
            |_| false,
        )
        .unwrap_err();
        assert!(err.contains("gptokeyb2"), "{err}");
    }

    #[test]
    fn resolves_runtime1_and_errors_when_loader_missing() {
        assert_eq!(
            resolve_runtime_1(Some(Path::new("/custom/rt1")), |_| false),
            PathBuf::from("/custom/rt1")
        );
        assert_eq!(
            resolve_runtime_1(None, |p| {
                p == Path::new("/run/gizlet-ota-runtime/bin/gizlet-run")
            }),
            PathBuf::from("/run/gizlet-ota-runtime")
        );
        assert_eq!(
            resolve_runtime_1(None, |p| {
                p == Path::new("/data/device/runtime/1-current/lib/ld-linux-aarch64.so.1")
            }),
            PathBuf::from("/data/device/runtime/1-current")
        );
        assert_eq!(
            prepend_colon_path(Path::new("/a/lib"), Some(OsStr::new("/a/lib:/b/lib"))),
            OsString::from("/a/lib:/b/lib")
        );

        let cfg = parse_args(
            &os(&["run", "--dir=/app", "--entry=main.py", "--save=/save"]),
            EnvConfig::default(),
        )
        .unwrap();
        let err = plan_engine_launch(
            &cfg,
            Path::new("/app"),
            Path::new("/app/main.py"),
            &sample_dirs(),
            Path::new("/rt1"),
            Path::new("/mnt/py"),
            Path::new("/mnt/py/libexec/python3.11"),
            |p| p == Path::new("/mnt/py/bin/python3"),
            |_| false,
        )
        .unwrap_err();
        assert!(err.contains("gizlet-run"), "{err}");

        let wrapper_err = plan_engine_launch(
            &cfg,
            Path::new("/app"),
            Path::new("/app/main.py"),
            &sample_dirs(),
            Path::new("/rt1"),
            Path::new("/mnt/py"),
            Path::new("/mnt/py/libexec/python3.11"),
            |p| p == Path::new("/rt1/bin/gizlet-run"),
            |_| false,
        )
        .unwrap_err();
        assert!(wrapper_err.contains("bin/python3"), "{wrapper_err}");
    }
}
