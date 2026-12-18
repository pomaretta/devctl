//! Foundation shared by every module: paths, constants, process helpers, Python-like
//! dict helpers over `serde_json::Value`, TOML/JSON I/O, workspace state, notes,
//! assignments and coding-agent detection.
#![allow(dead_code)]

use serde::Serialize;
use serde_json::{Map, Value};
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

pub use serde_json::json;

// ===================================================================== paths
pub static HOME: LazyLock<PathBuf> =
    LazyLock::new(|| std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/")));

/// DEVCTL_* override > $XDG_*_HOME/devctl > ~/<default>/devctl (relative XDG values are ignored).
fn _xdg(devctl_var: &str, xdg_var: &str, default: &str) -> PathBuf {
    if let Ok(v) = std::env::var(devctl_var) {
        if !v.is_empty() {
            return expanduser(&v);
        }
    }
    let x = std::env::var(xdg_var).unwrap_or_default();
    let base = if !x.is_empty() && expanduser(&x).is_absolute() { expanduser(&x) } else { HOME.join(default) };
    base.join("devctl")
}

pub static CONFIG_DIR: LazyLock<PathBuf> = LazyLock::new(|| _xdg("DEVCTL_HOME", "XDG_CONFIG_HOME", ".config"));
pub static GLOBAL_FILE: LazyLock<PathBuf> = LazyLock::new(|| CONFIG_DIR.join("config.toml"));
pub static PROJECTS_DIR: LazyLock<PathBuf> = LazyLock::new(|| CONFIG_DIR.join("projects"));
pub static DATA_DIR: LazyLock<PathBuf> = LazyLock::new(|| _xdg("DEVCTL_DATA", "XDG_DATA_HOME", ".local/share"));
pub static STATE_DIR: LazyLock<PathBuf> = LazyLock::new(|| _xdg("DEVCTL_STATE", "XDG_STATE_HOME", ".local/state"));
pub static WT_STATE: LazyLock<PathBuf> = LazyLock::new(|| STATE_DIR.join("worktrees.json"));
pub static HISTORY: LazyLock<PathBuf> = LazyLock::new(|| STATE_DIR.join("history.jsonl"));
pub static NOTES: LazyLock<PathBuf> = LazyLock::new(|| DATA_DIR.join("notes.json"));
pub static ASSIGN: LazyLock<PathBuf> = LazyLock::new(|| DATA_DIR.join("assignments.json"));
/// container -> who created it (recorded by `devctl daemon`)
pub static CREATORS: LazyLock<PathBuf> = LazyLock::new(|| DATA_DIR.join("creators.json"));
/// processes an agent started, kept after it exits
pub static AGENT_SEEN: LazyLock<PathBuf> = LazyLock::new(|| STATE_DIR.join("agent_children.json"));
/// the running executable (resolved): what hooks, launchd and MCP re-invoke
pub static SELF: LazyLock<String> = LazyLock::new(|| {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.canonicalize().ok())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "devctl".into())
});

pub const LOCAL_FILE: &str = ".devctl.toml"; // legacy per-workspace file (still read)
pub const LOCAL_DIR: &str = ".devctl"; // untracked folder
pub const SUFFIX: &str = ".local";
pub const SETUP_PROJECT: &str = "setup"; // things you run on purpose (accepted): never leftovers
pub const UI_DOMAIN: &str = "devctl.local"; // the dashboard's own domain
pub const UI_PROXY: &str = "devctl-ui"; // container that gives the dashboard that domain
pub const POD_IMAGE: &str = "alpine:3";
pub const FWD_IMAGE: &str = "alpine/socat";
pub const SCOPES: [&str; 4] = ["worktree", "project", "global", "external"];
pub const VERSION: &str = match option_env!("DEVCTL_VERSION") {
    Some(v) => v,
    None => concat!(env!("CARGO_PKG_VERSION"), "-dev"),
};
pub const HISTORY_KEEP: usize = 2000;
pub const STALE_POD_DAYS: i64 = 7;

/// defaults of the settings in config.toml
pub fn SETTINGS() -> Value {
    json!({
        "src_roots": ["~/Documents/src"],
        "ignore_commands": [],        // regexes: host processes never reported
        "on_session_end": "report",   // report | stop
        "orphan_min_age": 60,         // seconds before something can be a leftover
        "ui_port": 7777,
        "notifications": false,       // macOS notifications (leftover check, session end)
        "domain_ttl_days": 7,         // release a claimed domain unused this long (0: never)
        "tool_commands": [],          // extra regexes for editor/agent helpers to hide
    })
}

pub fn expanduser(p: &str) -> PathBuf {
    if p == "~" {
        return HOME.clone();
    }
    if let Some(rest) = p.strip_prefix("~/") {
        return HOME.join(rest);
    }
    PathBuf::from(p)
}

