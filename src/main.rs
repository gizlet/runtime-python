//! `launch`: Gizlet OS Schema 3 runner for the shared CPython 3.11 + Pygame CE ARM64 runtime.
//!
//! Invoked by Gizlet OS Launcher as:
//!   `bin/launch run --dir=<dir> --entry=<relpath> --save=<save_dir> [-- <args...>]`
//!
//! Launches `libexec/python3.11 <entry> [args...]` via Gizlet OS Runtime 1
//! (preferring `bin/gizlet-run`, falling back to `lib/ld-linux-aarch64.so.1`) with
//! `--argv0 <runner_root>/bin/python3` so `sys.executable` preserves the relocatable
//! wrapper, matching `bin/python3`'s environment (`PYTHONHOME`, `PYTHONTZPATH`, `TZDIR`,
//! `LD_LIBRARY_PATH`), and optionally supervising a `gptokeyb2` companion when `--gptk` is set.

mod cli;

use cli::{
    LaunchSpec, WritableDirs, env_config_from_process, parse_args, plan_engine_launch,
    plan_gptokeyb_launch, resolve_python_bin, resolve_runtime_1,
};
use std::ffi::{OsString, c_int};
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, ExitStatus};
use std::sync::atomic::{AtomicI32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

// Identical POSIX signal numbers on Linux (aarch64/x86_64) and macOS.
const SIGHUP: c_int = 1;
const SIGINT: c_int = 2;
const SIGKILL: c_int = 9;
const SIGTERM: c_int = 15;
const SIG_ERR: usize = usize::MAX;

static ENGINE_PID: AtomicI32 = AtomicI32::new(0);
static GPTOKEYB_PID: AtomicI32 = AtomicI32::new(0);
static RECEIVED_SIGNAL: AtomicI32 = AtomicI32::new(0);

unsafe extern "C" {
    fn signal(sig: c_int, handler: usize) -> usize;
    fn kill(pid: c_int, sig: c_int) -> c_int;
}

extern "C" fn forward_signal(sig: c_int) {
    let _ = RECEIVED_SIGNAL.compare_exchange(0, sig, Ordering::SeqCst, Ordering::SeqCst);
    let engine = ENGINE_PID.load(Ordering::Acquire);
    if engine > 0 {
        // SAFETY: kill(2) is async-signal-safe; engine > 0 targets only the tracked child PID.
        unsafe {
            kill(engine, sig);
        }
    }
    let gptk = GPTOKEYB_PID.load(Ordering::Acquire);
    if gptk > 0 {
        // SAFETY: kill(2) is async-signal-safe; gptk > 0 targets only the tracked child PID.
        unsafe {
            kill(gptk, sig);
        }
    }
}

struct SignalGuard {
    prev: [(c_int, usize); 3],
}

impl SignalGuard {
    fn install() -> Self {
        let handler = forward_signal as *const () as usize;
        let mut prev = [(SIGTERM, SIG_ERR), (SIGINT, SIG_ERR), (SIGHUP, SIG_ERR)];
        for (sig, slot) in &mut prev {
            // SAFETY: forward_signal has extern "C" fn(c_int) ABI and only runs async-signal-safe ops.
            *slot = unsafe { signal(*sig, handler) };
        }
        Self { prev }
    }
}

impl Drop for SignalGuard {
    fn drop(&mut self) {
        for &(sig, old) in &self.prev {
            if old != SIG_ERR {
                // SAFETY: restores the exact disposition returned earlier by signal(2).
                unsafe {
                    signal(sig, old);
                }
            }
        }
    }
}

fn send_signal(pid: c_int, sig: c_int) {
    if pid > 0 {
        // SAFETY: pid > 0 targets only an explicit child process.
        unsafe {
            kill(pid, sig);
        }
    }
}

fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
}

fn is_regular_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file())
}

