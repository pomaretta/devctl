//! Host processes and containers: collect, trace, kill, ps-style tools, notes targets,
//! ignore list and the namespace check (Python lines 1513-2449).
#![allow(dead_code)]

use crate::core::*;
use crate::util::*;
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Write;
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

// ================================================================ py helpers
/// str.split(None, maxsplit): whitespace runs, leading whitespace dropped, the remainder
/// (after `maxsplit` splits) kept as is (trailing whitespace included).
fn py_split(s: &str, maxsplit: usize) -> Vec<String> {
    let mut res = Vec::new();
    let mut rest = s.trim_start();
    while !rest.is_empty() {
        if res.len() == maxsplit {
            res.push(rest.to_string());
            break;
        }
        match rest.find(char::is_whitespace) {
            Some(i) => {
                res.push(rest[..i].to_string());
                rest = rest[i..].trim_start();
            }
            None => {
                res.push(rest.to_string());
                break;
            }
        }
    }
    res
}

/// str.split()
fn wsplit(s: &str) -> Vec<String> {
    s.split_whitespace().map(String::from).collect()
}

fn isdigit(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

fn take(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// str(pathlib.PurePosixPath(s)): collapse "//" and "." components, drop a trailing slash.
fn py_path(s: &str) -> String {
    if s.is_empty() {
        return ".".into();
    }
    let lead = if s.starts_with("//") && !s.starts_with("///") {
        "//"
    } else if s.starts_with('/') {
        "/"
    } else {
        ""
    };
    let parts: Vec<&str> = s.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    let body = parts.join("/");
    if lead.is_empty() && body.is_empty() {
        return ".".into();
    }
    format!("{lead}{body}")
}

/// Path(s).name
fn pname(s: &str) -> String {
    let p = py_path(s);
    if p == "." || p == "/" || p == "//" {
        return String::new();
    }
    p.rsplit('/').next().unwrap_or("").to_string()
}

/// repr(str)
fn py_repr(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut o = String::new();
    o.push(q);
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if c == q => {
                o.push('\\');
                o.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => o.push_str(&format!("\\x{:02x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push(q);
    o
}

/// str(float)
fn pyf(f: f64) -> String {
    if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e16 {
        format!("{f:.1}")
    } else {
        format!("{f}")
    }
}

/// round(x, 1)
fn round1(x: f64) -> f64 {
    format!("{x:.1}").parse().unwrap_or(x)
}

fn fnum(v: Option<&Value>) -> f64 {
    v.and_then(|x| x.as_f64()).unwrap_or(0.0)
}

fn opt_str(v: &Value, k: &str) -> Option<String> {
    match v.get(k) {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(x) => Some(vstr(x)),
    }
}

fn owner_of(project: &Option<String>, worktree: &Option<String>) -> String {
    [project, worktree]
        .iter()
        .filter_map(|x| x.as_ref().filter(|s| !s.is_empty()).cloned())
        .collect::<Vec<_>>()
        .join("/")
}

fn ci_regex(pat: &str) -> Result<fancy_regex::Regex, fancy_regex::Error> {
    fancy_regex::RegexBuilder::new(pat).case_insensitive(true).build()
}

fn rsearch(r: &fancy_regex::Regex, s: &str) -> bool {
    r.is_match(s).unwrap_or(false)
}

fn hb(n: f64) -> String {
    crate::report::hbytes(n)
}

fn getpid() -> i64 {
    std::process::id() as i64
}

// ============================================================ project paths
struct StateCache {
    t: f64,
    /// worktree state, longest top first
    v: Vec<(String, Value)>,
    /// project `paths`, longest first
    paths: Vec<(String, String)>,
}

static _STATE_CACHE: LazyLock<Mutex<StateCache>> =
    LazyLock::new(|| Mutex::new(StateCache { t: 0.0, v: Vec::new(), paths: Vec::new() }));

static RX_AGENT_WT: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"([^/]+)/\.[a-z][a-z0-9-]*/worktrees/([^/]+)").unwrap());

pub fn project_from_path(p: Option<&str>, roots: &[String]) -> (Option<String>, Option<String>) {
    let p = match p {
        Some(p) if !p.is_empty() => p,
        _ => return (None, None),
    };
    let (v, paths) = {
        let mut c = _STATE_CACHE.lock().unwrap();
        if now_ts() - c.t > 2.0 {
            c.t = now_ts();
            let st = load_state();
            let mut v: Vec<(String, Value)> = match st {
                Value::Object(m) => m.into_iter().collect(),
                _ => Vec::new(),
            };
            v.sort_by_key(|kv| std::cmp::Reverse(kv.0.chars().count()));
            let mut paths: Map<String, Value> = Map::new();
            for f in glob_toml(&PROJECTS_DIR) {
                let stem = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                for pp in glob_list(&read_toml(&f), "paths") {
                    paths.insert(ps(&resolve_path(&expanduser(&pp))), strv(&stem));
                }
            }
            let mut pv: Vec<(String, String)> = paths.into_iter().map(|(k, x)| (k, vstr(&x))).collect();
            pv.sort_by_key(|kv| std::cmp::Reverse(kv.0.chars().count()));
            c.v = v;
            c.paths = pv;
        }
        (c.v.clone(), c.paths.clone())
    };
    for (top, x) in &v {
        if p == top || p.starts_with(&format!("{top}/")) {
            return (opt_str(x, "repo"), opt_str(x, "worktree"));
        }
    }
    for (top, proj) in &paths {
        if p == top || p.starts_with(&format!("{top}/")) {
            let rest = p[top.len()..].trim_matches('/').split('/').next().unwrap_or("").to_string();
            return (Some(proj.clone()), if rest.is_empty() { Some(pname(top)) } else { None });
        }
    }
    if let Some(m) = RX_AGENT_WT.captures(p) {
        return (Some(m[1].to_string()), Some(m[2].to_string()));
    }
    for r in roots {
        if let Some(rest) = p.strip_prefix(&format!("{r}/")) {
            let parts: Vec<&str> = rest.split('/').collect();
            return (Some(if parts.len() > 1 { parts[1] } else { parts[0] }.to_string()), None);
        }
    }
    (None, None)
}

/// read_toml(f).get(k) or [] as strings
fn glob_list(v: &Value, k: &str) -> Vec<String> {
    match v.get(k) {
        Some(x) if truthy(x) => list_str(x),
        _ => Vec::new(),
    }
}

// =============================================================== containers
static RX_FRAC: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\.(\d{6})\d*").unwrap());

fn iso_ts(s: &str) -> Option<f64> {
    if let Ok(d) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(d.timestamp() as f64 + d.timestamp_subsec_nanos() as f64 / 1e9);
    }
    for f in ["%Y-%m-%dT%H:%M:%S%.f%:z", "%Y-%m-%d %H:%M:%S%.f%:z"] {
        if let Ok(d) = chrono::DateTime::parse_from_str(s, f) {
            return Some(d.timestamp() as f64 + d.timestamp_subsec_nanos() as f64 / 1e9);
        }
    }
    for f in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M"] {
        if let Ok(n) = chrono::NaiveDateTime::parse_from_str(s, f) {
            let d = n.and_local_timezone(chrono::Local).single()?;
            return Some(d.timestamp() as f64 + d.timestamp_subsec_nanos() as f64 / 1e9);
        }
    }
    if let Ok(n) = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        let d = n.and_hms_opt(0, 0, 0)?.and_local_timezone(chrono::Local).single()?;
        return Some(d.timestamp() as f64);
    }
    None
}

pub fn _age(cs: &[Value]) -> Option<i64> {
    let ts = cs.iter().map(|c| gstr(&c["State"], "StartedAt")).min()?;
    let ts = RX_FRAC.replace_all(&ts, ".$1").replace('Z', "+00:00");
    iso_ts(&ts).map(|t| (now_ts() - t) as i64)
}

pub fn _ports(cs: &[Value]) -> Vec<String> {
    let mut set: BTreeSet<String> = BTreeSet::new();
    for c in cs {
        if let Some(Value::Object(m)) = c["NetworkSettings"].get("Ports") {
            for (cport, binds) in m {
                if let Value::Array(bs) = binds {
                    for b in bs {
                        set.insert(format!("{}->{}", vstr(&gv(b, "HostPort")), cport.split('/').next().unwrap_or("")));
                    }
                }
            }
        }
    }
    let mut v: Vec<String> = set.into_iter().collect();
    v.sort_by_key(|p| p.split("->").next().unwrap_or("").parse::<i64>().unwrap_or(0));
    v
}

/// label value as Python's lb.get(k): the string (even empty) or None
fn lab(lb: &Value, k: &str) -> Option<String> {
    opt_str(lb, k)
}

fn label_ports(lb: &Value) -> Vec<String> {
    lab(lb, "devctl.ports").unwrap_or_default().split(',').filter(|p| !p.is_empty()).map(String::from).collect()
}

fn labels_of(c: &Value) -> Value {
    match c["Config"].get("Labels") {
        Some(v @ Value::Object(_)) => v.clone(),
        _ => obj(),
    }
}

fn cname(c: &Value) -> String {
    gstr(c, "Name").trim_start_matches('/').to_string()
}

fn push_group(groups: &mut Vec<(String, Vec<Value>)>, k: String, c: Value) {
    if let Some(g) = groups.iter_mut().find(|g| g.0 == k) {
        g.1.push(c);
    } else {
        groups.push((k, vec![c]));
    }
}