/// Path.resolve(): absolute, symlinks resolved where the path exists (like Python, non-strict).
pub fn resolve_path(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(p) };
    if let Ok(c) = abs.canonicalize() {
        return c;
    }
    // resolve the longest existing prefix, then append the rest normalised
    let mut parts: Vec<std::path::Component> = abs.components().collect();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    while !parts.is_empty() {
        let cand: PathBuf = parts.iter().collect();
        if let Ok(c) = cand.canonicalize() {
            let mut r = c;
            for t in tail.iter().rev() {
                r = normalize_join(&r, t);
            }
            return r;
        }
        tail.push(parts.pop().unwrap().as_os_str().to_os_string());
    }
    abs
}

fn normalize_join(base: &Path, seg: &std::ffi::OsStr) -> PathBuf {
    match seg.to_str() {
        Some("..") => base.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| base.to_path_buf()),
        Some(".") => base.to_path_buf(),
        _ => base.join(seg),
    }
}

pub fn ps(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub fn cwd() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"))
}

pub fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

// ===================================================================== utils
#[derive(Debug, Clone, Default)]
pub struct Run {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

impl Run {
    pub fn ok(&self) -> bool {
        self.code == 0
    }
}

#[derive(Default, Clone)]
pub struct RunOpts {
    pub cwd: Option<PathBuf>,
    /// extra env vars on top of ours
    pub env: Vec<(String, String)>,
    pub input: Option<String>,
    pub timeout: Option<Duration>,
    /// inherit stdin/stdout/stderr (like subprocess.run without capture_output)
    pub inherit: bool,
}

pub fn strs<S: AsRef<str>>(cmd: &[S]) -> Vec<String> {
    cmd.iter().map(|s| s.as_ref().to_string()).collect()
}

/// subprocess.run(cmd, text=True, capture_output=True); a missing program gives code 127.
pub fn run<S: AsRef<str>>(cmd: &[S], check: bool) -> Run {
    run_with(cmd, check, &RunOpts::default())
}

pub fn run_with<S: AsRef<str>>(cmd: &[S], check: bool, o: &RunOpts) -> Run {
    let cmd = strs(cmd);
    let r = spawn_run(&cmd, o);
    if check && r.code != 0 {
        let head: Vec<String> = cmd.iter().take(4).cloned().collect();
        let msg = if !r.stderr.trim().is_empty() { r.stderr.trim().to_string() } else { r.stdout.trim().to_string() };
        die(&format!("{}…: {}", shlex_join(&head), msg));
    }
    r
}

fn spawn_run(cmd: &[String], o: &RunOpts) -> Run {
    if cmd.is_empty() {
        return Run { code: 127, ..Default::default() };
    }
    let mut c = Command::new(&cmd[0]);
    c.args(&cmd[1..]);
    if let Some(d) = &o.cwd {
        c.current_dir(d);
    }
    for (k, v) in &o.env {
        c.env(k, v);
    }
    if o.inherit {
        c.stdin(Stdio::inherit()).stdout(Stdio::inherit()).stderr(Stdio::inherit());
        return match c.status() {
            Ok(s) => Run { code: exit_code(&s), ..Default::default() },
            Err(_) => Run { code: 127, stderr: format!("{}: not found", cmd[0]), ..Default::default() },
        };
    }
    c.stdin(if o.input.is_some() { Stdio::piped() } else { Stdio::null() });
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match c.spawn() {
        Ok(ch) => ch,
        Err(_) => return Run { code: 127, stderr: format!("{}: not found", cmd[0]), ..Default::default() },
    };
    if let Some(inp) = &o.input {
        if let Some(mut si) = child.stdin.take() {
            let inp = inp.clone();
            std::thread::spawn(move || {
                let _ = si.write_all(inp.as_bytes());
            });
        }
    }
    let mut so = child.stdout.take().unwrap();
    let mut se = child.stderr.take().unwrap();
    let t1 = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = so.read_to_end(&mut b);
        b
    });
    let t2 = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = se.read_to_end(&mut b);
        b
    });
    let mut timed_out = false;
    let status = if let Some(to) = o.timeout {
        let start = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(s)) => break Some(s),
                Ok(None) => {
                    if start.elapsed() >= to {
                        let _ = child.kill();
                        timed_out = true;
                        break child.wait().ok();
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(_) => break None,
            }
        }
    } else {
        child.wait().ok()
    };
    let stdout = String::from_utf8_lossy(&t1.join().unwrap_or_default()).into_owned();
    let stderr = String::from_utf8_lossy(&t2.join().unwrap_or_default()).into_owned();
    Run { code: status.map(|s| exit_code(&s)).unwrap_or(1), stdout, stderr, timed_out }
}

pub fn exit_code(s: &std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    s.code().unwrap_or_else(|| 128 + s.signal().unwrap_or(0))
}

/// stdout of a command, "" when it fails
pub fn out<S: AsRef<str>>(cmd: &[S]) -> String {
    let r = run(cmd, false);
    if r.code == 0 { r.stdout } else { String::new() }
}

pub fn die(msg: &str) -> ! {
    die_code(msg, 1)
}