fn prepare_writable_dirs(save: &Path) -> Result<WritableDirs, String> {
    fs::create_dir_all(save)
        .map_err(|e| format!("failed to create save directory {}: {e}", save.display()))?;
    let save_root = fs::canonicalize(save)
        .map_err(|e| format!("failed to resolve save directory {}: {e}", save.display()))?;
    let dirs = WritableDirs {
        home: save_root.join("home"),
        tmp: save_root.join("tmp"),
        cache: save_root.join("cache"),
        mesa_cache: save_root.join("cache/mesa"),
        config: save_root.join("config"),
        data: save_root.join("data"),
        pycache: save_root.join("pycache"),
        save_root,
    };
    for dir in [
        &dirs.home,
        &dirs.tmp,
        &dirs.cache,
        &dirs.mesa_cache,
        &dirs.config,
        &dirs.data,
        &dirs.pycache,
    ] {
        fs::create_dir_all(dir)
            .map_err(|e| format!("failed to create writable directory {}: {e}", dir.display()))?;
    }
    Ok(dirs)
}

fn verify_path_under_root(
    flag: &str,
    canon_root: &Path,
    relpath: &str,
    allow_dir: bool,
) -> Result<PathBuf, String> {
    let joined = canon_root.join(relpath);
    let canon_target = fs::canonicalize(&joined).map_err(|e| {
        format!(
            "{flag} {relpath:?} not found under {}: {e}",
            canon_root.display()
        )
    })?;
    if !canon_target.starts_with(canon_root) {
        return Err(format!(
            "{flag} {relpath:?} resolves outside {} ({})",
            canon_root.display(),
            canon_target.display()
        ));
    }
    let meta = fs::metadata(&canon_target).map_err(|e| {
        format!(
            "{flag} {relpath:?} ({}) is not accessible: {e}",
            canon_target.display()
        )
    })?;
    if allow_dir {
        if !(meta.is_file() || meta.is_dir()) {
            return Err(format!(
                "{flag} {relpath:?} ({}) is not a regular file or directory",
                canon_target.display()
            ));
        }
    } else if !meta.is_file() {
        return Err(format!(
            "{flag} {relpath:?} ({}) is not a regular file",
            canon_target.display()
        ));
    }
    Ok(canon_target)
}

fn resolve_verified_entry(dir: &Path, entry: &str) -> Result<(PathBuf, PathBuf), String> {
    let canon_dir = fs::canonicalize(dir)
        .map_err(|e| format!("--dir {} is not accessible: {e}", dir.display()))?;
    if !canon_dir.is_dir() {
        return Err(format!("--dir {} is not a directory", dir.display()));
    }
    let canon_entry = verify_path_under_root("--entry", &canon_dir, entry, true)?;
    Ok((canon_dir, canon_entry))
}

fn resolve_verified_gptk(
    canon_dir: &Path,
    app_dir: Option<&Path>,
    gptk: &str,
) -> Result<PathBuf, String> {
    let primary = canon_dir.join(gptk);
    match fs::symlink_metadata(&primary) {
        Ok(_) => return verify_path_under_root("--gptk", canon_dir, gptk, false),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(format!(
                "--gptk {gptk:?} is not accessible under {}: {err}",
                canon_dir.display()
            ));
        }
    }

    if let Some(app_root) = app_dir.filter(|p| !p.as_os_str().is_empty())
        && let Ok(canon_app) = fs::canonicalize(app_root)
        && canon_app != canon_dir
        && canon_app.is_dir()
    {
        return verify_path_under_root("--gptk", &canon_app, gptk, false);
    }

    Err(format!(
        "--gptk {gptk:?} not found under {}",
        canon_dir.display()
    ))
}

fn command_from_spec(spec: &LaunchSpec) -> Command {
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args).current_dir(&spec.current_dir);
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    cmd
}

fn io_err_exit_code(err: &io::Error) -> u8 {
    match err.kind() {
        io::ErrorKind::PermissionDenied => 126,
        _ => 127,
    }
}

fn signal_exit_code(sig: c_int) -> u8 {
    ((128 + sig) & 0xff) as u8
}

fn status_exit_code(status: ExitStatus) -> u8 {
    if let Some(code) = status.code() {
        (code & 0xff) as u8
    } else if let Some(sig) = status.signal() {
        signal_exit_code(sig as c_int)
    } else {
        1
    }
}

fn exec_spec(spec: &LaunchSpec) -> ExitCode {
    let err = command_from_spec(spec).exec();
    eprintln!("launch: failed to exec {}: {err}", spec.program.display());
    ExitCode::from(io_err_exit_code(&err))
}