pub fn collect_containers(cfg: &Value) -> Vec<Resource> {
    if !docker_ok() {
        return Vec::new();
    }
    let ids = wsplit(&out(&["docker", "ps", "-q"]));
    if ids.is_empty() {
        return Vec::new();
    }
    let mut cmd: Vec<String> = vec!["docker".into(), "inspect".into()];
    cmd.extend(ids);
    let raw = out(&cmd);
    let data: Value = serde_json::from_str(if raw.is_empty() { "[]" } else { &raw }).unwrap_or(Value::Array(vec![]));
    let data = match data {
        Value::Array(a) => a,
        _ => Vec::new(),
    };
    let roots = list_str(&cfg["src_roots"]);
    let mut pods: Vec<(String, Vec<Value>)> = Vec::new();
    let mut compose: Vec<(String, Vec<Value>)> = Vec::new();
    let mut shared: Vec<Value> = Vec::new();
    let mut singles: Vec<Value> = Vec::new();
    let mut stale_ui: Vec<Resource> = Vec::new();
    for c in data {
        let lb = labels_of(&c);
        if lab(&lb, "devctl.kind").as_deref() == Some("ui") {
            // devctl's own dashboard proxy: hidden while its dashboard runs,
            // a leftover once that process is gone (it forwards to nothing)
            let owner = lab(&lb, "devctl.ui-pid");
            if !ui_proxy_stale(owner.as_deref()) {
                continue;
            }
            let n = cname(&c);
            let mut r = Resource::new(&format!("container:{n}"), "container", &n, None);
            r.domain = Some(UI_DOMAIN.to_string());
            r.age_s = _age(std::slice::from_ref(&c));
            r.status = "orphan".into();
            r.reason = format!(
                "devctl ui proxy; its dashboard (pid {}) is gone",
                owner.filter(|o| !o.is_empty()).unwrap_or_else(|| "?".into())
            );
            r.detail = json!({"image": gv(&c["Config"], "Image"), "label_desc": "devctl dashboard proxy"});
            stale_ui.push(r);
            continue;
        }
        if let Some(pn) = gs(&lb, "devctl.pod-name") {
            push_group(&mut pods, pn, c);
        } else if lab(&lb, "devctl.kind").unwrap_or_default().ends_with("-service") {
            shared.push(c);
        } else if let Some(cp) = gs(&lb, "com.docker.compose.project") {
            push_group(&mut compose, cp, c);
        } else {
            singles.push(c);
        }
    }
    let mut res = stale_ui;
    for (pod, cs) in &pods {
        let lb = cs
            .iter()
            .map(labels_of)
            .find(|l| lab(l, "devctl.kind").as_deref() == Some("pod"))
            .unwrap_or_else(|| labels_of(&cs[0]));
        let folder = lab(&lb, "devctl.dir");
        let exists = folder.as_ref().filter(|f| !f.is_empty()).map(|f| Path::new(f).is_dir());
        let mut members = Vec::new();
        for c in cs {
            let cl = labels_of(c);
            if lab(&cl, "devctl.kind").as_deref() == Some("pod") {
                continue;
            }
            members.push(json!({
                "name": cname(c), "kind": opt_v(lab(&cl, "devctl.kind")),
                "service": opt_v(lab(&cl, "devctl.service")), "domain": opt_v(lab(&cl, "devctl.domain")),
                "ports": label_ports(&cl),
                "cmd": opt_v(lab(&cl, "devctl.cmd")), "image": gv(&c["Config"], "Image"),
                "description": opt_v(gs(&cl, "devctl.desc")),
                "age_s": _age(std::slice::from_ref(c)),
            }));
        }
        let n = members.len();
        let mut r = Resource::new(&format!("pod:{pod}"), "pod", pod, lab(&lb, "devctl.repo"));
        r.worktree = lab(&lb, "devctl.worktree");
        r.folder = folder;
        r.folder_exists = exists;
        r.domain = lab(&lb, "devctl.domain");
        r.age_s = _age(cs);
        r.session = lab(&lb, "devctl.session");
        r.detail = json!({"members": members});
        if exists == Some(false) {
            r.status = "orphan".into();
            r.reason = "worktree folder deleted".into();
        } else {
            r.reason = format!("{n} service(s)/run(s)");
        }
        res.push(r);
    }
    // users of each shared service: independent docker calls, run them together
    let users_all: Vec<Vec<String>> = std::thread::scope(|s| {
        let hs: Vec<_> = shared
            .iter()
            .map(|c| {
                let dom = gs(&labels_of(c), "devctl.domain");
                s.spawn(move || dom.map(|d| users_of(&d)).unwrap_or_default())
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap_or_default()).collect()
    });
    let mut defined_cache: HashMap<String, Value> = HashMap::new();
    for (c, users) in shared.iter().zip(users_all) {
        let lb = labels_of(c);
        let kind = lab(&lb, "devctl.kind").unwrap_or_default();
        let scope = kind.split('-').next().unwrap_or("").to_string();
        let n = cname(c);
        let dom = lab(&lb, "devctl.domain");
        let persistent = lab(&lb, "devctl.persistent").as_deref() == Some("true");
        let mut r = Resource::new(
            &format!("{scope}:{n}"),
            &scope,
            &lab(&lb, "devctl.service").unwrap_or_else(|| n.clone()),
            lab(&lb, "devctl.repo"),
        );
        r.domain = dom;
        r.age_s = _age(std::slice::from_ref(c));
        r.ports = label_ports(&lb);
        r.detail = json!({"used_by": users, "image": gv(&c["Config"], "Image"),
                          "label_desc": opt_v(gs(&lb, "devctl.desc")),
                          "persistent": persistent});
        if !users.is_empty() {
            r.reason = format!("used by {} worktree(s)", users.len());
        } else if persistent {
            r.reason = "persistent".into();
        } else {
            r.status = "idle".into();
            r.reason = "no worktree uses it".into();
        }
        let ck = if scope == "project" { format!("p:{}", lab(&lb, "devctl.repo").unwrap_or_default()) } else { "g".into() };
        let defined = defined_cache
            .entry(ck)
            .or_insert_with(|| {
                let t = if scope == "project" {
                    read_toml(&project_file(&lab(&lb, "devctl.repo").unwrap_or_default()))
                } else {
                    read_toml(&GLOBAL_FILE)
                };
                match t.get("services") {
                    Some(v @ Value::Object(_)) => v.clone(),
                    _ => obj(),
                }
            })
            .clone();
        let svc = lab(&lb, "devctl.service");
        if !svc.map(|s| defined.get(&s).is_some()).unwrap_or(false) {
            r.status = "orphan".into();
            r.reason = "no longer in the config".into();
        }
        res.push(r);
    }
    for (proj, cs) in &compose {
        let lb = labels_of(&cs[0]);
        let folder = lab(&lb, "com.docker.compose.project.working_dir");
        let exists = folder.as_ref().filter(|f| !f.is_empty()).map(|f| Path::new(f).is_dir());
        let (pr, wtn) = project_from_path(folder.as_deref(), &roots);
        let mut r = Resource::new(&format!("compose:{proj}"), "compose", proj, pr);
        r.worktree = wtn;
        r.folder = folder;
        r.folder_exists = exists;
        r.ports = _ports(cs);
        r.age_s = _age(cs);
        r.reason = "docker compose, not managed by devctl".into();
        r.detail = json!({"containers": cs.iter().map(cname).collect::<Vec<_>>()});
        if exists == Some(false) {
            r.status = "orphan".into();
            r.reason = "compose folder deleted".into();
        }
        res.push(r);
    }
    let creators = load_creators();
    let home = ps(&HOME);
    for c in &singles {
        let n = cname(c);
        let mut r = Resource::new(&format!("container:{n}"), "container", &n, None);
        r.ports = _ports(std::slice::from_ref(c));
        r.age_s = _age(std::slice::from_ref(c));
        r.status = "unknown".into();
        r.reason = "standalone container, no owner recorded".into();
        r.detail = json!({"image": gv(&c["Config"], "Image"),
                          "label_desc": gv(&labels_of(c), "devctl.desc")});
        let cr = gv(&creators, &n);
        if truthy(&cr) && gv(&cr, "created") == gv(c, "Created") {
            // recorded by the daemon when it was created: the docker command and what launched it
            r.project = opt_str(&cr, "project");
            r.worktree = opt_str(&cr, "worktree");
            r.folder = opt_str(&cr, "folder");
            set(&mut r.detail, "creator", cr.clone());
            if r.project.as_deref().is_some_and(|p| !p.is_empty()) {
                r.status = "active".into();
                let l = gv(&cr, "launcher");
                let what = if truthy(&l) { vstr(&l) } else { vstr(&gv(&cr, "command")) };
                r.reason = take(&format!("created by `{what}`"), 160);
            }
        }
        if !r.project.as_deref().is_some_and(|p| !p.is_empty()) {
            // bind mounts into a project folder say whose it is
            for m in garr(c, "Mounts") {
                if m.get("Type").and_then(|x| x.as_str()) == Some("bind") {
                    let src = opt_str(&m, "Source");
                    let (pr, wtn) = project_from_path(src.as_deref(), &roots);
                    if pr.as_deref().is_some_and(|p| !p.is_empty()) {
                        let src = src.unwrap_or_default();
                        r.project = pr;
                        r.worktree = wtn;
                        r.folder = Some(src.clone());
                        r.status = "active".into();
                        r.reason = format!("mounts {}", src.replace(&home, "~"));
                        break;
                    }
                }
            }
        }
        res.push(r);
    }
    res
}

// ==================================================================== host
pub static DEV_RUNTIMES: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(concat!(
        r"(?i)^(node|nodejs|deno|bun|npm|npx|pnpm|yarn|python[0-9.]*|uv|uvicorn|gunicorn|hypercorn|",
        r"flask|django-admin|celery|poetry|pytest|ruby|rails|puma|bundle|java|gradle|mvn|kotlin|",
        r"go|air|dlv|cargo|php|php-fpm|dotnet|beam\.smp|elixir|mix|erl|vite|next|nodemon|tsx|",
        r"ts-node|esbuild|webpack|streamlit|jupyter|jupyter-lab|make|sam|serverless|cdk|terraform|",
        r"localstack|redis-server|postgres|mysqld|mongod|caddy|nginx|ngrok|cloudflared)$"
    ))
    .unwrap()
});

/// editor / agent helpers that live in project folders but are not "running the project"
pub const TOOL_PATTERNS: &[&str] = &[
    r"language-?server", r"tsserver", r"typingsInstaller", r"pyright", r"pylance", r"gopls",
    r"rust-analyzer", r"eslint(Server|_d)", r"prettierd", r"jdtls", r"sourcekit-lsp",
    r"Code Helper", r"Cursor Helper", r"\.vscode", r"\.cursor", r"copilot", r"/\.claude/", r"/\.codex/", r"/\.kiro/", r"/\.gemini/",
    r"mcp[-_]?server", r"\bmcp\b", r"[/@]mcp[\w.-]*/", r"[/@][\w.-]+-mcp[/@ ]", r"claude-agent", r"git(-| )(credential|fsmonitor)",
];

static TOOL_RX: LazyLock<Vec<fancy_regex::Regex>> =
    LazyLock::new(|| TOOL_PATTERNS.iter().filter_map(|p| ci_regex(p).ok()).collect());

/// `ps -Aww [extra] -o fields`: pid -> the other fields (the last one keeps its spaces)
pub fn _ps_table(fields: &str, extra: &[&str]) -> HashMap<i64, Vec<String>> {
    _ps_table_ordered(fields, extra).into_iter().collect()
}

/// _ps_table, in ps's order (Python dicts keep it)
fn _ps_table_ordered(fields: &str, extra: &[&str]) -> Vec<(i64, Vec<String>)> {
    let mut cmd: Vec<&str> = vec!["ps", "-Aww"];
    cmd.extend_from_slice(extra);
    cmd.extend_from_slice(&["-o", fields]);
    let n = fields.matches(',').count();
    let mut res: Vec<(i64, Vec<String>)> = Vec::new();
    let mut idx: HashMap<i64, usize> = HashMap::new();
    for line in out(&cmd).lines() {
        let parts = py_split(line, n);
        if let Some(first) = parts.first() {
            if isdigit(first) {
                if let Ok(pid) = first.parse::<i64>() {
                    let v = parts[1..].to_vec();
                    if let Some(&i) = idx.get(&pid) {
                        res[i].1 = v;
                    } else {
                        idx.insert(pid, res.len());
                        res.push((pid, v));
                    }
                }
            }
        }
    }
    res
}