pub fn die_code(msg: &str, code: i32) -> ! {
    let _ = std::io::stdout().flush();
    eprintln!("devctl: {msg}");
    std::process::exit(code)
}

pub fn exit(code: i32) -> ! {
    let _ = std::io::stdout().flush();
    std::process::exit(code)
}

pub fn shlex_join<S: AsRef<str>>(parts: &[S]) -> String {
    parts.iter().map(|p| shlex_quote(p.as_ref())).collect::<Vec<_>>().join(" ")
}

/// shlex.quote
pub fn shlex_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".into();
    }
    if s.chars().all(|c| c.is_ascii_alphanumeric() || "@%+=:,./-_".contains(c)) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

/// shlex.split (None on unbalanced quotes)
pub fn shlex_split(s: &str) -> Option<Vec<String>> {
    shlex::split(s)
}

pub fn deep_merge(a: &Value, b: &Value) -> Value {
    let mut res = match a {
        Value::Object(m) => m.clone(),
        _ => Map::new(),
    };
    if let Value::Object(bm) = b {
        for (k, v) in bm {
            let merged = match (v, res.get(k)) {
                (Value::Object(_), Some(cur @ Value::Object(_))) => deep_merge(cur, v),
                _ => v.clone(),
            };
            res.insert(k.clone(), merged);
        }
    }
    Value::Object(res)
}

static RX_SLUG: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"[^a-z0-9-]+").unwrap());
static RX_ENVNAME: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"[^A-Z0-9]+").unwrap());

pub fn slug(s: &str, n: usize) -> String {
    let lower = s.to_lowercase();
    let s = RX_SLUG.replace_all(&lower, "-");
    let s = s.trim_matches('-');
    let cut: String = s.chars().take(n).collect();
    let cut = cut.trim_matches('-');
    if cut.is_empty() { "x".into() } else { cut.to_string() }
}

/// slug(s) with the default length (40)
pub fn slug40(s: &str) -> String {
    slug(s, 40)
}

pub fn envname(s: &str) -> String {
    RX_ENVNAME.replace_all(&s.to_uppercase(), "_").trim_matches('_').to_string()
}

/// ps etime ([[dd-]hh:]mm:ss) to seconds
pub fn etime_to_s(et: &str) -> i64 {
    let mut days = 0;
    let mut et = et.trim();
    if let Some((d, rest)) = et.split_once('-') {
        days = d.parse().unwrap_or(0);
        et = rest;
    }
    let mut parts: Vec<i64> = et.split(':').map(|p| p.trim().parse().unwrap_or(0)).collect();
    while parts.len() < 3 {
        parts.insert(0, 0);
    }
    days * 86400 + parts[0] * 3600 + parts[1] * 60 + parts[2]
}

pub fn human(sec: Option<i64>) -> String {
    let Some(sec) = sec else { return "?".into() };
    for (unit, n) in [("d", 86400), ("h", 3600), ("m", 60)] {
        if sec >= n {
            return format!("{}{}", sec / n, unit);
        }
    }
    format!("{sec}s")
}

pub fn sha1_hex(s: &str) -> String {
    let mut h = Sha1::new();
    h.update(s.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// sha1 of json.dumps(obj, sort_keys=True), 12 hex chars (same as the Python version)
pub fn chash(obj: &Value) -> String {
    sha1_hex(&py_dumps(obj, true, None, true))[..12].to_string()
}

static DOCKER: Mutex<Option<bool>> = Mutex::new(None);

pub fn docker_ok() -> bool {
    let mut d = DOCKER.lock().unwrap();
    if d.is_none() {
        *d = Some(run(&["docker", "info", "--format", "{{.ID}}"], false).code == 0);
    }
    d.unwrap()
}

/// forget the cached `docker info` result (Python: _docker = None)
pub fn reset_docker() {
    *DOCKER.lock().unwrap() = None;
}

/// same as `kill -0 PID` exiting 0
pub fn pid_alive(p: i64) -> bool {
    unsafe { libc::kill(p as libc::pid_t, 0) == 0 }
}

/// the dashboard proxy is stale when the `devctl ui` process named by its
/// `devctl.ui-pid` label is gone (or the label is missing/unreadable)
pub fn ui_proxy_stale(owner_pid: Option<&str>) -> bool {
    match owner_pid.and_then(|o| o.trim().parse::<i64>().ok()) {
        Some(p) if p > 0 => !pid_alive(p),
        _ => true,
    }
}

pub fn need_docker() {
    if !docker_ok() {
        die("docker is not running (start OrbStack)");
    }
}

pub fn settings() -> Value {
    let g = read_toml(&GLOBAL_FILE);
    let mut s = Map::new();
    for (k, v) in SETTINGS().as_object().unwrap() {
        s.insert(k.clone(), g.get(k).cloned().unwrap_or_else(|| v.clone()));
    }
    let roots: Vec<Value> = s["src_roots"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|p| p.as_str())
        .map(|p| Value::String(ps(&resolve_path(&expanduser(p)))))
        .collect();
    s.insert("src_roots".into(), Value::Array(roots));
    Value::Object(s)
}

pub fn src_roots() -> Vec<String> {
    list_str(&settings()["src_roots"])
}

pub fn now_iso() -> String {
    chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

pub fn strftime(fmt: &str) -> String {
    chrono::Local::now().format(fmt).to_string()
}

/// time.time()
pub fn now_ts() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// datetime.fromisoformat(s).timestamp() for local "YYYY-MM-DDTHH:MM:SS" (and RFC3339) strings
pub fn parse_iso(s: &str) -> Option<f64> {
    if let Ok(d) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(d.timestamp() as f64);
    }
    for f in ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S", "%Y-%m-%d"] {
        if let Ok(n) = chrono::NaiveDateTime::parse_from_str(s, f) {
            return n.and_local_timezone(chrono::Local).single().map(|d| d.timestamp() as f64);
        }
        if let Ok(n) = chrono::NaiveDate::parse_from_str(s, f) {
            return n.and_hms_opt(0, 0, 0)?.and_local_timezone(chrono::Local).single().map(|d| d.timestamp() as f64);
        }
    }
    None
}

// ============================================================ dict helpers
/// Python truthiness
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(true),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

pub fn obj() -> Value {
    Value::Object(Map::new())
}

/// d.get(k) as a non-empty string (Python `d.get(k) or None`)
pub fn gs(v: &Value, k: &str) -> Option<String> {
    match v.get(k) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(Value::Bool(b)) => Some(if *b { "True".into() } else { "False".into() }),
        _ => None,
    }
}