fn terminate_child(child: &mut Child, pid_slot: &AtomicI32) {
    // Disarm async signal forwarding before polling/reaping so a recycled PID
    // can never be signaled once try_wait/wait collects this child.
    pid_slot.store(0, Ordering::Release);

    if matches!(child.try_wait(), Ok(Some(_))) {
        return;
    }

    let pid = child.id() as c_int;
    send_signal(pid, SIGTERM);

    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) => {}
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
        if Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }

    send_signal(pid, SIGKILL);
    loop {
        match child.wait() {
            Ok(_) => break,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}

fn run_supervised(gptk_spec: &LaunchSpec, engine_spec: &LaunchSpec) -> u8 {
    ENGINE_PID.store(0, Ordering::SeqCst);
    GPTOKEYB_PID.store(0, Ordering::SeqCst);
    RECEIVED_SIGNAL.store(0, Ordering::SeqCst);

    let _guard = SignalGuard::install();

    let mut gptk_child = match command_from_spec(gptk_spec).spawn() {
        Ok(child) => child,
        Err(err) => {
            eprintln!(
                "launch: failed to spawn gptokeyb2 ({}): {err}",
                gptk_spec.program.display()
            );
            return io_err_exit_code(&err);
        }
    };
    let gptk_pid = gptk_child.id() as c_int;
    GPTOKEYB_PID.store(gptk_pid, Ordering::Release);

    let early_sig = RECEIVED_SIGNAL.load(Ordering::Acquire);
    if early_sig != 0 {
        terminate_child(&mut gptk_child, &GPTOKEYB_PID);
        return signal_exit_code(early_sig);
    }

    let mut engine_child = match command_from_spec(engine_spec).spawn() {
        Ok(child) => child,
        Err(err) => {
            eprintln!(
                "launch: failed to spawn {}: {err}",
                engine_spec.program.display()
            );
            terminate_child(&mut gptk_child, &GPTOKEYB_PID);
            return io_err_exit_code(&err);
        }
    };
    let engine_pid = engine_child.id() as c_int;
    ENGINE_PID.store(engine_pid, Ordering::Release);

    let sig = RECEIVED_SIGNAL.load(Ordering::Acquire);
    if sig != 0 {
        send_signal(engine_pid, sig);
        send_signal(gptk_pid, sig);
    }

    let wait_res = loop {
        match engine_child.wait() {
            Ok(status) => break Ok(status),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => break Err(err),
        }
    };
    ENGINE_PID.store(0, Ordering::Release);
    terminate_child(&mut gptk_child, &GPTOKEYB_PID);

    match wait_res {
        Ok(status) => status_exit_code(status),
        Err(err) => {
            eprintln!("launch: failed waiting for engine process: {err}");
            1
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let env = env_config_from_process();
    let self_exe = std::env::current_exe().ok();

    let cfg = match parse_args(&args, env) {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("launch: {err}");
            return ExitCode::from(2);
        }
    };

    let (canon_dir, canon_entry) = match resolve_verified_entry(&cfg.dir, &cfg.entry) {
        Ok(pair) => pair,
        Err(err) => {
            eprintln!("launch: {err}");
            return ExitCode::from(2);
        }
    };

    let canon_gptk = match &cfg.gptk {
        Some(rel) => match resolve_verified_gptk(&canon_dir, cfg.env.app_dir.as_deref(), rel) {
            Ok(path) => Some(path),
            Err(err) => {
                eprintln!("launch: {err}");
                return ExitCode::from(2);
            }
        },
        None => None,
    };

    let dirs = match prepare_writable_dirs(&cfg.save) {
        Ok(dirs) => dirs,
        Err(err) => {
            eprintln!("launch: {err}");
            return ExitCode::from(1);
        }
    };

    let (runner_root_raw, python_bin_raw) = match resolve_python_bin(
        cfg.env.runner_root.as_deref(),
        self_exe.as_deref(),
        is_executable_file,
    ) {
        Ok(pair) => pair,
        Err(err) => {
            eprintln!("launch: {err}");
            return ExitCode::from(127);
        }
    };
    let runner_root = fs::canonicalize(&runner_root_raw).unwrap_or(runner_root_raw);
    let python_bin = fs::canonicalize(&python_bin_raw).unwrap_or(python_bin_raw);

    let runtime_1_raw = resolve_runtime_1(cfg.env.runtime_1.as_deref(), is_executable_file);
    let runtime_1 = fs::canonicalize(&runtime_1_raw).unwrap_or(runtime_1_raw);

    let engine_spec = match plan_engine_launch(
        &cfg,
        &canon_dir,
        &canon_entry,
        &dirs,
        &runtime_1,
        &runner_root,
        &python_bin,
        is_executable_file,
        |p| p.is_dir(),
    ) {
        Ok(spec) => spec,
        Err(err) => {
            eprintln!("launch: {err}");
            return ExitCode::from(127);
        }
    };

    if let Some(gptk_path) = canon_gptk {
        let gptk_spec = match plan_gptokeyb_launch(
            &cfg,
            &canon_dir,
            &gptk_path,
            &dirs,
            &runtime_1,
            is_executable_file,
            is_regular_file,
            |p| p.is_dir(),
        ) {
            Ok(spec) => spec,
            Err(err) => {
                eprintln!("launch: {err}");
                return ExitCode::from(127);
            }
        };
        ExitCode::from(run_supervised(&gptk_spec, &engine_spec))
    } else {
        exec_spec(&engine_spec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cli::env_config_from_map;
    use std::collections::HashMap;
    use std::os::unix::fs::symlink;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicU64;
    use std::time::{SystemTime, UNIX_EPOCH};

    static SUPERVISE_LOCK: Mutex<()> = Mutex::new(());
    static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn make_temp_dir(label: &str) -> PathBuf {
        let base = std::env::var_os("TEST_TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = base.join(format!(
            "python-launch-test-{label}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn write_exec_script(path: &Path, body: &str) {
        fs::write(path, body).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn pid_alive(pid: c_int) -> bool {
        if pid <= 0 {
            return false;
        }
        // SAFETY: kill(pid, 0) checks process existence without sending a signal.
        unsafe { kill(pid, 0) == 0 }
    }

    #[test]
    fn resolve_verified_entry_allows_file_and_dir_and_blocks_symlink_escape() {
        let root = make_temp_dir("entry");
        let app = root.join("app");
        fs::create_dir_all(app.join("pkg")).unwrap();
        let outside_dir = root.join("outside_dir");
        fs::create_dir_all(&outside_dir).unwrap();
        let outside_file = root.join("outside.py");
        fs::write(&outside_file, b"print('no')\n").unwrap();
        fs::write(app.join("main.py"), b"print('ok')\n").unwrap();
        fs::write(app.join("pkg/__main__.py"), b"print('pkg')\n").unwrap();
        symlink(&outside_file, app.join("escape.py")).unwrap();
        symlink(&outside_dir, app.join("escape_dir")).unwrap();

        let (canon_dir, canon_file) = resolve_verified_entry(&app, "main.py").unwrap();
        assert_eq!(canon_file, canon_dir.join("main.py"));

        let (_, canon_pkg) = resolve_verified_entry(&app, "pkg").unwrap();
        assert_eq!(canon_pkg, canon_dir.join("pkg"));

        let (_, canon_self) = resolve_verified_entry(&app, ".").unwrap();
        assert_eq!(canon_self, canon_dir);

        let err = resolve_verified_entry(&app, "escape.py").unwrap_err();
        assert!(err.contains("outside"), "unexpected error: {err}");

        let dir_err = resolve_verified_entry(&app, "escape_dir").unwrap_err();
        assert!(dir_err.contains("outside"), "unexpected error: {dir_err}");

        let missing_err = resolve_verified_entry(&app, "missing.py").unwrap_err();
        assert!(missing_err.contains("not found"), "unexpected error: {missing_err}");

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn resolve_verified_gptk_falls_back_to_app_dir_and_blocks_escape_and_dir() {
        let root = make_temp_dir("gptk");
        let payload = root.join("payload");
        let app = root.join("app");
        fs::create_dir_all(payload.join("subdir")).unwrap();
        fs::create_dir_all(&app).unwrap();
        let outside = root.join("outside.gptk");
        fs::write(&outside, "a = space\n").unwrap();
        fs::write(app.join("controls.gptk"), "a = space\n").unwrap();
        symlink(&outside, payload.join("escape.gptk")).unwrap();
        symlink(&outside, app.join("app-escape.gptk")).unwrap();

        let canon_payload = fs::canonicalize(&payload).unwrap();
        let canon_app = fs::canonicalize(&app).unwrap();

        // Missing in payload -> found in GIZLET_APP_DIR.
        let found = resolve_verified_gptk(&canon_payload, Some(&app), "controls.gptk").unwrap();
        assert_eq!(found, canon_app.join("controls.gptk"));

        // Present in payload -> preferred over GIZLET_APP_DIR.
        fs::write(payload.join("controls.gptk"), "b = esc\n").unwrap();
        let primary = resolve_verified_gptk(&canon_payload, Some(&app), "controls.gptk").unwrap();
        assert_eq!(primary, canon_payload.join("controls.gptk"));

        // Directory is rejected for --gptk.
        let dir_err = resolve_verified_gptk(&canon_payload, Some(&app), "subdir").unwrap_err();
        assert!(dir_err.contains("regular file"), "unexpected error: {dir_err}");

        // Symlink escape in payload is rejected immediately (does not fall back).
        let err = resolve_verified_gptk(&canon_payload, Some(&app), "escape.gptk").unwrap_err();
        assert!(err.contains("outside"), "unexpected error: {err}");

        // Symlink escape in app_dir is also rejected.
        let err2 =
            resolve_verified_gptk(&canon_payload, Some(&app), "app-escape.gptk").unwrap_err();
        assert!(err2.contains("outside"), "unexpected error: {err2}");

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn prepare_writable_dirs_creates_expected_layout() {
        let root = make_temp_dir("save");
        let save = root.join("nested/save");
        let dirs = prepare_writable_dirs(&save).unwrap();
        assert!(dirs.save_root.is_absolute());
        assert!(dirs.home.is_dir());
        assert!(dirs.tmp.is_dir());
        assert!(dirs.cache.is_dir());
        assert!(dirs.mesa_cache.is_dir());
        assert!(dirs.config.is_dir());
        assert!(dirs.data.is_dir());
        assert!(dirs.pycache.is_dir());
        assert_eq!(dirs.mesa_cache, dirs.cache.join("mesa"));
        assert_eq!(dirs.pycache, dirs.save_root.join("pycache"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn planned_subprocess_overrides_python_env_and_cleans_up_gptokeyb() {
        let _lock = SUPERVISE_LOCK.lock().unwrap();
        let root = make_temp_dir("e2e");
        let app = root.join("app");
        let save = root.join("save");
        let runner = root.join("runner");
        let rt1 = root.join("rt1");
        fs::create_dir_all(&app).unwrap();
        fs::create_dir_all(runner.join("bin")).unwrap();
        fs::create_dir_all(runner.join("libexec")).unwrap();
        fs::create_dir_all(runner.join("lib")).unwrap();
        fs::create_dir_all(runner.join("share/zoneinfo")).unwrap();
        fs::create_dir_all(rt1.join("bin")).unwrap();
        fs::create_dir_all(rt1.join("lib")).unwrap();
        fs::write(app.join("main.py"), "print('hi')\n").unwrap();
        fs::write(app.join("controls.gptk"), "a = space\n").unwrap();
        write_exec_script(&runner.join("bin/python3"), "#!/bin/sh\nexit 0\n");
        write_exec_script(&runner.join("libexec/python3.11"), "#!/bin/sh\nexit 0\n");
        fs::write(rt1.join("lib/libinterpose.aarch64.so"), b"fake").unwrap();

        let env_dump = root.join("engine.env");
        let gptk_dump = root.join("gptk.env");
        let pid_file = root.join("gptk.pid");
        let term_file = root.join("gptk.term");

        write_exec_script(
            &rt1.join("bin/gptokeyb2"),
            &format!(
                "#!/bin/sh\n\
                 printf 'ARGS=%s\\nLD_PRELOAD=%s\\nPYTHONHOME=%s\\n' \"$*\" \"${{LD_PRELOAD:-}}\" \"${{PYTHONHOME:-}}\" > \"{dump}\"\n\
                 sleep 30 &\n\
                 spid=$!\n\
                 trap 'kill \"$spid\" 2>/dev/null || true; echo terminated > \"{term}\"; exit 0' TERM\n\
                 echo $$ > \"{pid}\"\n\
                 wait \"$spid\" 2>/dev/null || true\n",
                dump = gptk_dump.display(),
                term = term_file.display(),
                pid = pid_file.display(),
            ),
        );

        // Fake gizlet-run records the received environment for python3.11 and execs gptokeyb2 directly.
        write_exec_script(
            &rt1.join("bin/gizlet-run"),
            &format!(
                "#!/bin/sh\n\
                 case \"$1\" in\n\
                   */gptokeyb2) exec \"$@\" ;;\n\
                 esac\n\
                 i=0\n\
                 while [ ! -s \"{pid}\" ] && [ \"$i\" -lt 100 ]; do sleep 0.02; i=$((i+1)); done\n\
                 printf 'CWD=%s\\nARGS=%s\\nPYTHONHOME=%s\\nPYTHONPYCACHEPREFIX=%s\\nPYTHONTZPATH=%s\\nTZDIR=%s\\nLD_LIBRARY_PATH=%s\\nLD_PRELOAD=%s\\n' \\\n\
                   \"$PWD\" \"$*\" \"${{PYTHONHOME:-}}\" \"${{PYTHONPYCACHEPREFIX:-}}\" \"${{PYTHONTZPATH:-}}\" \"${{TZDIR:-}}\" \"${{LD_LIBRARY_PATH:-}}\" \"${{LD_PRELOAD:-}}\" > \"{dump}\"\n\
                 exit 7\n",
                pid = pid_file.display(),
                dump = env_dump.display(),
            ),
        );

        let mut env_map = HashMap::new();
        env_map.insert("LD_LIBRARY_PATH".into(), "/caller/lib".into());
        env_map.insert("PYTHONTZPATH".into(), "".into());
        env_map.insert("TZDIR".into(), "".into());

        let args: Vec<OsString> = vec![
            "run".into(),
            format!("--dir={}", app.display()).into(),
            "--entry=main.py".into(),
            format!("--save={}", save.display()).into(),
            "--".into(),
            "--gptk=controls.gptk".into(),
            "--debug".into(),
        ];
        let cfg = parse_args(&args, env_config_from_map(&env_map)).unwrap();
        let (canon_dir, canon_entry) = resolve_verified_entry(&cfg.dir, &cfg.entry).unwrap();
        let canon_gptk =
            resolve_verified_gptk(&canon_dir, None, cfg.gptk.as_deref().unwrap()).unwrap();
        let dirs = prepare_writable_dirs(&cfg.save).unwrap();
        let (runner_raw, py_raw) =
            resolve_python_bin(Some(&runner), None, is_executable_file).unwrap();
        let canon_runner = fs::canonicalize(runner_raw).unwrap();
        let canon_py = fs::canonicalize(py_raw).unwrap();
        let canon_rt1 = fs::canonicalize(&rt1).unwrap();

        let engine_spec = plan_engine_launch(
            &cfg,
            &canon_dir,
            &canon_entry,
            &dirs,
            &canon_rt1,
            &canon_runner,
            &canon_py,
            is_executable_file,
            |p| p.is_dir(),
        )
        .unwrap();
        let gptk_spec = plan_gptokeyb_launch(
            &cfg,
            &canon_dir,
            &canon_gptk,
            &dirs,
            &canon_rt1,
            is_executable_file,
            is_regular_file,
            |p| p.is_dir(),
        )
        .unwrap();

        // Also confirm polluted PYTHONHOME is overwritten when applying engine_spec on a Command.
        let mut polluted_spec = engine_spec.clone();
        polluted_spec
            .env
            .insert(0, ("PYTHONHOME".into(), "/polluted/python".into()));

        let code = run_supervised(&gptk_spec, &polluted_spec);
        assert_eq!(code, 7);

        let pid_text = fs::read_to_string(&pid_file).unwrap();
        let gptk_pid: c_int = pid_text.trim().parse().unwrap();
        assert!(!pid_alive(gptk_pid), "fake gptokeyb2 PID {gptk_pid} still alive");
        assert!(term_file.is_file(), "fake gptokeyb2 did not receive SIGTERM");

        let dump = fs::read_to_string(&env_dump).unwrap();
        let expected_tz = canon_runner.join("share/zoneinfo");
        let expected_lib = format!("{}:/caller/lib", canon_runner.join("lib").display());
        assert!(dump.contains(&format!("CWD={}\n", canon_dir.display())), "{dump}");
        assert!(
            dump.contains(&format!(
                "ARGS=--argv0 {} {} {} --debug\n",
                canon_runner.join("bin/python3").display(),
                canon_py.display(),
                canon_entry.display()
            )),
            "{dump}"
        );
        assert!(
            dump.contains(&format!("PYTHONHOME={}\n", canon_runner.display())),
            "{dump}"
        );
        assert!(
            dump.contains(&format!("PYTHONPYCACHEPREFIX={}\n", dirs.pycache.display())),
            "{dump}"
        );
        assert!(
            dump.contains(&format!("PYTHONTZPATH={}\n", expected_tz.display())),
            "{dump}"
        );
        assert!(
            dump.contains(&format!("TZDIR={}\n", expected_tz.display())),
            "{dump}"
        );
        assert!(
            dump.contains(&format!("LD_LIBRARY_PATH={expected_lib}\n")),
            "{dump}"
        );
        assert!(dump.contains("LD_PRELOAD=\n"), "{dump}");

        let gdump = fs::read_to_string(&gptk_dump).unwrap();
        assert!(
            gdump.contains(&format!("ARGS=python3.11 -c {}\n", canon_gptk.display())),
            "{gdump}"
        );
        assert!(
            gdump.contains(&format!(
                "LD_PRELOAD={}\n",
                canon_rt1.join("lib/libinterpose.aarch64.so").display()
            )),
            "{gdump}"
        );
        assert!(gdump.contains("PYTHONHOME=\n"), "{gdump}");

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn run_supervised_kills_gptokeyb_on_spawn_failure_and_maps_signal_exit() {
        let _lock = SUPERVISE_LOCK.lock().unwrap();
        let root = make_temp_dir("supervise-err");
        let pid_file = root.join("gptk.pid");
        let gptk_script = root.join("fake-gptokeyb2.sh");

        write_exec_script(
            &gptk_script,
            &format!(
                "#!/bin/sh\n\
                 sleep 30 &\n\
                 spid=$!\n\
                 trap 'kill \"$spid\" 2>/dev/null || true; exit 0' TERM\n\
                 echo $$ > \"{pid}\"\n\
                 wait \"$spid\" 2>/dev/null || true\n",
                pid = pid_file.display(),
            ),
        );

        let gptk_spec = LaunchSpec {
            program: PathBuf::from("/bin/sh"),
            args: vec![gptk_script.into_os_string()],
            env: Vec::new(),
            current_dir: root.clone(),
        };
        let missing_engine = LaunchSpec {
            program: root.join("does-not-exist"),
            args: Vec::new(),
            env: Vec::new(),
            current_dir: root.clone(),
        };
        let code = run_supervised(&gptk_spec, &missing_engine);
        assert_eq!(code, 127);
        if let Ok(pid_text) = fs::read_to_string(&pid_file)
            && let Ok(pid) = pid_text.trim().parse::<c_int>()
        {
            assert!(!pid_alive(pid), "gptokeyb2 leaked after engine spawn failure");
        }

        // Engine killed by SIGTERM -> 128 + 15 = 143.
        let sig_engine = LaunchSpec {
            program: PathBuf::from("/bin/sh"),
            args: vec![OsString::from("-c"), OsString::from("kill -TERM $$")],
            env: Vec::new(),
            current_dir: root.clone(),
        };
        let sig_code = run_supervised(&gptk_spec, &sig_engine);
        assert_eq!(sig_code, 143);

        fs::remove_dir_all(&root).unwrap();
    }
}