pub fn _listeners() -> HashMap<i64, HashSet<String>> {
    let mut listen: HashMap<i64, HashSet<String>> = HashMap::new();
    let mut cur: i64 = 0;
    for line in out(&["lsof", "-nP", "-iTCP", "-sTCP:LISTEN", "-Fpn"]).lines() {
        if let Some(p) = line.strip_prefix('p') {
            cur = p.parse().unwrap_or(0);
        } else if let Some(n) = line.strip_prefix('n') {
            if cur != 0 {
                listen.entry(cur).or_default().insert(n.rsplit(':').next().unwrap_or("").to_string());
            }
        }
    }
    listen
}

fn sorted_ports(s: Option<&HashSet<String>>) -> Vec<String> {
    let mut v: Vec<String> = s.map(|x| x.iter().cloned().collect()).unwrap_or_default();
    v.sort();
    v.sort_by_key(|p| p.parse::<i64>().unwrap_or(0));
    v
}

pub fn _cwds(pids: &[i64]) -> HashMap<i64, String> {
    let mut cwd = HashMap::new();
    if pids.is_empty() {
        return cwd;
    }
    let list = pids.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(",");
    let mut cur: i64 = 0;
    for line in out(&["lsof", "-a", "-d", "cwd", "-Fpn", "-p", &list]).lines() {
        if let Some(p) = line.strip_prefix('p') {
            cur = p.parse().unwrap_or(0);
        } else if let Some(n) = line.strip_prefix('n') {
            if cur != 0 {
                cwd.insert(cur, n.to_string());
            }
        }
    }
    cwd
}

static RX_PKG: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^(npm|pnpm|yarn|bun)$").unwrap());
static RX_PY: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^python[0-9.]*$").unwrap());
static RX_SRV: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^(uvicorn|gunicorn|hypercorn|flask|celery|streamlit)$").unwrap());

/// the file/module/script a runtime was started with, best effort.
pub fn entry_point(args: &[String], cwd: Option<&str>) -> Option<String> {
    if args.is_empty() {
        return None;
    }
    let exe = pname(&args[0]);
    let rest = &args[1..];
    let nodash = || rest.iter().filter(|x| !x.starts_with('-')).take(2).cloned().collect::<Vec<_>>();
    if RX_PKG.is_match(&exe) && !rest.is_empty() {
        let r = nodash();
        return if r.is_empty() { None } else { Some(format!("script {}", r.join(" "))) };
    }
    if RX_PY.is_match(&exe) && rest.iter().any(|x| x == "-m") {
        let i = rest.iter().position(|x| x == "-m").unwrap();
        return if i + 1 < rest.len() {
            Some(format!("module {}", rest[i + 1..(i + 3).min(rest.len())].join(" ")))
        } else {
            None
        };
    }
    if RX_SRV.is_match(&exe) {
        let r = nodash();
        return Some(if r.is_empty() { exe } else { format!("{exe} {}", r.join(" ")) });
    }
    for x in rest {
        if x.starts_with('-') {
            continue;
        }
        let cand = if x.starts_with('/') {
            Some(py_path(x))
        } else {
            cwd.filter(|c| !c.is_empty()).map(|c| py_path(&format!("{c}/{x}")))
        };
        if let Some(c) = cand {
            if Path::new(&c).is_file() {
                return Some(c);
            }
        }
    }
    None
}

/// coding agents with their env-marker regexes compiled once (agent_from_env reads the config
/// and compiles its regexes on every call; scan_host calls it for every candidate process)
struct AgentMatcher {
    ags: Vec<(String, Option<regex::Regex>, Option<regex::Regex>)>,
    name_rx: regex::Regex,
}

fn key_rx(key: &str) -> Option<regex::Regex> {
    regex::Regex::new(&format!(r"(?:^|\s){}=(\S+)", regex::escape(key))).ok()
}

impl AgentMatcher {
    fn new() -> Self {
        let mut ags = agents();
        ags.sort_by_key(|x| gstr(x, "name") != "agent");
        let ags = ags
            .iter()
            .map(|a| (gstr(a, "name"), gs(a, "pid_env").and_then(|k| key_rx(&k)), gs(a, "session_env").and_then(|k| key_rx(&k))))
            .collect();
        AgentMatcher { ags, name_rx: key_rx("DEVCTL_AGENT_NAME").unwrap() }
    }

    /// agent_from_env(envtxt) for a process's `ps -E` text
    fn from_env(&self, envtxt: &str) -> (Option<String>, Option<i64>, Option<String>) {
        for (name, prx, srx) in &self.ags {
            let mut pid = None;
            let mut sid = None;
            if let Some(r) = prx {
                if let Some(c) = r.captures(envtxt) {
                    let v = &c[1];
                    if isdigit(v) {
                        pid = v.parse().ok();
                    }
                }
            }
            if let Some(r) = srx {
                if let Some(c) = r.captures(envtxt) {
                    sid = Some(c[1].to_string());
                }
            }
            if pid.is_some() || sid.is_some() {
                let mut name = name.clone();
                if name == "agent" {
                    name = self.name_rx.captures(envtxt).map(|c| c[1].to_string()).unwrap_or_else(|| "agent".into());
                }
                return (Some(name), pid, sid);
            }
        }
        (None, None, None)
    }
}

static RX_DEVCTL: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(^|[ /])devctl( |$)").unwrap());

/// a host process candidate (Python: a dict built by scan_host)
#[derive(Clone, Debug, Default)]
struct HostProc {
    pid: i64,
    ppid: i64,
    pgid: i64,
    age: i64,
    tty: Option<String>,
    cpu_pct: f64,
    mem_bytes: i64,
    args: String,
    exe: String,
    agent_pid: Option<i64>,
    agent: Option<String>,
    session: Option<String>,
    runtime: bool,
    ports: Vec<String>,
    cwd: Option<String>,
    tool: bool,
    in_src: bool,
    agent_child: Option<bool>,
    session_alive: Option<bool>,
    project: Option<String>,
    worktree: Option<String>,
    entry: Option<String>,
    folder: Option<String>,
    children: Vec<i64>,
    root: bool,
    launchers: Vec<String>,
}

impl HostProc {
    fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("pid".into(), json!(self.pid));
        m.insert("ppid".into(), json!(self.ppid));
        m.insert("pgid".into(), json!(self.pgid));
        m.insert("age".into(), json!(self.age));
        m.insert("tty".into(), opt_v(self.tty.clone()));
        m.insert("cpu_pct".into(), json!(self.cpu_pct));
        m.insert("mem_bytes".into(), json!(self.mem_bytes));
        m.insert("args".into(), strv(&self.args));
        m.insert("exe".into(), strv(&self.exe));
        m.insert("agent_pid".into(), json!(self.agent_pid));
        m.insert("agent".into(), opt_v(self.agent.clone()));
        m.insert("session".into(), opt_v(self.session.clone()));
        m.insert("runtime".into(), json!(self.runtime));
        m.insert("ports".into(), json!(self.ports));
        m.insert("cwd".into(), opt_v(self.cwd.clone()));
        m.insert("tool".into(), json!(self.tool));
        m.insert("in_src".into(), json!(self.in_src));
        if let Some(ac) = self.agent_child {
            m.insert("agent_child".into(), json!(ac));
        }
        m.insert("session_alive".into(), json!(self.session_alive));
        m.insert("project".into(), opt_v(self.project.clone()));
        m.insert("worktree".into(), opt_v(self.worktree.clone()));
        m.insert("entry".into(), opt_v(self.entry.clone()));
        m.insert("folder".into(), opt_v(self.folder.clone()));
        m.insert("children".into(), json!(self.children));
        m.insert("root".into(), json!(self.root));
        m.insert("launchers".into(), json!(self.launchers));
        Value::Object(m)
    }
}

/// host (non-container) processes that look like they belong to a project.
pub fn scan_host(cfg: &Value) -> Vec<Value> {
    _scan_host(cfg).iter().map(HostProc::to_value).collect()
}