/// d.get(k, "") as a string
pub fn gstr(v: &Value, k: &str) -> String {
    gs(v, k).unwrap_or_default()
}

pub fn gb(v: &Value, k: &str) -> bool {
    v.get(k).map(truthy).unwrap_or(false)
}

pub fn gi(v: &Value, k: &str) -> Option<i64> {
    match v.get(k) {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Some(Value::String(s)) => s.trim().parse().ok(),
        Some(Value::Bool(b)) => Some(*b as i64),
        _ => None,
    }
}

/// d.get(k) or {} / [] etc: the value or Null
pub fn gv(v: &Value, k: &str) -> Value {
    v.get(k).cloned().unwrap_or(Value::Null)
}

/// d.get(k) or {} as an object map
pub fn gmap(v: &Value, k: &str) -> Map<String, Value> {
    match v.get(k) {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    }
}

/// d.get(k) or [] as a vector
pub fn garr(v: &Value, k: &str) -> Vec<Value> {
    match v.get(k) {
        Some(Value::Array(a)) => a.clone(),
        _ => Vec::new(),
    }
}

/// a JSON list of strings (non-strings stringified)
pub fn list_str(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a.iter().map(vstr).collect(),
        _ => Vec::new(),
    }
}

pub fn glist(v: &Value, k: &str) -> Vec<String> {
    v.get(k).map(list_str).unwrap_or_default()
}

/// str(value) for scalars (strings unquoted)
pub fn vstr(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True".into() } else { "False".into() },
        Value::Number(n) => py_num(n),
        other => py_dumps(other, false, None, false),
    }
}

pub fn set(v: &mut Value, k: &str, x: Value) {
    if !v.is_object() {
        *v = obj();
    }
    v.as_object_mut().unwrap().insert(k.to_string(), x);
}

/// d.setdefault(k, {}) returning a mutable reference
pub fn entry<'a>(v: &'a mut Value, k: &str) -> &'a mut Value {
    if !v.is_object() {
        *v = obj();
    }
    v.as_object_mut().unwrap().entry(k.to_string()).or_insert_with(obj)
}

pub fn to_val<T: Serialize>(t: &T) -> Value {
    serde_json::to_value(t).unwrap_or(Value::Null)
}

pub fn strv<S: AsRef<str>>(s: S) -> Value {
    Value::String(s.as_ref().to_string())
}

pub fn opt_v(s: Option<String>) -> Value {
    s.map(Value::String).unwrap_or(Value::Null)
}

// ===================================================== Python-compatible JSON
fn py_num(n: &serde_json::Number) -> String {
    if n.is_f64() {
        let f = n.as_f64().unwrap();
        if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e16 {
            return format!("{f:.1}");
        }
        return format!("{f}");
    }
    n.to_string()
}