fn _scan_host(cfg: &Value) -> Vec<HostProc> {
    let me = getpid();
    let myppid = getppid();
    // independent snapshots: take them all at once
    let (envs, info_v, comms, listen, alive_map, seen_raw, matcher) = std::thread::scope(|s| {
        let h_envs = s.spawn(|| _ps_table("pid=,command=", &["-E"])); // command + environment (agent markers)
        let h_info = s.spawn(|| _ps_table_ordered("pid=,ppid=,pgid=,etime=,tty=,%cpu=,rss=,args=", &[]));
        let h_comms = s.spawn(|| _ps_table("pid=,comm=", &[]));
        let h_listen = s.spawn(_listeners);
        let h_alive = s.spawn(agent_pids);
        let h_seen = s.spawn(|| std::fs::read_to_string(&*AGENT_SEEN).ok());
        let h_match = s.spawn(AgentMatcher::new);
        (
            h_envs.join().unwrap_or_default(),
            h_info.join().unwrap_or_default(),
            h_comms.join().unwrap_or_default(),
            h_listen.join().unwrap_or_default(),
            h_alive.join().unwrap_or_default(),
            h_seen.join().unwrap_or_default(),
            h_match.join().unwrap(),
        )
    });
    let info: HashMap<i64, Vec<String>> = info_v.iter().cloned().collect();
    let alive: HashSet<i64> = alive_map.keys().cloned().collect();
    let mut seen: Map<String, Value> = match seen_raw.and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    };
    let roots = list_str(&cfg["src_roots"]);
    let roots_sl: Vec<String> = roots.iter().map(|r| format!("{r}/")).collect();
    let mut tools: Vec<fancy_regex::Regex> = TOOL_RX.clone();
    tools.extend(list_str(&gv(cfg, "tool_commands")).iter().filter_map(|x| ci_regex(x).ok()));
    let ign: Vec<fancy_regex::Regex> = list_str(&cfg["ignore_commands"]).iter().filter_map(|x| ci_regex(x).ok()).collect();
    let mut cand: Vec<HostProc> = Vec::new();
    for (pid, f) in &info_v {
        let pid = *pid;
        if pid == me || pid == myppid || alive.contains(&pid) || f.len() < 7 {
            continue;
        }
        let (ppid, pgid, et, tty, cpu, rss, args) = (&f[0], &f[1], &f[2], &f[3], &f[4], &f[5], &f[6]);
        let ppid: i64 = ppid.parse().unwrap_or(0);
        if ppid == me {
            continue; // devctl's own helpers (docker stats, lsof…)
        }
        let argv0_full = args.split_whitespace().next().unwrap_or("");
        if RX_DEVCTL.is_match(args) && (argv0_full.contains("python") || pname(argv0_full) == "devctl") {
            continue; // devctl itself (the dashboard, hooks, other devctl commands)
        }
        if ign.iter().any(|x| rsearch(x, args)) {
            continue;
        }
        let comm = comms.get(&pid).and_then(|v| v.first().cloned()).unwrap_or_default();
        if comm.contains("OrbStack") || ["/System/", "/usr/libexec/", "/usr/sbin/"].iter().any(|p| comm.starts_with(p)) {
            continue;
        }
        let envtxt = envs.get(&pid).and_then(|v| v.first().cloned()).unwrap_or_default();
        let (ag_name, ag_pid, ag_sid) = matcher.from_env(&envtxt);
        let ag_pid = ag_pid.filter(|p| *p != 0);
        let base = pname(&comm);
        let argv0 = if args.is_empty() { String::new() } else { pname(argv0_full) };
        let runtime = DEV_RUNTIMES.is_match(&base) || DEV_RUNTIMES.is_match(&argv0);
        let mentions_src = roots_sl.iter().any(|r| args.contains(r.as_str()));
        if !(listen.contains_key(&pid) || ag_pid.is_some() || ag_sid.is_some() || runtime || mentions_src) {
            continue;
        }
        cand.push(HostProc {
            pid,
            ppid,
            pgid: pgid.parse().unwrap_or(0),
            age: etime_to_s(et),
            tty: if tty == "??" || tty == "-" { None } else { Some(tty.clone()) },
            cpu_pct: cpu.parse().unwrap_or(0.0),
            mem_bytes: rss.parse::<i64>().unwrap_or(0) * 1024,
            args: args.clone(),
            exe: comm,
            agent_pid: ag_pid,
            agent: ag_name,
            session: ag_sid,
            runtime,
            ports: sorted_ports(listen.get(&pid)),
            ..Default::default()
        });
    }
    let cwd = _cwds(&cand.iter().map(|c| c.pid).collect::<Vec<_>>());
    let mut res: Vec<HostProc> = Vec::new();
    for mut c in cand {
        c.cwd = cwd.get(&c.pid).cloned();
        let text = format!("{} {}", c.exe, c.args);
        if ign.iter().any(|i| rsearch(i, &text)) {
            continue;
        }
        let in_src = c.cwd.as_deref().is_some_and(|w| !w.is_empty() && roots_sl.iter().any(|r| w.starts_with(r.as_str())))
            || roots_sl.iter().any(|r| c.args.contains(r.as_str()));
        c.tool = tools.iter().any(|t| rsearch(t, &text)) || c.exe.contains(".app/Contents/");
        c.in_src = in_src;
        // keep: project processes, anything an agent started, dev runtimes listening anywhere
        if !(in_src || c.agent_pid.is_some() || c.session.is_some() || (c.runtime && !c.ports.is_empty())) {
            continue;
        }
        if c.tool && c.ports.is_empty() {
            continue;
        }
        let skey = format!("{}:{}", c.pid, proc_key(&c.args, c.cwd.as_deref()));
        if c.agent_pid.is_none() {
            // agents without env markers (and an agent's own helpers, MCP servers…):
            // look for a running agent among the ancestors, and remember it for when it exits
            let (mut q, mut hops) = (c.ppid, 0);
            while q > 1 && hops < 8 {
                if alive.contains(&q) {
                    c.agent_pid = Some(q);
                    c.agent = alive_map.get(&q).cloned();
                    c.agent_child = Some(q == c.ppid && !in_src);
                    seen.insert(skey.clone(), json!({"agent": alive_map[&q], "agent_pid": q}));
                    break;
                }
                q = info.get(&q).and_then(|f| f.first()).map(|x| x.parse().unwrap_or(0)).unwrap_or(1);
                hops += 1;
            }
            if c.agent_pid.is_none() {
                if let Some(sv) = seen.get(&skey) {
                    c.agent_pid = gi(sv, "agent_pid").filter(|p| *p != 0);
                    c.agent = opt_str(sv, "agent");
                }
            }
        }
        c.session_alive = c.agent_pid.map(|p| alive.contains(&p));
        if c.agent_child == Some(true) && c.ports.is_empty() {
            continue; // the agent's own MCP servers / helpers
        }
        if c.session_alive == Some(true) && c.ports.is_empty() && !in_src {
            continue; // the session's own shells / helpers
        }
        let path_hint = match &c.cwd {
            Some(w) if !w.is_empty() && in_src => Some(w.clone()),
            _ => c
                .args
                .split_whitespace()
                .find(|x| roots_sl.iter().any(|r| x.starts_with(r.as_str())))
                .map(String::from)
                .or_else(|| c.cwd.clone()),
        };
        let (pr, wt) = project_from_path(path_hint.as_deref(), &roots);
        c.project = pr;
        c.worktree = wt;
        c.entry = entry_point(&wsplit(&c.args), c.cwd.as_deref());
        c.folder = path_hint;
        res.push(c);
    }
    let seen: Map<String, Value> = seen
        .into_iter()
        .filter(|(k, _)| {
            // k.split(":")[0] + ":" in {f"{pid}:" for pid in info}
            let first = k.split(':').next().unwrap_or("");
            first.parse::<i64>().is_ok_and(|p| p.to_string() == first && info.contains_key(&p))
        })
        .collect();
    if let Some(p) = AGENT_SEEN.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let _ = std::fs::write(&*AGENT_SEEN, dumps(&Value::Object(seen)));
    let pids: HashSet<i64> = res.iter().map(|c| c.pid).collect();
    let mut kids: HashMap<i64, Vec<i64>> = HashMap::new();
    for x in &res {
        kids.entry(x.ppid).or_default().push(x.pid);
    }
    for c in res.iter_mut() {
        c.children = kids.get(&c.pid).cloned().unwrap_or_default();
        c.root = !pids.contains(&c.ppid);
        // what launched it (make run-cli, npm run dev, a CLI…): lets config rules match the launcher
        let mut anc = Vec::new();
        let mut pp = c.ppid;
        while pp > 1 && anc.len() < 8 {
            let Some(f) = info.get(&pp) else { break };
            if f.len() < 7 {
                break;
            }
            anc.push(f[6].clone());
            pp = f[0].parse().unwrap_or(0);
        }
        c.launchers = anc;
    }
    res
}

pub fn collect_processes(cfg: &Value) -> Vec<Resource> {
    let mut res = Vec::new();
    let procs = _scan_host(cfg);
    let by_pid: HashMap<i64, &HostProc> = procs.iter().map(|c| (c.pid, c)).collect();
    for c in &procs {
        // report the top of each process tree; children are folded into it
        if !c.root && c.ports.is_empty() {
            continue;
        }
        let mut tree = vec![c.pid];
        let mut stack = c.children.clone();
        while let Some(k) = stack.pop() {
            if let Some(x) = by_pid.get(&k) {
                if x.ports.is_empty() {
                    tree.push(k);
                    stack.extend(x.children.iter().cloned());
                }
            }
        }
        let exists = c.folder.as_ref().filter(|f| !f.is_empty()).map(|f| Path::new(f).exists());
        let mut r = Resource::new(&format!("pid:{}", c.pid), "process", &pname(&c.exe), c.project.clone());
        r.worktree = c.worktree.clone();
        r.folder = c.folder.clone();
        r.folder_exists = exists;
        r.ports = c.ports.clone();
        r.age_s = Some(c.age);
        r.session = c.session.clone();
        r.session_alive = c.session_alive;
        let mem: i64 = tree.iter().map(|p| by_pid[p].mem_bytes).sum();
        let cpu: f64 = tree.iter().map(|p| by_pid[p].cpu_pct).sum();
        r.detail = json!({
            "command": c.args, "exe": c.exe, "cwd": c.cwd,
            "entry": c.entry, "ppid": c.ppid, "pgid": c.pgid,
            "tty": c.tty, "agent_pid": c.agent_pid, "agent": c.agent,
            "tree": tree,
            "mem_bytes": mem,
            "cpu_pct": round1(cpu),
            "tool": c.tool, "note_key": proc_key(&c.args, c.cwd.as_deref()),
            "launchers": c.launchers,
        });
        let agent = c.agent.clone().filter(|a| !a.is_empty()).unwrap_or_else(|| "agent".into());
        let tty = c.tty.clone().filter(|t| !t.is_empty());
        if c.agent_pid.is_some() && c.session_alive != Some(true) {
            r.status = "orphan".into();
            r.reason = format!("started by a {agent} session that has ended");
        } else if exists == Some(false) {
            r.status = "orphan".into();
            r.reason = "its project folder was deleted".into();
        } else if c.ppid == 1 && tty.is_none() && c.in_src && c.agent_pid.is_none() {
            r.status = "orphan".into();
            r.reason = "detached: the terminal/tool that started it is gone".into();
        } else if c.session_alive == Some(true) {
            r.reason = format!("started by a running {agent} session");
        } else if let Some(t) = &tty {
            r.reason = format!("running in terminal {t}");
        } else if !c.in_src {
            r.status = "unknown".into();
            r.reason = "dev runtime listening outside your source folders".into();
        } else {
            r.status = "unknown".into();
            r.reason = "no terminal or session owns it".into();
        }
        res.push(r);
    }
    res
}

// ============================================================ trace / kill
/// '1234' | 'pid:1234' -> ('pid','1234'); ':3000' | 'port:3000' -> ('port','3000').
pub fn resolve_target(t: &str) -> (String, String) {
    let t = t.trim();
    if t.starts_with(':') || t.starts_with("port:") {
        return ("port".into(), t.rsplit(':').next().unwrap_or("").to_string());
    }
    if let Some(r) = t.strip_prefix("pid:") {
        return ("pid".into(), r.to_string());
    }
    if isdigit(t) {
        return ("pid".into(), t.to_string());
    }
    die(&format!("unknown target {}: use a PID, pid:N, :PORT or port:N", py_repr(t)))
}

fn int_or_die(s: &str) -> i64 {
    s.trim().parse().unwrap_or_else(|_| die(&format!("invalid literal for int() with base 10: {}", py_repr(s))))
}

pub fn port_owner(port: &str) -> Value {
    let pids: Vec<i64> = wsplit(&out(&["lsof", "-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN", "-t"]))
        .iter()
        .filter_map(|x| x.parse().ok())
        .collect();
    if pids.is_empty() {
        return json!({"port": port, "listening": false});
    }
    let comm = out(&["ps", "-o", "comm=", "-p", &pids[0].to_string()]).trim().to_string();
    let mut res = json!({"port": port, "listening": true, "pids": pids});
    if comm.contains("OrbStack") || pname(&comm).to_lowercase().contains("docker") {
        let line = out(&[
            "docker", "ps", "--filter", &format!("publish={port}"), "--format",
            "{{.Names}}\t{{.Image}}\t{{.Label \"com.docker.compose.project\"}}\t{{.Label \"com.docker.compose.project.working_dir\"}}\t{{.Label \"devctl.kind\"}}",
        ])
        .trim()
        .to_string();
        if !line.is_empty() {
            let mut f: Vec<String> = line.split('\t').map(String::from).collect();
            f.resize(f.len().max(5), String::new());
            let (n, img, cp, wd, kind) = (&f[0], &f[1], &f[2], &f[3], &f[4]);
            let nz = |s: &String| if s.is_empty() { Value::Null } else { strv(s) };
            set(&mut res, "container", json!({
                "name": n, "image": img, "compose_project": nz(cp),
                "compose_dir": nz(wd), "devctl_kind": nz(kind),
                "stop_id": if !cp.is_empty() { format!("compose:{cp}") } else { format!("container:{n}") },
            }));
        }
    }
    res
}

pub fn process_tree(pid: i64) -> Vec<i64> {
    let mut kids: HashMap<i64, Vec<i64>> = HashMap::new();
    for line in out(&["ps", "-Ao", "pid=,ppid="]).lines() {
        let f: Vec<i64> = line.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        if f.len() == 2 {
            kids.entry(f[1]).or_default().push(f[0]);
        }
    }
    let mut tree = Vec::new();
    let mut stack = vec![pid];
    while let Some(p) = stack.pop() {
        tree.push(p);
        if let Some(k) = kids.get(&p) {
            stack.extend(k.iter().cloned());
        }
    }
    tree
}

pub fn trace_pid(pid: i64, cfg: &Value) -> Value {
    let ps_s = pid.to_string();
    let f = py_split(
        &out(&["ps", "-ww", "-o", "pid=,ppid=,pgid=,user=,etime=,tty=,%cpu=,rss=,args=", "-p", &ps_s]),
        8,
    );
    if f.is_empty() {
        die(&format!("no process {pid}"));
    }
    let mut f = f;
    f.resize(9, String::new());
    let (ppid, pgid, user, et, tty, cpu, rss, args) =
        (f[1].clone(), f[2].clone(), f[3].clone(), f[4].clone(), f[5].clone(), f[6].clone(), f[7].clone(), f[8].clone());
    let ppid_i: i64 = ppid.parse().unwrap_or(0);
    let roots = list_str(&cfg["src_roots"]);
    // independent lookups, all at once
    let (exe, cwd, envtxt, lsof_raw, listen, chain_p, tree, live) = std::thread::scope(|s| {
        let h_exe = s.spawn(|| out(&["ps", "-o", "comm=", "-p", &ps_s]).trim().to_string());
        let h_cwd = s.spawn(|| _cwds(&[pid]).get(&pid).cloned());
        let h_env = s.spawn(|| out(&["ps", "-ww", "-E", "-o", "command=", "-p", &ps_s]));
        let h_lsof = s.spawn(|| out(&["lsof", "-nP", "-p", &ps_s, "-Ftn"]));
        let h_listen = s.spawn(_listeners);
        let h_chain = s.spawn(|| {
            let mut chain: Vec<Value> = Vec::new();
            let mut p = ppid_i;
            while p > 1 && chain.len() < 12 {
                let x = py_split(out(&["ps", "-o", "ppid=,comm=", "-p", &p.to_string()]).trim(), 1);
                if x.is_empty() {
                    break;
                }
                chain.push(json!({"pid": p, "command": if x.len() > 1 { x[1].clone() } else { String::new() }}));
                p = x[0].parse().unwrap_or(0);
            }
            (chain, p)
        });
        let h_tree = s.spawn(|| process_tree(pid));
        let h_live = s.spawn(agent_pids);
        (
            h_exe.join().unwrap_or_default(),
            h_cwd.join().unwrap_or_default(),
            h_env.join().unwrap_or_default(),
            h_lsof.join().unwrap_or_default(),
            h_listen.join().unwrap_or_default(),
            h_chain.join().unwrap_or_default(),
            h_tree.join().unwrap_or_default(),
            h_live.join().unwrap_or_default(),
        )
    });
    let (ag_name, ag_pid, _sid) = agent_from_env(Some(&envtxt));
    let mut ag_name = ag_name;
    let mut files: Vec<String> = Vec::new();
    let mut conns = 0;
    let mut cur_t: Option<String> = None;
    let cwd_sl = cwd.as_ref().filter(|c| !c.is_empty()).map(|c| format!("{c}/"));
    for line in lsof_raw.lines() {
        if let Some(t) = line.strip_prefix('t') {
            cur_t = Some(t.to_string());
        } else if let Some(n) = line.strip_prefix('n') {
            match cur_t.as_deref() {
                Some("IPv4") | Some("IPv6") => {
                    if n.contains("->") {
                        conns += 1;
                    }
                }
                Some("REG")
                    if roots.iter().any(|r| n.starts_with(&format!("{r}/")))
                        || cwd_sl.as_ref().is_some_and(|c| n.starts_with(c.as_str())) =>
                {
                    files.push(n.to_string())
                }
                _ => {}
            }
        }
    }
    let ports = sorted_ports(listen.get(&pid));
    let (mut chain, p) = chain_p;
    chain.push(if p <= 1 { json!({"pid": 1, "command": "launchd"}) } else { json!({"pid": p, "command": "?"}) });
    let has_cwd = cwd.as_ref().is_some_and(|c| !c.is_empty());
    let (kids, branch, note) = std::thread::scope(|s| {
        let tree = &tree;
        let cwd_r = &cwd;
        let args_r = &args;
        let h_kids = s.spawn(move || {
            let mut kids = Vec::new();
            if tree.len() > 1 {
                let list = tree[1..].iter().map(|p| p.to_string()).collect::<Vec<_>>().join(",");
                for line in out(&["ps", "-o", "pid=,rss=,args=", "-p", &list]).lines() {
                    let a = py_split(line, 2);
                    if a.is_empty() {
                        continue;
                    }
                    kids.push(json!({"pid": a[0].parse::<i64>().unwrap_or(0),
                                     "mem_bytes": a.get(1).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0) * 1024,
                                     "args": if a.len() > 2 { take(&a[2], 200) } else { String::new() }}));
                }
            }
            kids
        });
        let h_branch = s.spawn(move || {
            if has_cwd {
                out(&["git", "-C", cwd_r.as_deref().unwrap(), "rev-parse", "--abbrev-ref", "HEAD"]).trim().to_string()
            } else {
                String::new()
            }
        });
        let h_note = s.spawn(move || _note_for_pid(pid, args_r.trim(), cwd_r.as_deref()));
        (h_kids.join().unwrap_or_default(), h_branch.join().unwrap_or_default(), h_note.join().unwrap_or(Value::Null))
    });
    let (project, wt) = project_from_path(cwd.as_deref(), &roots);
    let mut cp = ag_pid.filter(|p| *p != 0);
    if cp.is_none() {
        for p_ in &chain {
            let pp = gi(p_, "pid").unwrap_or(0);
            if let Some(n) = live.get(&pp) {
                cp = Some(pp);
                ag_name = Some(n.clone());
                break;
            }
        }
    }
    let started_by = if let Some(cp) = cp {
        json!({"agent": ag_name.filter(|n| !n.is_empty()).unwrap_or_else(|| "agent".into()),
               "agent_pid": cp, "agent_alive": live.contains_key(&cp)})
    } else if !["??", "-", ""].contains(&tty.as_str()) {
        json!({"terminal": tty})
    } else if ppid_i == 1 {
        json!({"detached": true})
    } else {
        json!({"parent": gv(&chain[0], "command")})
    };
    let mut files_u: Vec<String> = files.into_iter().collect::<BTreeSet<_>>().into_iter().collect();
    files_u.truncate(25);
    json!({
        "pid": pid, "user": user, "exe": exe, "command": args.trim(), "cwd": cwd,
        "entry": entry_point(&wsplit(&args), cwd.as_deref()), "project": project, "worktree": wt,
        "git_branch": if branch.is_empty() { Value::Null } else { strv(&branch) }, "ports": ports, "connections": conns,
        "age_s": if et.is_empty() { Value::Null } else { json!(etime_to_s(&et)) },
        "tty": if tty == "??" || tty == "-" { Value::Null } else { strv(&tty) },
        "cpu_pct": if cpu.is_empty() { 0.0 } else { cpu.parse::<f64>().unwrap_or(0.0) },
        "mem_bytes": if rss.is_empty() { 0 } else { rss.parse::<i64>().unwrap_or(0) } * 1024,
        "started_by": started_by,
        "parents": chain, "children": kids, "project_files_open": files_u,
        "pgid": if pgid.is_empty() { 0 } else { pgid.parse::<i64>().unwrap_or(0) },
        "note": note,
    })
}

pub fn _note_for_pid(pid: i64, args: &str, cwd: Option<&str>) -> Value {
    let notes = load_notes();
    for r in collect_processes(&settings()) {
        let in_tree = r.detail.get("tree").and_then(|t| t.as_array()).is_some_and(|t| t.iter().any(|x| x.as_i64() == Some(pid)));
        if in_tree {
            let n = gv(&notes, &gstr(&r.detail, "note_key"));
            if truthy(&n) {
                return n;
            }
        }
    }
    gv(&notes, &proc_key(args, cwd))
}

pub fn cmd_trace(a: &Args) {
    let cfg = settings();
    let (kind, v) = resolve_target(&a.s("target").unwrap_or_default());
    let pid: i64;
    if kind == "port" {
        let po = port_owner(&v);
        if !gb(&po, "listening") {
            die(&format!("nothing listens on port {v}"));
        }
        if let Some(c) = po.get("container") {
            let res = json!({"port": v, "container": c});
            if a.b("json") {
                say!("{}", dumps_pretty(&res));
            } else {
                say!("port {} -> container {} ({})", v, vstr(&c["name"]), vstr(&c["image"]));
                if truthy(&c["compose_project"]) {
                    say!("  compose project {}  from {}", vstr(&c["compose_project"]), vstr(&c["compose_dir"]));
                }
                say!("  stop it: devctl stop {}", vstr(&c["stop_id"]));
            }
            return;
        }
        pid = po["pids"][0].as_i64().unwrap_or(0);
    } else {
        pid = int_or_die(&v);
    }
    let t = trace_pid(pid, &cfg);
    if a.b("json") {
        say!("{}", dumps_pretty(&t));
        return;
    }
    say!(
        "pid {}  {}  ({}, up {}, {}, {}% CPU)",
        vstr(&t["pid"]),
        pname(&gstr(&t, "exe")),
        vstr(&t["user"]),
        human(gi(&t, "age_s")),
        hb(fnum(t.get("mem_bytes"))),
        pyf(fnum(t.get("cpu_pct")))
    );
    let note = gv(&t, "note");
    if truthy(&note) {
        let at = note.get("at").map(vstr).unwrap_or_default();
        say!("  note     “{}”  ({}, {})", vstr(&gv(&note, "text")), vstr(&gv(&note, "by")), take(&at, 16));
    }
    say!("  command  {}", take(&gstr(&t, "command"), 300));
    if truthy(&t["entry"]) {
        say!("  entry    {}", vstr(&t["entry"]));
    }
    let cwd = gs(&t, "cwd").unwrap_or_else(|| "?".into());
    let br = if truthy(&t["git_branch"]) { format!("   (branch {})", vstr(&t["git_branch"])) } else { String::new() };
    say!("  folder   {}{}", cwd, br);
    let owner = owner_of(&gs(&t, "project"), &gs(&t, "worktree"));
    say!("  owner    {}", if owner.is_empty() { "no project".to_string() } else { owner });
    let ports = glist(&t, "ports").join(", ");
    say!("  ports    {}   connections {}", if ports.is_empty() { "-".to_string() } else { ports }, vstr(&t["connections"]));
    let sb = &t["started_by"];
    let who = if sb.get("agent_pid").is_some() {
        format!(
            "{} session pid {} ({})",
            vstr(&sb["agent"]),
            vstr(&sb["agent_pid"]),
            if gb(sb, "agent_alive") { "running" } else { "ENDED" }
        )
    } else if sb.get("terminal").is_some() {
        format!("terminal {}", vstr(&sb["terminal"]))
    } else if gb(sb, "detached") {
        "nothing (detached, parent is launchd)".to_string()
    } else {
        vstr(&gv(sb, "parent"))
    };
    say!("  started  by {}", who);
    let parents: Vec<String> = garr(&t, "parents")
        .iter()
        .map(|p| format!("{}({})", gstr(p, "command").rsplit('/').next().unwrap_or(""), vstr(&p["pid"])))
        .collect();
    say!("  parents  {}", parents.join(" <- "));
    for k in garr(&t, "children").iter().take(10) {
        say!("  child    {:<7} {:>8}  {}", vstr(&k["pid"]), hb(fnum(k.get("mem_bytes"))), take(&gstr(k, "args"), 120));
    }
    for fpath in glist(&t, "project_files_open").iter().take(10) {
        say!("  file     {}", fpath);
    }
    say!(
        "  kill it: devctl kill {} --tree{}",
        vstr(&t["pid"]),
        if truthy(&note) { String::new() } else { format!("     describe it: devctl note {} \"what it is\"", vstr(&t["pid"])) }
    );
}