fn py_str(s: &str, ensure_ascii: bool, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if ensure_ascii && (c as u32) > 0x7e => {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{:04x}", u));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// json.dumps(v, sort_keys=?, indent=?, ensure_ascii=?) with Python's separators
pub fn py_dumps(v: &Value, sort_keys: bool, indent: Option<usize>, ensure_ascii: bool) -> String {
    let mut out = String::new();
    py_dump(v, sort_keys, indent, ensure_ascii, 0, &mut out);
    out
}

fn py_dump(v: &Value, sk: bool, ind: Option<usize>, ea: bool, level: usize, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&py_num(n)),
        Value::String(s) => py_str(s, ea, out),
        Value::Array(a) => {
            if a.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                    if ind.is_none() {
                        out.push(' ');
                    }
                }
                if let Some(n) = ind {
                    out.push('\n');
                    out.push_str(&" ".repeat(n * (level + 1)));
                }
                py_dump(x, sk, ind, ea, level + 1, out);
            }
            if let Some(n) = ind {
                out.push('\n');
                out.push_str(&" ".repeat(n * level));
            }
            out.push(']');
        }
        Value::Object(m) => {
            if m.is_empty() {
                out.push_str("{}");
                return;
            }
            let mut keys: Vec<&String> = m.keys().collect();
            if sk {
                keys.sort();
            }
            out.push('{');
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                    if ind.is_none() {
                        out.push(' ');
                    }
                }
                if let Some(n) = ind {
                    out.push('\n');
                    out.push_str(&" ".repeat(n * (level + 1)));
                }
                py_str(k, ea, out);
                out.push_str(": ");
                py_dump(&m[*k], sk, ind, ea, level + 1, out);
            }
            if let Some(n) = ind {
                out.push('\n');
                out.push_str(&" ".repeat(n * level));
            }
            out.push('}');
        }
    }
}

/// json.dumps(v) (default separators, ensure_ascii)
pub fn dumps(v: &Value) -> String {
    py_dumps(v, false, None, true)
}

/// json.dumps(v, indent=2, sort_keys=True): how devctl writes its JSON files
pub fn dumps_file(v: &Value) -> String {
    py_dumps(v, true, Some(2), true)
}

/// json.dumps(v, indent=2): pretty output for --json
pub fn dumps_pretty(v: &Value) -> String {
    py_dumps(v, false, Some(2), true)
}

/// compact JSON (separators=(",", ":"))
pub fn dumps_compact(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

pub fn read_json(p: &Path) -> Value {
    std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(obj)
}

pub fn write_json(p: &Path, v: &Value) {
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, dumps_file(v));
}

// ====================================================================== toml
fn toml_to_json(t: toml::Value) -> Value {
    match t {
        toml::Value::String(s) => Value::String(s),
        toml::Value::Integer(i) => Value::from(i),
        toml::Value::Float(f) => serde_json::Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null),
        toml::Value::Boolean(b) => Value::Bool(b),
        toml::Value::Datetime(d) => Value::String(d.to_string()),
        toml::Value::Array(a) => Value::Array(a.into_iter().map(toml_to_json).collect()),
        toml::Value::Table(t) => Value::Object(t.into_iter().map(|(k, v)| (k, toml_to_json(v))).collect()),
    }
}

pub fn parse_toml(text: &str) -> Result<Value, String> {
    text.parse::<toml::Table>().map(|t| toml_to_json(toml::Value::Table(t))).map_err(|e| e.to_string())
}

/// a TOML file as a dict: {} when missing, die when invalid
pub fn read_toml(p: &Path) -> Value {
    match std::fs::read_to_string(p) {
        Err(_) => obj(),
        Ok(text) => match parse_toml(&text) {
            Ok(v) => v,
            Err(e) => die(&format!("{}: {}", p.display(), e.trim())),
        },
    }
}

static RX_TKEY: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^[A-Za-z0-9_-]+$").unwrap());

pub fn _tkey(k: &str) -> String {
    if RX_TKEY.is_match(k) { k.to_string() } else { py_dumps(&strv(k), false, None, true) }
}

pub fn _tval(v: &Value) -> String {
    match v {
        Value::Bool(b) => if *b { "true".into() } else { "false".into() },
        Value::Number(n) => py_num(n),
        Value::String(s) => py_dumps(&strv(s), false, None, false),
        Value::Array(a) => format!("[{}]", a.iter().map(_tval).collect::<Vec<_>>().join(", ")),
        Value::Object(m) => format!(
            "{{ {} }}",
            m.iter().map(|(k, x)| format!("{} = {}", _tkey(k), _tval(x))).collect::<Vec<_>>().join(", ")
        ),
        Value::Null => "\"\"".into(),
    }
}

pub const INLINE: [&str; 1] = ["env"];

pub fn dump_toml(d: &Value, path: &[String]) -> String {
    let mut lines = Vec::new();
    let mut tables = Vec::new();
    if let Value::Object(m) = d {
        for (k, v) in m {
            if v.is_null() {
                continue; // TOML has no null
            }
            if v.is_object() && !INLINE.contains(&k.as_str()) {
                tables.push((k, v));
            } else {
                lines.push(format!("{} = {}", _tkey(k), _tval(v)));
            }
        }
    }
    let mut text = String::new();
    if !lines.is_empty() && !path.is_empty() {
        text += &format!("[{}]\n", path.iter().map(|p| _tkey(p)).collect::<Vec<_>>().join("."));
    }
    if !lines.is_empty() {
        text += &(lines.join("\n") + "\n");
    }
    for (k, v) in tables {
        let mut p = path.to_vec();
        p.push(k.clone());
        let sub = dump_toml(v, &p);
        if !sub.is_empty() {
            if !text.is_empty() {
                text.push('\n');
            }
            text += &sub;
        }
    }
    text
}