fn py_list_repr(v: &[i64]) -> String {
    format!("[{}]", v.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", "))
}

pub fn kill_pids(root: i64, tree: bool, force: bool, quiet: bool) -> bool {
    let mut protected: HashSet<i64> = agent_pids().keys().cloned().collect();
    protected.extend([1, getpid(), getppid()]);
    let pids: Vec<i64> = if tree { process_tree(root) } else { vec![root] };
    let pids: Vec<i64> = pids.into_iter().filter(|p| !protected.contains(p)).collect();
    if pids.is_empty() {
        say!("  refusing to kill {} (protected)", root);
        return false;
    }
    for &p in pids.iter().rev() {
        // children first
        let r = unsafe { libc::kill(p as libc::pid_t, libc::SIGTERM) };
        if r != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) {
            say!("  no permission to signal {}", p);
        }
    }
    let deadline = now_ts() + 5.0;
    let mut alive = pids.clone();
    while !alive.is_empty() && now_ts() < deadline {
        std::thread::sleep(Duration::from_millis(200));
        alive.retain(|&p| pid_alive(p));
    }
    if !alive.is_empty() && force {
        for &p in &alive {
            unsafe {
                libc::kill(p as libc::pid_t, libc::SIGKILL);
            }
        }
        std::thread::sleep(Duration::from_millis(300));
        alive.retain(|&p| pid_alive(p));
    }
    if !quiet {
        say!(
            "  {} {}{}{}",
            if alive.is_empty() { "killed" } else { "STILL RUNNING" },
            root,
            if pids.len() > 1 { format!(" (+{} children)", pids.len() - 1) } else { String::new() },
            if !alive.is_empty() && !force { format!(": {} ignore SIGTERM, add --force", py_list_repr(&alive)) } else { String::new() }
        );
    }
    alive.is_empty()
}

pub fn cmd_kill(a: &Args) {
    for t in a.list("targets") {
        let (kind, v) = resolve_target(&t);
        if kind == "port" {
            let po = port_owner(&v);
            if !gb(&po, "listening") {
                say!("  nothing listens on port {}", v);
                continue;
            }
            if let Some(c) = po.get("container") {
                say!("  port {} is container {}: devctl stop {}", v, vstr(&c["name"]), vstr(&c["stop_id"]));
                continue;
            }
            for pid in garr(&po, "pids") {
                kill_pids(pid.as_i64().unwrap_or(0), a.b("tree"), a.b("force"), false);
            }
        } else {
            kill_pids(int_or_die(&v), a.b("tree"), a.b("force"), false);
        }
    }
}

pub fn _fmt_rows(rows: &[Vec<String>], maxw: usize) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let ncol = rows[0].len();
    let w: Vec<usize> = (0..ncol)
        .map(|i| rows.iter().map(|x| x.get(i).map(|s| s.chars().count()).unwrap_or(0)).max().unwrap_or(0).min(maxw))
        .collect();
    rows.iter()
        .map(|row| {
            row.iter()
                .enumerate()
                .map(|(i, v)| {
                    let wi = w.get(i).cloned().unwrap_or(0);
                    let s: String = v.chars().take(wi).collect();
                    let n = s.chars().count();
                    s + &" ".repeat(wi.saturating_sub(n))
                })
                .collect::<Vec<_>>()
                .join("  ")
                .trim_end()
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn row<S: AsRef<str>>(xs: &[S]) -> Vec<String> {
    xs.iter().map(|x| x.as_ref().to_string()).collect()
}

pub const SORT_NAMES: [&str; 4] = ["mem", "cpu", "age", "project"];

/// SORTS[key]: sort resources in place (stable, like list.sort(key=SORTS[key]))
pub fn SORTS(rs: &mut [Resource], key: &str) {
    let mem = |r: &Resource| fnum(r.detail.get("mem_bytes"));
    let cpu = |r: &Resource| fnum(r.detail.get("cpu_pct"));
    match key {
        "mem" => rs.sort_by(|a, b| mem(b).partial_cmp(&mem(a)).unwrap_or(std::cmp::Ordering::Equal)),
        "cpu" => rs.sort_by(|a, b| cpu(b).partial_cmp(&cpu(a)).unwrap_or(std::cmp::Ordering::Equal)),
        "age" => rs.sort_by_key(|r| std::cmp::Reverse(r.age_s.unwrap_or(0))),
        "project" => rs.sort_by(|a, b| {
            let k = |r: &Resource| {
                (
                    r.project.clone().filter(|p| !p.is_empty()).unwrap_or_else(|| "~".into()),
                    r.worktree.clone().unwrap_or_default(),
                    -(r.age_s.unwrap_or(0)),
                )
            };
            k(a).cmp(&k(b))
        }),
        _ => {}
    }
}

pub fn cmd_ps(a: &Args) {
    let cfg = settings();
    let mut rs = crate::rules::apply_notes(collect_processes(&cfg));
    crate::rules::apply_rules(&mut rs);
    if !a.b("all") {
        rs.retain(|r| !r.ports.is_empty() || r.status != "active" || r.project.as_deref().is_some_and(|p| !p.is_empty()));
    }
    if let Some(p) = a.s("project").filter(|p| !p.is_empty()) {
        rs.retain(|r| r.project.as_deref() == Some(p.as_str()));
    }
    if a.b("orphans") {
        rs.retain(|r| r.status == "orphan");
    }
    SORTS(&mut rs, &a.s("sort").unwrap_or_else(|| "project".into()));
    if a.b("json") {
        say!("{}", dumps_pretty(&Value::Array(rs.iter().map(|r| r.asdict()).collect())));
        return;
    }
    if rs.is_empty() {
        say!("no project processes running on the host.");
        return;
    }
    let long = a.b("long");
    let home = ps(&HOME);
    let mut rows = vec![row(&["PID", "STATUS", "OWNER", "PORTS", "MEM", "CPU", "AGE", "WHAT", "NOTE / WHY"])];
    for r in &rs {
        let d = &r.detail;
        let command = d.get("command").map(vstr).unwrap_or_default();
        let what = if long {
            command
        } else {
            match d.get("entry") {
                Some(e) if truthy(e) => vstr(e),
                _ => command,
            }
        };
        let what = format!("{} {}", pname(&gstr(d, "exe")), what.replace(&home, "~"));
        let owner = owner_of(&r.project, &r.worktree);
        let ports = r.ports.join(",");
        rows.push(vec![
            r.id.chars().skip(4).collect(),
            r.status.clone(),
            if owner.is_empty() { "-".into() } else { owner },
            if ports.is_empty() { "-".into() } else { ports },
            hb(fnum(d.get("mem_bytes"))),
            format!("{}%", vstr(d.get("cpu_pct").unwrap_or(&json!(0)))),
            human(r.age_s),
            if long { what } else { take(&what, 60) },
            match &r.description {
                Some(x) if !x.is_empty() => format!("“{x}”"),
                _ => r.reason.clone(),
            },
        ]);
    }
    say!("{}", _fmt_rows(&rows, if long { 400 } else { 60 }));
    say!(
        "\ndetails: devctl trace <PID|:PORT>   describe: devctl note <PID> \"…\"   kill: devctl kill <PID|:PORT> --tree"
    );
}

// ============================================================ ps-style tools
pub fn _match(r: &Resource, rx: &fancy_regex::Regex) -> bool {
    let d = &r.detail;
    let ports = r.ports.join(",");
    let mut parts: Vec<String> = Vec::new();
    for x in [&Some(r.id.clone()), &Some(r.name.clone()), &r.project, &r.worktree, &r.domain, &r.description] {
        if let Some(s) = x {
            if !s.is_empty() {
                parts.push(s.clone());
            }
        }
    }
    for k in ["command", "exe", "entry", "image"] {
        if let Some(v) = d.get(k) {
            if truthy(v) {
                parts.push(vstr(v));
            }
        }
    }
    if !ports.is_empty() {
        parts.push(ports);
    }
    rsearch(rx, &parts.join(" "))
}

pub fn _select(a: &Args) -> Vec<Resource> {
    let rs = crate::rules::collect();
    let pat = a.s("pattern").unwrap_or_default();
    let rx = ci_regex(&pat).unwrap_or_else(|e| die(&format!("bad regex: {e}")));
    let mut rs: Vec<Resource> = rs.into_iter().filter(|r| _match(r, &rx)).collect();
    if let Some(p) = a.s("project").filter(|p| !p.is_empty()) {
        rs.retain(|r| r.project.as_deref() == Some(p.as_str()));
    }
    if let Some(k) = a.s("kind").filter(|k| !k.is_empty()) {
        rs.retain(|r| (r.kind == "process") == (k == "process"));
    }
    rs
}

pub fn cmd_pgrep(a: &Args) {
    let rs = _select(a);
    if a.b("json") {
        say!("{}", dumps_pretty(&Value::Array(rs.iter().map(|r| r.asdict()).collect())));
        return;
    }
    for r in &rs {
        if a.b("long") {
            let d = &r.detail;
            let owner = owner_of(&r.project, &r.worktree);
            let what = [d.get("command"), d.get("image")]
                .into_iter()
                .flatten()
                .find(|v| truthy(v))
                .map(vstr)
                .unwrap_or_else(|| r.name.clone());
            let desc = match &r.description {
                Some(x) if !x.is_empty() => format!("  “{x}”"),
                _ => String::new(),
            };
            say!(
                "{:<34} {:<8} {:<34} {}{}",
                r.id,
                r.status,
                if owner.is_empty() { "-".to_string() } else { owner },
                take(&what, 120),
                desc
            );
        } else {
            say!("{}", if r.kind == "process" { r.id.chars().skip(4).collect::<String>() } else { r.id.clone() });
        }
    }
    exit(if rs.is_empty() { 1 } else { 0 });
}

pub fn cmd_pkill(a: &Args) {
    let rs = _select(a);
    if rs.is_empty() {
        say!("no match.");
        exit(1);
    }
    if !a.b("yes") {
        say!("{}", crate::rules::table(&rs));
        say!(
            "\ndry run: {} match(es). Re-run with --yes to stop them{}.",
            rs.len(),
            if a.s("kind").as_deref() != Some("container") { " (SIGKILL after 5 s with --force)" } else { "" }
        );
        return;
    }
    for r in &rs {
        if r.kind == "process" {
            kill_pids(r.id.chars().skip(4).collect::<String>().parse().unwrap_or(0), true, a.b("force"), false);
        } else {
            crate::rules::stop_resource(r, false);
        }
    }
}

static RX_DPORT: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"([\d.:\[\]]+):(\d+)->(\d+)/tcp").unwrap());

pub fn cmd_ports(a: &Args) {
    let _cfg = settings();
    let all = a.b("all");
    // collect() and the listener/container snapshots are independent: take them together
    let (rs, raw, dps) = std::thread::scope(|s| {
        let h_raw = s.spawn(|| out(&["lsof", "-nP", "-iTCP", "-sTCP:LISTEN", "-Fpcn"]));
        let h_rs = s.spawn(crate::rules::collect);
        let rs = h_rs.join().unwrap_or_default();
        let raw = h_raw.join().unwrap_or_default();
        let dps = if docker_ok() { Some(out(&["docker", "ps", "--format", "{{.Names}}\t{{.Ports}}"])) } else { None };
        (rs, raw, dps)
    });
    let mut by_pid: HashMap<i64, usize> = HashMap::new();
    let mut by_container: HashMap<String, usize> = HashMap::new();
    for (i, r) in rs.iter().enumerate() {
        if r.kind == "process" {
            let tree: Vec<i64> = match r.detail.get("tree") {
                Some(Value::Array(t)) => t.iter().filter_map(|x| x.as_i64()).collect(),
                _ => vec![r.id.chars().skip(4).collect::<String>().parse().unwrap_or(0)],
            };
            for p in tree {
                by_pid.insert(p, i);
            }
        }
        for n in crate::report::resource_containers(r) {
            by_container.insert(n, i);
        }
    }
    let mut rows: Vec<Value> = Vec::new();
    let mut cur: i64 = 0;
    let mut names: HashMap<i64, String> = HashMap::new();
    let mut seen: HashSet<(i64, String)> = HashSet::new();
    let owner_v = |r: Option<&Resource>| -> Value {
        let o = r.map(|r| owner_of(&r.project, &r.worktree)).unwrap_or_default();
        if o.is_empty() { Value::Null } else { strv(o) }
    };
    for line in raw.lines() {
        if let Some(p) = line.strip_prefix('p') {
            cur = p.parse().unwrap_or(0);
        } else if let Some(c) = line.strip_prefix('c') {
            names.insert(cur, c.to_string());
        } else if let Some(addr) = line.strip_prefix('n') {
            if cur == 0 {
                continue;
            }
            let (bind, port) = match addr.rsplit_once(':') {
                Some((b, p)) => (b.to_string(), p.to_string()),
                None => (addr.to_string(), addr.to_string()),
            };
            let cmd = names.get(&cur).cloned().unwrap_or_else(|| "?".into());
            if cmd.contains("OrbStack") || seen.contains(&(cur, port.clone())) {
                continue;
            }
            seen.insert((cur, port.clone()));
            let r = by_pid.get(&cur).map(|&i| &rs[i]);
            if r.is_none() && !all {
                continue;
            }
            rows.push(json!({"port": port.parse::<i64>().unwrap_or(0), "bind": bind, "where": "mac",
                             "pid": cur, "command": cmd, "id": r.map(|r| r.id.clone()).unwrap_or_else(|| format!("pid:{cur}")),
                             "owner": owner_v(r),
                             "status": r.map(|r| r.status.clone()).unwrap_or_else(|| "system".into()),
                             "description": r.and_then(|r| r.description.clone())}));
        }
    }
    if let Some(dps) = dps {
        for line in dps.lines() {
            let (n, ports) = line.split_once('\t').unwrap_or((line, ""));
            for m in RX_DPORT.captures_iter(ports) {
                if m[1].starts_with("[::]") {
                    continue;
                }
                let r = by_container.get(n).map(|&i| &rs[i]);
                rows.push(json!({"port": m[2].parse::<i64>().unwrap_or(0), "bind": &m[1], "where": "container",
                                 "container_port": m[3].parse::<i64>().unwrap_or(0), "container": n,
                                 "id": r.map(|r| r.id.clone()).unwrap_or_else(|| format!("container:{n}")),
                                 "owner": owner_v(r),
                                 "status": r.map(|r| r.status.clone()).unwrap_or_else(|| "unknown".into()),
                                 "description": r.and_then(|r| r.description.clone())}));
            }
        }
    }
    rows.sort_by_key(|x| gi(x, "port").unwrap_or(0));
    if let Some(p) = a.i("port").filter(|p| *p != 0) {
        rows.retain(|x| gi(x, "port") == Some(p));
    }
    if a.b("json") {
        say!("{}", dumps_pretty(&Value::Array(rows)));
        return;
    }
    if rows.is_empty() {
        say!("no matching listeners.{}", if all { "" } else { " (--all includes apps and system services)" });
        return;
    }
    let mut t = vec![row(&["PORT", "WHERE", "STATUS", "OWNER", "WHO", "NOTE"])];
    for x in &rows {
        let who = if gstr(x, "where") == "container" {
            format!("{} (→{})", vstr(&x["container"]), vstr(&x["container_port"]))
        } else {
            format!("{} pid {}", vstr(&x["command"]), vstr(&x["pid"]))
        };
        t.push(vec![
            vstr(&x["port"]),
            gstr(x, "where"),
            gstr(x, "status"),
            gs(x, "owner").unwrap_or_else(|| "-".into()),
            who,
            gs(x, "description").unwrap_or_default(),
        ]);
    }
    say!("{}", _fmt_rows(&t, 50));
}

extern "C" fn _top_sigint(_: libc::c_int) {
    // Python: KeyboardInterrupt caught, the command returns quietly
    unsafe { libc::_exit(0) }
}

pub fn cmd_top(a: &Args) {
    let _cfg = settings();
    let sort = a.s("sort").unwrap_or_else(|| "cpu".into());
    let limit = a.i("limit").unwrap_or(25);
    let snap = || -> String {
        reset_docker();
        let (rs, stats) = std::thread::scope(|s| {
            let fs = if docker_ok() { Some(s.spawn(crate::report::docker_stats)) } else { None };
            let rs = crate::rules::collect();
            let stats = fs.map(|h| h.join().unwrap_or_else(|_| obj())).unwrap_or_else(obj);
            (rs, stats)
        });
        let mut rows: Vec<(Resource, f64, f64)> = Vec::new();
        for r in rs {
            let (mem, cpu) = if r.kind == "process" {
                (fnum(r.detail.get("mem_bytes")), fnum(r.detail.get("cpu_pct")))
            } else {
                let names = crate::report::resource_containers(&r);
                let mem: f64 = names.iter().map(|n| fnum(stats.get(n).and_then(|x| x.get("mem_bytes")))).sum();
                let cpu: f64 = names.iter().map(|n| fnum(stats.get(n).and_then(|x| x.get("cpu_pct")))).sum();
                (mem, round1(cpu))
            };
            rows.push((r, mem, cpu));
        }
        if sort == "cpu" {
            rows.sort_by(|x, y| y.2.partial_cmp(&x.2).unwrap_or(std::cmp::Ordering::Equal));
        } else {
            rows.sort_by(|x, y| y.1.partial_cmp(&x.1).unwrap_or(std::cmp::Ordering::Equal));
        }
        let end = if limit < 0 { (rows.len() as i64 + limit).max(0) as usize } else { (limit as usize).min(rows.len()) };
        let mut t = vec![row(&["CPU", "MEM", "KIND", "ID", "OWNER", "NOTE / WHAT"])];
        for (r, mem, cpu) in &rows[..end] {
            let what = match &r.description {
                Some(d) if !d.is_empty() => d.clone(),
                _ => [r.detail.get("entry"), r.detail.get("image")]
                    .into_iter()
                    .flatten()
                    .find(|v| truthy(v))
                    .map(vstr)
                    .unwrap_or_else(|| r.name.clone()),
            };
            let owner = owner_of(&r.project, &r.worktree);
            t.push(vec![
                format!("{}%", pyf(*cpu)),
                hb(*mem),
                r.kind.clone(),
                r.id.clone(),
                if owner.is_empty() { "-".into() } else { owner },
                take(&what, 60),
            ]);
        }
        let tm: f64 = rows.iter().map(|x| x.1).sum();
        let tc = round1(rows.iter().map(|x| x.2).sum());
        format!(
            "devctl top  {}  {} resources  {} RAM  {}% CPU  (sorted by {})\n\n{}",
            strftime("%H:%M:%S"),
            rows.len(),
            hb(tm),
            pyf(tc),
            sort,
            _fmt_rows(&t, 48)
        )
    };
    if a.b("once") {
        say!("{}", snap());
        return;
    }
    unsafe {
        libc::signal(libc::SIGINT, _top_sigint as *const () as libc::sighandler_t);
    }
    let n = a.i("n").unwrap_or(3);
    loop {
        let txt = snap();
        say_str(&format!("\x1b[2J\x1b[H{txt}\n\nCtrl-C quits\n"));
        let _ = std::io::stdout().flush();
        std::thread::sleep(Duration::from_secs_f64(n.max(0) as f64));
    }
}