pub fn write_toml(p: &Path, d: &Value) {
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut d = d.clone();
    if p.parent() == Some(PROJECTS_DIR.as_path()) && !p.exists() && d.get("created_by").is_none() {
        // a new project file: remember who made it (an agent via its session, or you)
        let mut m = Map::new();
        m.insert("created_by".into(), strv(author()));
        m.insert("created_at".into(), strv(now_iso()));
        if let Value::Object(o) = d {
            for (k, v) in o {
                m.insert(k, v);
            }
        }
        d = Value::Object(m);
    }
    if let Err(e) = std::fs::write(
        p,
        format!("# managed by devctl (edit freely; devctl commands rewrite this file)\n\n{}", dump_toml(&d, &[])),
    ) {
        die(&format!("{}: {}", p.display(), e));
    }
}

// =========================================================== worktree state
pub fn load_state() -> Value {
    read_json(&WT_STATE)
}

pub fn save_state(d: &Value) {
    write_json(&WT_STATE, d);
}

// ================================================================== argparse
/// The parsed command line (argparse's Namespace): dest name -> value.
/// Strings are Value::String, flags Value::Bool, ints Value::Number, repeated/nargs options
/// Value::Array, absent options Value::Null.
#[derive(Debug, Clone, Default)]
pub struct Args(pub Map<String, Value>);

impl Args {
    pub fn new() -> Self {
        Args(Map::new())
    }
    /// the option as a string (Some("") when given empty); None when absent/null
    pub fn s(&self, k: &str) -> Option<String> {
        match self.0.get(k) {
            Some(Value::String(s)) => Some(s.clone()),
            Some(Value::Number(n)) => Some(n.to_string()),
            _ => None,
        }
    }
    /// truthy
    pub fn b(&self, k: &str) -> bool {
        self.0.get(k).map(truthy).unwrap_or(false)
    }
    pub fn i(&self, k: &str) -> Option<i64> {
        gi(&Value::Object(self.0.clone()), k)
    }
    pub fn list(&self, k: &str) -> Vec<String> {
        self.0.get(k).map(list_str).unwrap_or_default()
    }
    pub fn v(&self, k: &str) -> Value {
        self.0.get(k).cloned().unwrap_or(Value::Null)
    }
    pub fn set(&mut self, k: &str, v: Value) -> &mut Self {
        self.0.insert(k.to_string(), v);
        self
    }
    /// a copy with one value changed (argparse.Namespace(**{**vars(a), k: v}))
    pub fn with(&self, k: &str, v: Value) -> Args {
        let mut a = self.clone();
        a.set(k, v);
        a
    }
    pub fn from_pairs(pairs: &[(&str, Value)]) -> Args {
        let mut a = Args::new();
        for (k, v) in pairs {
            a.set(k, v.clone());
        }
        a
    }
}

// ================================================================= resources
/// A thing devctl reports: a container, pod, compose stack or host process.
#[derive(Debug, Clone, Serialize, Default)]
pub struct Resource {
    pub id: String,
    /// pod | project | global | compose | container | process
    pub kind: String,
    pub name: String,
    pub project: Option<String>,
    pub worktree: Option<String>,
    pub folder: Option<String>,
    pub folder_exists: Option<bool>,
    pub domain: Option<String>,
    pub ports: Vec<String>,
    pub age_s: Option<i64>,
    pub session: Option<String>,
    pub session_alive: Option<bool>,
    /// active | idle | orphan | unknown
    pub status: String,
    pub reason: String,
    /// human/agent note, or the service's configured description
    pub description: Option<String>,
    pub note_by: Option<String>,
    pub detail: Value,
}

impl Resource {
    pub fn new(id: &str, kind: &str, name: &str, project: Option<String>) -> Self {
        Resource {
            id: id.into(),
            kind: kind.into(),
            name: name.into(),
            project,
            status: "active".into(),
            detail: obj(),
            ..Default::default()
        }
    }
    /// dataclasses.asdict
    pub fn asdict(&self) -> Value {
        to_val(self)
    }
}

// ===================================================================== notes
/// notes/assignments used to live in the state folder: move them once.
pub fn _migrate(new: &Path) {
    let old = STATE_DIR.join(new.file_name().unwrap_or_default());
    if !new.exists() && old.exists() && old != new {
        if let Some(p) = new.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        if std::fs::rename(&old, new).is_err() {
            let _ = std::fs::copy(&old, new);
            let _ = std::fs::remove_file(&old);
        }
    }
}

pub fn load_notes() -> Value {
    _migrate(&NOTES);
    read_json(&NOTES)
}

pub fn save_notes(d: &Value) {
    write_json(&NOTES, d);
}