pub fn cmd_tree(a: &Args) {
    let mut rows: HashMap<i64, (i64, i64, String, String)> = HashMap::new();
    let mut order: Vec<i64> = Vec::new();
    for line in out(&["ps", "-Aww", "-o", "pid=,ppid=,rss=,%cpu=,args="]).lines() {
        let f = py_split(line, 4);
        if f.len() == 5 {
            let (Ok(pid), Ok(pp), Ok(rss)) = (f[0].parse::<i64>(), f[1].parse::<i64>(), f[2].parse::<i64>()) else {
                continue;
            };
            if rows.insert(pid, (pp, rss * 1024, f[3].clone(), f[4].clone())).is_none() {
                order.push(pid);
            }
        }
    }
    let mut kids: HashMap<i64, Vec<i64>> = HashMap::new();
    for pid in &order {
        kids.entry(rows[pid].0).or_default().push(*pid);
    }
    let roots: Vec<i64>;
    let mut notes_for: HashMap<i64, Resource> = HashMap::new();
    if let Some(target) = a.s("target").filter(|t| !t.is_empty()) {
        let (kind, v) = resolve_target(&target);
        roots = if kind == "port" {
            garr(&port_owner(&v), "pids").iter().filter_map(|x| x.as_i64()).collect()
        } else {
            vec![int_or_die(&v)]
        };
    } else {
        let proj = a.s("project").filter(|p| !p.is_empty());
        let rs: Vec<Resource> = crate::rules::apply_notes(collect_processes(&settings()))
            .into_iter()
            .filter(|r| proj.is_none() || r.project == proj)
            .collect();
        roots = rs.iter().map(|r| r.id.chars().skip(4).collect::<String>().parse().unwrap_or(0)).collect();
        for r in rs {
            notes_for.insert(r.id.chars().skip(4).collect::<String>().parse().unwrap_or(0), r);
        }
    }
    if roots.is_empty() {
        say!("no project processes running on the host.");
        return;
    }
    let home = ps(&HOME);
    fn show(
        pid: i64,
        prefix: &str,
        last: bool,
        top: bool,
        rows: &HashMap<i64, (i64, i64, String, String)>,
        kids: &HashMap<i64, Vec<i64>>,
        notes_for: &HashMap<i64, Resource>,
        home: &str,
    ) {
        let Some((_pp, mem, cpu, args)) = rows.get(&pid) else { return };
        let args = args.replace(home, "~");
        let mut tag = String::new();
        if let Some(r) = notes_for.get(&pid) {
            let o = owner_of(&r.project, &r.worktree);
            tag = format!("  [{}]", if o.is_empty() { r.status.clone() } else { o });
            if let Some(d) = r.description.as_ref().filter(|d| !d.is_empty()) {
                tag += &format!(" “{d}”");
            }
        }
        let branch = if top { "" } else if last { "└─ " } else { "├─ " };
        say!("{}{}{} {} {}%  {}{}", prefix, branch, pid, crate::report::hbytes(*mem as f64), cpu, take(&args, 110), tag);
        let mut ch = kids.get(&pid).cloned().unwrap_or_default();
        ch.sort();
        let np = format!("{}{}", prefix, if top { "" } else if last { "   " } else { "│  " });
        for (i, k) in ch.iter().enumerate() {
            show(*k, &np, i == ch.len() - 1, false, rows, kids, notes_for, home);
        }
    }
    for (i, r) in roots.iter().enumerate() {
        show(*r, "", true, true, &rows, &kids, &notes_for, &home);
        if i < roots.len() - 1 {
            say!();
        }
    }
}

// =============================================================== notes cmds
/// -> (notes key, human label) for an ID, PID, :PORT or container name.
pub fn note_target(t: &str) -> (String, String) {
    let mut t = t.to_string();
    if t.starts_with(':') || t.starts_with("port:") {
        let po = port_owner(t.rsplit(':').next().unwrap_or(""));
        if !gb(&po, "listening") {
            die(&format!("nothing listens on {t}"));
        }
        if let Some(c) = po.get("container") {
            return (vstr(&c["stop_id"]), vstr(&c["name"]));
        }
        t = vstr(&po["pids"][0]);
    }
    if isdigit(&t) || t.starts_with("pid:") {
        let pid = int_or_die(t.rsplit(':').next().unwrap_or(""));
        for r in collect_processes(&settings()) {
            let in_tree =
                r.detail.get("tree").and_then(|x| x.as_array()).is_some_and(|x| x.iter().any(|p| p.as_i64() == Some(pid)));
            if in_tree {
                let what = match r.detail.get("entry") {
                    Some(e) if truthy(e) => vstr(e),
                    _ => vstr(&gv(&r.detail, "command")),
                };
                return (gstr(&r.detail, "note_key"), take(&format!("{}: {}", r.name, what), 120));
            }
        }
        let args = out(&["ps", "-ww", "-o", "args=", "-p", &pid.to_string()]).trim().to_string();
        if args.is_empty() {
            die(&format!("no process {pid}"));
        }
        let cwd = _cwds(&[pid]).get(&pid).cloned();
        return (proc_key(&args, cwd.as_deref()), take(&args, 120));
    }
    if ["pod:", "project:", "global:", "compose:", "container:"].iter().any(|p| t.starts_with(p)) {
        return (t.clone(), t);
    }
    if docker_ok() && inspect(&t).is_some_and(|v| truthy(&v)) {
        return (format!("container:{t}"), t);
    }
    die(&format!("unknown target {}: use an ID from `devctl ls`, a PID, :PORT or a container name", py_repr(&t)))
}

pub fn cmd_ignore(a: &Args) {
    let mut g = read_toml(&GLOBAL_FILE);
    let mut cur: Vec<Value> = match g.get("ignore_commands") {
        Some(Value::Array(x)) => x.clone(),
        _ => Vec::new(),
    };
    let pattern = a.s("pattern").unwrap_or_default();
    if pattern.is_empty() {
        if cur.is_empty() {
            say!("nothing ignored. Add: devctl ignore REGEX  (matched against the command line)");
        } else {
            say!("{}", cur.iter().map(vstr).collect::<Vec<_>>().join("\n"));
        }
        return;
    }
    if let Err(e) = fancy_regex::Regex::new(&pattern) {
        die(&format!("bad regex: {e}"));
    }
    let pv = strv(&pattern);
    if a.b("remove") {
        match cur.iter().position(|x| *x == pv) {
            None => die(&format!("{} is not ignored", py_repr(&pattern))),
            Some(i) => {
                cur.remove(i);
            }
        }
    } else if !cur.contains(&pv) {
        cur.push(pv);
    }
    set(&mut g, "ignore_commands", Value::Array(cur));
    if let Some(p) = GLOBAL_FILE.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    write_toml(&GLOBAL_FILE, &g);
    say!(
        "{}{}",
        if a.b("remove") { "no longer ignoring " } else { "ignoring host processes matching " },
        py_repr(&pattern)
    );
}

pub fn cmd_namespace(a: &Args) {
    let mut rs = crate::rules::collect();
    if let Some(p) = a.s("project").filter(|p| !p.is_empty()) {
        rs.retain(|r| r.project.as_deref() == Some(p.as_str()));
    }
    let mut groups: Vec<(String, Vec<Resource>)> = Vec::new();
    for r in rs {
        let k = r.project.clone().filter(|p| !p.is_empty()).unwrap_or_else(|| "(no project)".into());
        if let Some(g) = groups.iter_mut().find(|g| g.0 == k) {
            g.1.push(r);
        } else {
            groups.push((k, vec![r]));
        }
    }
    let net = |r: &Resource| -> Value {
        match r.detail.get("net") {
            Some(v @ Value::Object(_)) => v.clone(),
            _ => obj(),
        }
    };
    if a.b("json") {
        let mut sorted: Vec<&(String, Vec<Resource>)> = groups.iter().collect();
        sorted.sort_by(|x, y| x.0.cmp(&y.0));
        let mut outm = Map::new();
        for (k, v) in sorted {
            let items: Vec<Value> = v.iter().map(|r| r.asdict()).collect();
            let resources: Vec<Value> = v
                .iter()
                .map(|r| {
                    let mut m = Map::new();
                    m.insert("id".into(), strv(&r.id));
                    m.insert("worktree".into(), opt_v(r.worktree.clone()));
                    m.insert("status".into(), strv(&r.status));
                    if let Value::Object(n) = net(r) {
                        for (nk, nv) in n {
                            m.insert(nk, nv);
                        }
                    }
                    Value::Object(m)
                })
                .collect();
            outm.insert(k.clone(), json!({"summary": crate::report::ns_summary(&items), "resources": resources}));
        }
        say!("{}", dumps_pretty(&Value::Object(outm)));
        return;
    }
    if groups.is_empty() {
        say!("nothing running.");
        return;
    }
    let mut bad = 0;
    let mut names: Vec<String> = groups.iter().map(|g| g.0.clone()).collect();
    names.sort_by(|x, y| (x == "(no project)", x).cmp(&(y == "(no project)", y)));
    let order = ["outside", "namespaced", "host", "none"];
    for name in names {
        let v = &groups.iter().find(|g| g.0 == name).unwrap().1;
        let items: Vec<Value> = v.iter().map(|r| r.asdict()).collect();
        let sm = crate::report::ns_summary(&items);
        let cov = if !sm["coverage_pct"].is_null() {
            format!("{}% in namespace", vstr(&sm["coverage_pct"]))
        } else if truthy(&sm["host"]) {
            "on localhost as allowed".to_string()
        } else {
            "nothing reachable".to_string()
        };
        let pol = if name == "(no project)" {
            String::new()
        } else {
            let meta = crate::rules::project_meta(Some(&name));
            format!(" [domains {}, created by {}]", vstr(&meta["domains"]), vstr(&meta["origin"]))
        };
        say!(
            "{}{}  ({}: {} on a domain, {} only on localhost, {} on localhost as allowed, {} without ports)",
            name,
            pol,
            cov,
            vstr(&sm["namespaced"]),
            vstr(&sm["outside"]),
            vstr(&sm["host"]),
            vstr(&sm["none"])
        );
        let mut vs: Vec<&Resource> = v.iter().collect();
        vs.sort_by_key(|r| {
            let s = gstr(&net(r), "scope");
            order.iter().position(|x| *x == s).unwrap_or(order.len())
        });
        for r in vs {
            let n = net(r);
            match gstr(&n, "scope").as_str() {
                "namespaced" => say!("   ✓ {:<34} {}", r.id, gs(&n, "domain").unwrap_or_default()),
                "outside" => {
                    bad += 1;
                    say!(
                        "   ✗ {:<34} {}{}",
                        r.id,
                        vstr(&gv(&n, "summary")),
                        if truthy(&gv(&n, "expected")) { format!("  (expected *.{})", vstr(&n["expected"])) } else { String::new() }
                    );
                    say!("       fix: {}", vstr(&gv(&n, "fix")));
                }
                "host" => say!(
                    "   ~ {:<34} {}  ({})",
                    r.id,
                    vstr(&gv(&n, "summary")),
                    n.get("why").map(vstr).unwrap_or_else(|| "allowed".into())
                ),
                _ => {
                    if a.b("all") {
                        say!("   · {:<34} no ports", r.id);
                    }
                }
            }
        }
        say!();
    }
    if bad > 0 {
        say!("{} resource(s) outside their namespace.", bad);
    } else {
        say!("everything reachable is on an owner-named domain.");
    }
    exit(if bad > 0 && a.b("strict") { 1 } else { 0 });
}