/// stable identity of a host process across restarts (PIDs change, command+folder don't).
pub fn proc_key(args: &str, cwd: Option<&str>) -> String {
    format!("proc:{}", &sha1_hex(&format!("{}\0{}", args, cwd.unwrap_or("")))[..16])
}

pub fn load_creators() -> Value {
    read_json(&CREATORS)
}

pub fn load_assign() -> Value {
    _migrate(&ASSIGN);
    read_json(&ASSIGN)
}

pub fn save_assign(d: &Value) {
    write_json(&ASSIGN, d);
}

// ==================================================================== agents
// Coding agents devctl recognises. An agent is known by its process (`process`, a regex on
// the executable name) and, when it exports them, env vars on everything it starts
// (`pid_env`: the agent's PID, `session_env`: its session id). Add others in config.toml:
//   [[agents]]
//   name = "my-agent"
//   process = "(^|/)my-agent$"
// Any agent (or wrapper script) can also export DEVCTL_AGENT_PID / DEVCTL_AGENT_SESSION /
// DEVCTL_AGENT_NAME: that works without configuration.
pub fn AGENTS_DEFAULT() -> Vec<Value> {
    vec![
        json!({"name": "claude", "process": "(?i)claude", "pid_env": "CLAUDE_PID", "session_env": "CLAUDE_CODE_SESSION_ID"}),
        json!({"name": "codex", "process": "(^|/)codex$"}),
        json!({"name": "gemini", "process": "(^|/)gemini$"}),
        json!({"name": "kiro", "process": "(^|/)kiro(-cli)?$"}),
        json!({"name": "cursor-agent", "process": "(^|/)cursor-agent$"}),
        json!({"name": "opencode", "process": "(^|/)opencode$"}),
        json!({"name": "aider", "process": "(^|/)aider$"}),
        json!({"name": "goose", "process": "(^|/)goose$"}),
        json!({"name": "amp", "process": "(^|/)amp$"}),
        json!({"name": "agent", "pid_env": "DEVCTL_AGENT_PID", "session_env": "DEVCTL_AGENT_SESSION"}),
    ]
}

pub fn agents() -> Vec<Value> {
    let extra = garr(&read_toml(&GLOBAL_FILE), "agents");
    let names: Vec<String> = extra.iter().filter_map(|a| gs(a, "name")).collect();
    let mut res: Vec<Value> =
        AGENTS_DEFAULT().into_iter().filter(|a| !names.contains(&gstr(a, "name"))).collect();
    res.extend(extra);
    res
}

/// a Python regex compiled with fancy_regex (lookarounds etc.); None when invalid
pub fn rx(pat: &str) -> Option<fancy_regex::Regex> {
    fancy_regex::Regex::new(pat).ok()
}

/// re.search(pat, s) for a Python-syntax pattern (false when the pattern is invalid)
pub fn rx_search(pat: &str, s: &str) -> bool {
    rx(pat).map(|r| r.is_match(s).unwrap_or(false)).unwrap_or(false)
}

fn env_lookup(envtxt: Option<&str>, key: &str) -> Option<String> {
    match envtxt {
        None => env(key),
        Some(t) => {
            let r = regex::Regex::new(&format!(r"(?:^|\s){}=(\S+)", regex::escape(key))).ok()?;
            r.captures(t).map(|c| c[1].to_string())
        }
    }
}

/// (agent name, agent pid, session id) from an environment: a process's (`ps -E` text) or ours.
pub fn agent_from_env(envtxt: Option<&str>) -> (Option<String>, Option<i64>, Option<String>) {
    // explicit DEVCTL_AGENT_* first: a wrapper's own markers beat what it inherited
    let mut ags = agents();
    ags.sort_by_key(|x| gstr(x, "name") != "agent");
    for ag in ags {
        let mut pid = None;
        let mut sid = None;
        for (key, kind) in [(gs(&ag, "pid_env"), "pid"), (gs(&ag, "session_env"), "sid")] {
            let Some(key) = key else { continue };
            let v = env_lookup(envtxt, &key);
            match v {
                Some(v) if kind == "pid" && !v.is_empty() && v.chars().all(|c| c.is_ascii_digit()) => {
                    pid = v.parse().ok()
                }
                Some(v) if kind == "sid" && !v.is_empty() => sid = Some(v),
                _ => {}
            }
        }
        if pid.is_some() || sid.is_some() {
            let mut name = gstr(&ag, "name");
            if name == "agent" {
                name = env_lookup(envtxt, "DEVCTL_AGENT_NAME").unwrap_or_else(|| "agent".into());
            }
            return (Some(name), pid, sid);
        }
    }
    (None, None, None)
}

/// running coding agents: pid -> agent name.
pub fn agent_pids() -> HashMap<i64, String> {
    let rxs: Vec<(fancy_regex::Regex, String)> = agents()
        .iter()
        .filter_map(|a| gs(a, "process").and_then(|p| rx(&p)).map(|r| (r, gstr(a, "name"))))
        .collect();
    let mut res = HashMap::new();
    for line in out(&["ps", "-Ao", "pid=,comm="]).lines() {
        let line = line.trim();
        let (pid, comm) = line.split_once(' ').unwrap_or((line, ""));
        let comm = comm.trim();
        for (r, name) in &rxs {
            if r.is_match(comm).unwrap_or(false) {
                if let Ok(p) = pid.parse() {
                    res.insert(p, name.clone());
                }
                break;
            }
        }
    }
    res
}

pub fn getppid() -> i64 {
    std::os::unix::process::parent_id() as i64
}

/// who is making a change: DEVCTL_AUTHOR > an agent session (from its env or an agent among
/// our ancestors) > the user.
pub fn author() -> String {
    if let Some(a) = env("DEVCTL_AUTHOR") {
        return a;
    }
    let (name, pid, sid) = agent_from_env(None);
    if let Some(name) = name {
        let id = sid.unwrap_or_else(|| pid.map(|p| p.to_string()).unwrap_or_default());
        return format!("{}:{}", name, id.chars().take(8).collect::<String>());
    }
    let ap = agent_pids();
    let (mut q, mut hops) = (getppid(), 0);
    while q > 1 && hops < 10 {
        if let Some(n) = ap.get(&q) {
            return format!("{n}:{q}");
        }
        q = out(&["ps", "-o", "ppid=", "-p", &q.to_string()]).trim().parse().unwrap_or(1);
        hops += 1;
    }
    "user".into()
}

pub fn is_agent_author(by: &str) -> bool {
    !by.is_empty() && agents().iter().any(|a| gstr(a, "name") == by.split(':').next().unwrap_or(""))
}

/// print to stdout, ignoring a closed pipe (Python would raise BrokenPipeError and exit)
#[macro_export]
macro_rules! say {
    () => { $crate::util::say_str("\n") };
    ($($t:tt)*) => { $crate::util::say_str(&(format!($($t)*) + "\n")) };
}

pub fn say_str(s: &str) {
    let mut o = std::io::stdout().lock();
    if o.write_all(s.as_bytes()).is_err() {
        std::process::exit(0);
    }
}

pub fn isatty(fd: i32) -> bool {
    unsafe { libc::isatty(fd) == 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_detection() {
        assert_eq!(
            agent_from_env(Some("X=1 CLAUDE_PID=42 CLAUDE_CODE_SESSION_ID=s1")),
            (Some("claude".into()), Some(42), Some("s1".into()))
        );
        assert_eq!(
            agent_from_env(Some("DEVCTL_AGENT_NAME=bot DEVCTL_AGENT_SESSION=abc CLAUDE_PID=1")),
            (Some("bot".into()), None, Some("abc".into()))
        );
        assert_eq!(agent_from_env(Some("PATH=/bin")), (None, None, None));
        assert!(is_agent_author("codex:1234") && !is_agent_author("user"));
    }

    #[test]
    fn helpers() {
        assert_eq!(slug("Hello World!!", 40), "hello-world");
        assert_eq!(slug("---", 40), "x");
        assert_eq!(envname("my-svc.db"), "MY_SVC_DB");
        assert_eq!(etime_to_s("1-02:03:04"), 93784);
        assert_eq!(etime_to_s("05:06"), 306);
        assert_eq!(human(Some(7200)), "2h");
        assert_eq!(human(None), "?");
        // same bytes as Python's json.dumps(..., sort_keys=True), so container hashes carry over
        assert_eq!(py_dumps(&json!({"b": [1, "\u{e9}"], "a": null}), true, None, true), "{\"a\": null, \"b\": [1, \"\\u00e9\"]}");
        assert_eq!(chash(&json!(["alpine:3", [], [], {}])), "b9454c83f622");
    }

    #[test]
    fn toml_roundtrip() {
        let v = json!({"owner": "acme", "env": {"A": "1"}, "services": {"pg": {"image": "postgres:17", "ports": [5432]}}});
        let t = dump_toml(&v, &[]);
        assert_eq!(t, "owner = \"acme\"\nenv = { A = \"1\" }\n\n[services.pg]\nimage = \"postgres:17\"\nports = [5432]\n");
        assert_eq!(parse_toml(&t).unwrap(), v);
    }

    #[test]
    fn ui_proxy_stale_follows_the_owner_pid() {
        let me = std::process::id().to_string();
        assert!(!ui_proxy_stale(Some(&me)), "a live owner keeps the proxy");
        assert!(ui_proxy_stale(None), "no label: stale");
        assert!(ui_proxy_stale(Some("")), "empty label: stale");
        assert!(ui_proxy_stale(Some("not-a-pid")), "unreadable label: stale");
        assert!(ui_proxy_stale(Some("0")), "pid 0 is never a dashboard");
        // highest pid on macOS/Linux is far below this
        assert!(ui_proxy_stale(Some("2147483000")), "dead owner: stale");
    }

    #[test]
    fn notifications_default_off() {
        assert_eq!(SETTINGS()["notifications"], serde_json::Value::Bool(false));
    }
}
