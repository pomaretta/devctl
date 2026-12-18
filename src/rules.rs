//! Project rules ([processes.*]), notes/assignments, collect + table, ls/reap/stop/watch,
//! domains, auto-registration, the daemon, review and the coding-agent hooks.
//! (Python lines 2450-3346)
#![allow(dead_code)]

use crate::core::*;
use crate::util::*;
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

// ============================================================ small Python helpers
/// re.escape (Python 3.7+)
fn py_re_escape(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        if "()[]{}?*+-|^$\\.&~# \t\n\r\u{b}\u{c}".contains(c) {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

fn py_repr_str(s: &str) -> String {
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

/// repr(value)
fn py_repr(v: &Value) -> String {
    match v {
        Value::String(s) => py_repr_str(s),
        Value::Array(a) => format!("[{}]", a.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(m) => format!(
            "{{{}}}",
            m.iter().map(|(k, x)| format!("{}: {}", py_repr_str(k), py_repr(x))).collect::<Vec<_>>().join(", ")
        ),
        other => vstr(other),
    }
}

/// str(value) as an f-string shows it
fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => py_repr(other),
    }
}

/// d.get(k, default) shown with str()
fn get_or(v: &Value, k: &str, default: &str) -> String {
    match v.get(k) {
        Some(x) => py_str(x),
        None => default.to_string(),
    }
}

/// s[:n] (code points)
fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn ljust(s: &str, w: usize) -> String {
    let n = s.chars().count();
    if n >= w { s.to_string() } else { format!("{}{}", s, " ".repeat(w - n)) }
}

/// Path(s).name
fn py_name(s: &str) -> String {
    let t = s.trim_end_matches('/');
    let last = t.rsplit('/').next().unwrap_or("");
    if last == "." { String::new() } else { last.to_string() }
}

/// Path(s).parts
fn py_parts(s: &str) -> Vec<String> {
    let mut parts = Vec::new();
    if s.starts_with('/') {
        parts.push("/".to_string());
    }
    for seg in s.split('/') {
        if !seg.is_empty() && seg != "." {
            parts.push(seg.to_string());
        }
    }
    parts
}

fn home_s() -> String {
    ps(&HOME)
}

/// Python str.isdigit for ASCII
fn isdigit(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

/// str.format with {name} placeholders and {{ }} escapes
fn py_format(t: &str, vals: &[(&str, &str)]) -> String {
    let mut o = String::new();
    let mut it = t.chars().peekable();
    while let Some(c) = it.next() {
        if c == '{' {
            if it.peek() == Some(&'{') {
                it.next();
                o.push('{');
                continue;
            }
            let mut name = String::new();
            for d in it.by_ref() {
                if d == '}' {
                    break;
                }
                name.push(d);
            }
            o.push_str(vals.iter().find(|(k, _)| *k == name).map(|(_, v)| *v).unwrap_or(""));
        } else if c == '}' {
            if it.peek() == Some(&'}') {
                it.next();
            }
            o.push('}');
        } else {
            o.push(c);
        }
    }
    o
}

fn note_key(r: &Resource) -> String {
    gs(&r.detail, "note_key").unwrap_or_else(|| r.id.clone())
}

fn port_head(p: &str) -> String {
    p.split("->").next().unwrap_or("").to_string()
}

fn sorted_int_ports(ports: &[String]) -> Vec<i64> {
    let s: BTreeSet<i64> = ports.iter().map(|p| port_head(p)).filter(|p| isdigit(p)).filter_map(|p| p.parse().ok()).collect();
    s.into_iter().collect()
}

fn desc_empty(r: &Resource) -> bool {
    r.description.as_deref().unwrap_or("").is_empty()
}

// ===================================================================== init
pub fn global_gitignore() -> PathBuf {
    let v = out(&["git", "config", "--global", "core.excludesFile"]).trim().to_string();
    if !v.is_empty() {
        return expanduser(&v);
    }
    let x = std::env::var("XDG_CONFIG_HOME").unwrap_or_default();
    let base = if !x.is_empty() && Path::new(&x).is_absolute() { PathBuf::from(&x) } else { HOME.join(".config") };
    base.join("git").join("ignore") // git's default when core.excludesFile is unset
}

pub fn ensure_global_ignore(entry: &str) -> (PathBuf, bool) {
    let f = global_gitignore();
    let cur = if f.exists() { std::fs::read_to_string(&f).unwrap_or_default() } else { String::new() };
    if cur.lines().any(|l| l.trim() == entry) {
        return (f, false);
    }
    if let Some(p) = f.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let text = format!(
        "{}{}# devctl: local dev config, never committed\n{}\n",
        cur.trim_end_matches('\n'),
        if cur.trim().is_empty() { "" } else { "\n" },
        entry
    );
    if let Err(e) = std::fs::write(&f, text) {
        die(&format!("{}: {}", f.display(), e));
    }
    (f, true)
}

pub const PROJECT_TEMPLATE: &str = r#"# {repo}: devctl config kept next to the code, untracked ({ignore}).
# Shared by every worktree of this repo. Per-workspace overrides: <workspace>/.devctl/workspace.toml
# Reference: devctl --help, or ask your coding agent to set up devctl (devctl-setup).

# default_profile = "dev"
# exec_image = "python:3.12-slim"          # image for `devctl exec`

# [services.postgres]                       # private to each worktree: postgres.<workspace>.{ns}
# image = "postgres:16"
# port = 5432
# env = {{ POSTGRES_PASSWORD = "dev" }}
#
# [services.floci]                          # shared by all worktrees: floci.{ns}
# image = "floci/floci:latest"
# scope = "project"
# port = 4566

# [env]                                     # injected into `devctl exec` and `devctl env`
# DATABASE_URL = "postgresql://postgres:dev@${{postgres}}/app"

# [profiles.dev]
# services = ["postgres", "floci"]

# [processes.api]                           # something you start by hand: recognised automatically
# match = "uvicorn .*app.main"              # regex on the command line (or compose project/image)
# launcher = "make run"                     # or/and: regex on what started it; everything under
#                                           # `make run-cli` (CLI, servers, workers) belongs here
# description = "FastAPI dev server"
# ports = [8000]
# localhost = true                          # fine on localhost (not flagged as outside the namespace)
"#;

pub fn cmd_init(a: &Args) {
    let wt = need_wt();
    let root = if gb(&wt, "git") { gstr(&wt, "repo_root") } else { gstr(&wt, "top") };
    let repo = gstr(&wt, "repo");
    let owner = gs(&wt, "owner");
    if a.b("central") {
        let f = project_file(&repo);
        let mut d = read_toml(&f);
        if d.get("root").is_none() {
            set(&mut d, "root", strv(&root));
        }
        write_toml(&f, &d);
        say!("{}: config in {} (central, outside the repo)", repo, f.display());
        return;
    }
    let (mut ign, mut added): (Option<PathBuf>, bool) = (None, false);
    if !a.b("no_global_ignore") {
        let (f, ad) = ensure_global_ignore(&format!("{LOCAL_DIR}/"));
        ign = Some(f);
        added = ad;
    }
    if gb(&wt, "git") {
        git_exclude(&root, &format!("{LOCAL_DIR}/"));
        if gstr(&wt, "top") != root {
            git_exclude(&gstr(&wt, "top"), &format!("{LOCAL_DIR}/"));
        }
        let tracked = out(&["git", "-C", &root, "ls-files", LOCAL_DIR]).trim().to_string();
        if !tracked.is_empty() {
            say!(
                "warning: {LOCAL_DIR}/ is tracked in this repo; devctl won't touch it. Untrack with \
                 `git rm -r --cached {LOCAL_DIR}` if that was a mistake."
            );
        }
    }
    let pf = PathBuf::from(&root).join(LOCAL_DIR).join("project.toml");
    if let Some(p) = pf.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    if !pf.exists() {
        let ns = project_ns(&repo, owner.as_deref());
        let ignore = match &ign {
            Some(i) => format!("ignored via {}", i.display()),
            None => ".git/info/exclude".to_string(),
        };
        let text = py_format(PROJECT_TEMPLATE, &[("repo", &repo), ("ns", &ns), ("ignore", &ignore)]);
        if let Err(e) = std::fs::write(&pf, text) {
            die(&format!("{}: {}", pf.display(), e));
        }
    }
    // central metadata: who/when, where the repo lives (lets the dashboard find .devctl/ without a workspace)
    let cf = project_file(&repo);
    let mut meta = read_toml(&cf);
    set(&mut meta, "root", strv(&root));
    write_toml(&cf, &meta);
    say!("{}: devctl config at {}", repo, pf.display());
    if let Some(i) = &ign {
        say!("  ignored everywhere via {}{}", i.display(), if added { " (added .devctl/)" } else { "" });
    }
    say!("  metadata: {}", cf.display());
    say!(
        "  this workspace: {}   project namespace: {}",
        gstr(&wt, "domain"),
        project_ns(&repo, owner.as_deref())
    );
    say!("  next: ask your coding agent to set up devctl (devctl-setup), or edit the file and `devctl up`");
}

/// a regex that recognises this resource again after restarts (no PIDs, ports or temp paths).
pub fn _match_for(r: &Resource) -> String {
    if r.kind == "compose" {
        return format!("^{}$", py_re_escape(&r.name));
    }
    if r.kind == "container" {
        return py_re_escape(&gs(&r.detail, "image").unwrap_or_else(|| r.name.clone()));
    }
    let cmd = gstr(&r.detail, "command").replace(&home_s(), "~");
    let words: Vec<&str> = cmd.split_whitespace().collect();
    let exe = py_name(&gs(&r.detail, "exe").unwrap_or_else(|| words.first().map(|s| s.to_string()).unwrap_or_default()));
    let entry = gstr(&r.detail, "entry");
    let mut key = if !entry.is_empty() {
        entry.split_whitespace().next().unwrap_or("").to_string()
    } else if words.len() > 1 {
        words[1].to_string()
    } else {
        String::new()
    };
    if key.contains('/') {
        key = py_name(&key);
    }
    py_re_escape(&exe) + &(if key.is_empty() { String::new() } else { ".*".to_string() + &py_re_escape(&key) })
}

pub fn cmd_register(a: &Args) {
    let rs = collect();
    let t = a.s("target").unwrap_or_default();
    let r: Option<&Resource> = if t.starts_with(':') || isdigit(&t) || t.starts_with("pid:") {
        let (kind, v) = crate::procs::resolve_target(&t);
        let po = if kind == "port" { crate::procs::port_owner(&v) } else { obj() };
        let pids: Vec<i64> = if kind == "port" {
            garr(&po, "pids").iter().filter_map(|x| x.as_i64()).collect()
        } else {
            vec![v.trim().parse().unwrap_or(-1)]
        };
        if truthy(&gv(&po, "container")) {
            let cid = gstr(&po["container"], "stop_id");
            let tail = cid.split_once(':').map(|x| x.1.to_string()).unwrap_or_default();
            rs.iter().find(|x| x.id == cid || crate::report::resource_containers(x).contains(&tail))
        } else {
            rs.iter().find(|x| {
                x.kind == "process"
                    && garr(&x.detail, "tree").iter().filter_map(|p| p.as_i64()).any(|p| pids.contains(&p))
            })
        }
    } else {
        rs.iter().find(|x| x.id == t || x.name == t)
    };
    let Some(r) = r else { die(&format!("nothing devctl tracks matches {} (see devctl ls / ps)", py_repr_str(&t))) };
    let wt = worktree_info(None);
    let repo = a
        .s("project")
        .filter(|s| !s.is_empty())
        .or_else(|| r.project.clone().filter(|s| !s.is_empty()))
        .or_else(|| wt.as_ref().and_then(|w| gs(w, "repo")))
        .unwrap_or_else(|| die("which project? use --project NAME"));
    let name = a.s("name").filter(|s| !s.is_empty()).unwrap_or_else(|| {
        let base = gs(&r.detail, "known_as").unwrap_or_else(|| {
            if r.kind != "process" {
                r.name.clone()
            } else {
                py_name(r.detail.get("exe").and_then(|x| x.as_str()).unwrap_or("proc"))
            }
        });
        slug(&base, 24)
    });
    let mut rule = Map::new();
    if let Some(l) = a.s("launcher").filter(|s| !s.is_empty()) {
        rule.insert("launcher".into(), strv(l));
        if let Some(m) = a.s("match").filter(|s| !s.is_empty()) {
            rule.insert("match".into(), strv(m));
        }
    } else {
        let m = a.s("match").filter(|s| !s.is_empty()).unwrap_or_else(|| _match_for(r));
        rule.insert("match".into(), strv(m));
    }
    if r.kind != "process" {
        rule.insert("kind".into(), strv(&r.kind));
    }
    if let Some(d) = a.s("desc").filter(|s| !s.is_empty()).or_else(|| r.description.clone().filter(|s| !s.is_empty())) {
        rule.insert("description".into(), strv(d));
    }
    let ports: BTreeSet<String> = r.ports.iter().map(|p| port_head(p)).collect();
    if !ports.is_empty() {
        let ints: Vec<Value> = ports.iter().filter(|x| isdigit(x)).filter_map(|x| x.parse::<i64>().ok()).map(Value::from).collect();
        rule.insert("ports".into(), Value::Array(ints));
    }
    if a.b("localhost") {
        rule.insert("localhost".into(), Value::Bool(true));
    }
    if a.b("anywhere") {
        rule.insert("anywhere".into(), Value::Bool(true));
    }
    let top = wt.as_ref().filter(|w| gstr(w, "repo") == repo).map(|w| gstr(w, "top"));
    let lf = repo_local_file(Some(&repo), top.as_deref());
    let f = match lf {
        Some(lf) if lf.parent().map(|p| p.is_dir()).unwrap_or(false) => lf,
        _ => project_file(&repo),
    };
    let mut d = read_toml(&f);
    set(entry(&mut d, "processes"), &name, Value::Object(rule.clone()));
    write_toml(&f, &d);
    say!("registered {} as [processes.{}] of {} in {}", r.id, name, repo, f.display());
    say!("  {}", rule.iter().map(|(k, v)| format!("{} = {}", k, py_repr(v))).collect::<Vec<_>>().join(", "));
    say!("  next time it runs (any PID), devctl recognises it.");
}

pub fn cmd_accept(a: &Args) {
    let (key, label) = crate::procs::note_target(&a.s("target").unwrap_or_default());
    let mut d = load_assign();
    let project = a.s("project").unwrap_or_else(|| SETUP_PROJECT.to_string());
    if a.b("clear") {
        let popped = d.as_object_mut().and_then(|m| m.shift_remove(&key));
        if popped.map(|v| v.is_null()).unwrap_or(true) {
            die(&format!("{label} is not accepted"));
        }
        save_assign(&d);
        say!("{}: no longer accepted (devctl judges it again)", label);
        return;
    }
    let f = project_file(&project);
    if !f.exists() {
        write_toml(
            &f,
            &json!({"setup": true, "domains": "optional",
                    "description": "Things you run on purpose: tools, desktop apps, helpers \
                                    set up with an agent. Never reported as leftovers."}),
        );
        say!("created project {} (setup)", project);
    } else if !gb(&read_toml(&f), "setup") && project != SETUP_PROJECT {
        let mut cur = read_toml(&f);
        set(&mut cur, "setup", Value::Bool(true));
        write_toml(&f, &cur);
    }
    set(
        &mut d,
        &key,
        json!({"project": project, "workspace": null, "accepted": true, "by": author(),
               "at": strftime("%Y-%m-%dT%H:%M:%S"), "target": label}),
    );
    save_assign(&d);
    say!("accepted {} into {}: it won't be reported as a leftover", label, project);
}

pub fn cmd_assign(a: &Args) {
    let (key, label) = crate::procs::note_target(&a.s("target").unwrap_or_default());
    let mut d = load_assign();
    if a.b("clear") {
        if let Some(m) = d.as_object_mut() {
            m.shift_remove(&key);
        }
        save_assign(&d);
        say!("{}: assignment removed", label);
        return;
    }
    let project = a.s("project").filter(|s| !s.is_empty());
    let Some(project) = project else {
        let cur = gv(&d, &key);
        let txt = if truthy(&cur) {
            format!(
                "assigned to {}{}",
                get_or(&cur, "project", ""),
                if truthy(&gv(&cur, "workspace")) { format!("/{}", py_str(&cur["workspace"])) } else { String::new() }
            )
        } else {
            "not assigned".to_string()
        };
        say!("{}: {}", label, txt);
        return;
    };
    if !project_file(&project).exists() {
        if !a.b("create") {
            die(&format!(
                "no project {}: create it with `devctl project create {}` or pass --create",
                py_repr_str(&project),
                project
            ));
        }
        write_toml(
            &project_file(&project),
            &json!({"created_by": author(), "created_at": strftime("%Y-%m-%dT%H:%M:%S")}),
        );
        say!("created project {}", project);
    }
    let ws = a.s("workspace");
    set(
        &mut d,
        &key,
        json!({"project": project, "workspace": ws, "by": author(),
               "at": strftime("%Y-%m-%dT%H:%M:%S"), "target": label}),
    );
    save_assign(&d);
    say!(
        "{} -> {}{}",
        label,
        project,
        match ws.filter(|s| !s.is_empty()) {
            Some(w) => format!("/{w}"),
            None => String::new(),
        }
    );
}

pub fn cmd_note(a: &Args) {
    let (key, label) = crate::procs::note_target(&a.s("target").unwrap_or_default());
    let mut notes = load_notes();
    if a.b("clear") {
        if let Some(m) = notes.as_object_mut() {
            m.shift_remove(&key);
        }
        save_notes(&notes);
        say!("note removed from {}", label);
        return;
    }
    let text = a.list("text").join(" ").trim().to_string();
    if text.is_empty() {
        let n = gv(&notes, &key);
        if truthy(&n) {
            say!(
                "{}: “{}”  ({}, {})",
                label,
                get_or(&n, "text", ""),
                py_str(&gv(&n, "by")),
                py_str(&gv(&n, "at"))
            );
        } else {
            say!("{}: no note", label);
        }
        return;
    }
    let t300 = cut(&text, 300);
    set(
        &mut notes,
        &key,
        json!({"text": t300, "by": author(), "at": strftime("%Y-%m-%dT%H:%M:%S"), "target": label}),
    );
    save_notes(&notes);
    say!("noted {}: “{}”", label, t300);
}

pub fn cmd_notes(a: &Args) {
    let mut notes = load_notes();
    let mut live: HashMap<String, Resource> = HashMap::new();
    for r in collect() {
        live.insert(note_key(&r), r);
    }
    let nmap = notes.as_object().cloned().unwrap_or_default();
    if a.b("prune") {
        let gone: Vec<String> = nmap.keys().filter(|k| !live.contains_key(*k)).cloned().collect();
        if !a.b("yes") {
            say!("{} note(s) belong to things not running now:", gone.len());
            for k in &gone {
                say!("  {}: “{}”", get_or(&nmap[k], "target", k), get_or(&nmap[k], "text", ""));
            }
            say!("re-run with --yes to delete them (they come back into use if the thing restarts).");
            return;
        }
        if let Some(m) = notes.as_object_mut() {
            for k in &gone {
                m.shift_remove(k);
            }
        }
        save_notes(&notes);
        say!("deleted {} note(s)", gone.len());
        return;
    }
    if a.b("json") {
        let arr: Vec<Value> = nmap
            .iter()
            .map(|(k, v)| {
                let mut m = v.as_object().cloned().unwrap_or_default();
                m.insert("key".into(), strv(k));
                m.insert("running".into(), Value::Bool(live.contains_key(k)));
                m.insert("id".into(), live.get(k).map(|r| strv(&r.id)).unwrap_or(Value::Null));
                Value::Object(m)
            })
            .collect();
        say!("{}", dumps_pretty(&Value::Array(arr)));
        return;
    }
    if nmap.is_empty() {
        say!("no notes. Add one: devctl note <ID|PID|:PORT> \"what this is for\"");
        return;
    }
    let mut items: Vec<(&String, &Value)> = nmap.iter().collect();
    items.sort_by_key(|(_, v)| get_or(v, "at", ""));
    for (k, v) in items {
        let r = live.get(k);
        let ident = match r {
            Some(r) => r.id.clone(),
            None => get_or(v, "target", k),
        };
        say!(
            "{} {} “{}”  — {}, {}",
            if r.is_some() { "●" } else { "○" },
            ljust(&cut(&ident, 44), 44),
            get_or(v, "text", ""),
            py_str(&gv(v, "by")),
            cut(&get_or(v, "at", ""), 16)
        );
    }
    say!("\n● running now  ○ not running (kept for when it comes back)");
}

// ===================================================================== rules
/// a compiled [processes.<name>] rule
#[derive(Clone)]
pub struct Rule {
    pub project: String,
    pub name: String,
    pub rx: Option<fancy_regex::Regex>,
    pub lrx: Option<fancy_regex::Regex>,
    pub kind: Option<String>,
    pub description: Option<String>,
    pub ports: Vec<String>,
    pub localhost: bool,
    pub root: Option<String>,
    pub auto: bool,
    pub anywhere: bool,
}

fn rx_i(pat: &str) -> Option<fancy_regex::Regex> {
    fancy_regex::Regex::new(&format!("(?i){pat}")).ok()
}

fn rsearch(r: &fancy_regex::Regex, s: &str) -> bool {
    r.is_match(s).unwrap_or(false)
}

/// [processes.<name>] in project configs: things you start by hand that belong to the project.
///   match = regex on the command line (Mac process) or on compose project / container name / image
///   launcher = regex on what started it (make run-cli, npm run dev…): every process under it,
///              whatever its name or port, belongs to this rule
///   kind = "process" | "compose" | "container" (default: any)
///   description, ports = [..], localhost = true (fine on localhost: not flagged)
pub fn project_rules() -> Vec<Rule> {
    let mut rules = Vec::new();
    for f in glob_toml(&PROJECTS_DIR) {
        let stem = f.file_stem().unwrap().to_string_lossy().into_owned();
        let cfg = read_project(Some(&stem), None);
        let root = gs(&cfg, "root");
        for (name, r) in gmap(&cfg, "processes") {
            let pat = gs(&r, "match").unwrap_or_else(|| py_re_escape(&name));
            let Some(rx) = rx_i(&pat) else { continue };
            let lrx = gs(&r, "launcher").and_then(|l| rx_i(&l));
            let rx = if gs(&r, "match").is_none() && lrx.is_some() { None } else { Some(rx) };
            rules.push(Rule {
                project: stem.clone(),
                name: name.clone(),
                rx,
                lrx,
                kind: gs(&r, "kind"),
                description: gs(&r, "description"),
                ports: garr(&r, "ports").iter().map(vstr).collect(),
                localhost: gb(&r, "localhost"),
                root: root.clone(),
                auto: gb(&r, "auto") && !gb(&r, "reviewed"),
                anywhere: gb(&r, "anywhere"),
            });
        }
    }
    rules
}

pub fn _rule_hit(rule: &Rule, r: &Resource) -> bool {
    if let Some(k) = rule.kind.as_ref().filter(|k| !k.is_empty()) {
        if *k != r.kind {
            return false;
        }
    }
    if !["process", "compose", "container"].contains(&r.kind.as_str()) {
        return false;
    }
    let d = &r.detail;
    let hays: Vec<String> = if r.kind == "process" {
        vec![gstr(d, "command")]
    } else {
        let mut h = vec![r.name.clone(), gstr(d, "image")];
        h.extend(glist(d, "containers"));
        h
    };
    if let Some(rx) = &rule.rx {
        if !hays.iter().filter(|h| !h.is_empty()).any(|h| rsearch(rx, h)) {
            return false;
        }
    }
    if let Some(lrx) = &rule.lrx {
        if !glist(d, "launchers").iter().any(|x| rsearch(lrx, x)) {
            return false;
        }
    }
    if let Some(p) = r.project.as_ref().filter(|p| !p.is_empty()) {
        if *p != rule.project {
            return false; // attributed elsewhere by folder/assignment
        }
    }
    let has_project = r.project.as_ref().map(|p| !p.is_empty()).unwrap_or(false);
    if let (false, false, Some(root), Some(folder)) = (
        has_project,
        rule.anywhere,
        rule.root.as_ref().filter(|x| !x.is_empty()),
        r.folder.as_ref().filter(|x| !x.is_empty()),
    ) {
        // outside the project's folders: only when the rule says it can run anywhere
        let repo_dir = Path::new(root).parent().map(ps).unwrap_or_else(|| root.clone());
        if !(folder == root
            || folder.starts_with(&format!("{root}/"))
            || folder.starts_with(&format!("{repo_dir}/")))
        {
            return false;
        }
    }
    if !rule.ports.is_empty() && !r.ports.is_empty() && rule.lrx.is_none() {
        let mine: HashSet<String> = r.ports.iter().map(|p| port_head(p)).collect();
        if !rule.ports.iter().any(|p| mine.contains(p)) {
            return false;
        }
    }
    true
}

pub fn apply_rules(rs: &mut [Resource]) {
    let rules = project_rules();
    if rules.is_empty() {
        return;
    }
    for r in rs.iter_mut() {
        let Some(rule) = rules.iter().find(|x| _rule_hit(x, r)) else { continue };
        set(&mut r.detail, "known_as", strv(&rule.name));
        set(&mut r.detail, "auto_rule", Value::Bool(rule.auto));
        set(&mut r.detail, "rule_localhost", Value::Bool(rule.localhost));
        if r.project.as_deref().unwrap_or("").is_empty() {
            r.project = Some(rule.project.clone());
        }
        if desc_empty(r) {
            if let Some(d) = rule.description.as_ref().filter(|d| !d.is_empty()) {
                r.description = Some(d.clone());
                r.note_by = Some("config".into());
            }
        }
        if r.status == "unknown" {
            r.status = "active".into();
            r.reason = format!("known {} '{}' of {} (config)", r.kind, rule.name, rule.project);
        } else if r.status == "active" {
            r.reason = format!("known {} '{}' of {}", r.kind, rule.name, rule.project);
        }
    }
}

pub fn apply_notes(mut rs: Vec<Resource>) -> Vec<Resource> {
    let notes = load_notes();
    let assign = load_assign();
    for r in rs.iter_mut() {
        let key = note_key(r);
        let a_ = gv(&assign, &key);
        if truthy(&a_) {
            let proj = get_or(&a_, "project", "");
            r.project = Some(proj.clone());
            if let Some(w) = gs(&a_, "workspace") {
                r.worktree = Some(w);
            }
            set(&mut r.detail, "assigned_by", gv(&a_, "by"));
            if gb(&a_, "accepted") || gb(&project_meta(Some(&proj)), "setup") {
                set(&mut r.detail, "accepted", Value::Bool(true));
                if ["orphan", "unknown", "idle"].contains(&r.status.as_str()) {
                    let was = r.reason.clone();
                    set(&mut r.detail, "was", strv(was));
                    r.status = "active".into();
                    r.reason = format!("accepted into {proj}: you run this on purpose");
                }
            } else if r.status == "unknown" {
                r.status = "active".into();
                r.reason = format!("assigned to {} by {}", proj, get_or(&a_, "by", "?"));
            }
        }
        let n = gv(&notes, &key);
        if truthy(&n) {
            r.description = Some(get_or(&n, "text", ""));
            r.note_by = gs(&n, "by");
        } else if let Some(ld) = gs(&r.detail, "label_desc") {
            r.description = Some(ld);
            r.note_by = Some("config".into());
        }
        if let Some(Value::Array(members)) = r.detail.get_mut("members") {
            for m in members.iter_mut() {
                let mn = gv(&notes, &format!("container:{}", gstr(m, "name")));
                if truthy(&mn) {
                    set(m, "description", gv(&mn, "text"));
                }
            }
        }
    }
    rs
}

static _POLICY: LazyLock<Mutex<(f64, HashMap<String, Value>)>> =
    LazyLock::new(|| Mutex::new((0.0, HashMap::new())));

/// origin (agent|user|unknown) and domain policy (required|optional) of a project.
/// Projects an agent creates are expected to run on domains; projects you create by hand are usually
/// groups of Mac processes, where running on localhost is fine. `domains = "…"` in the file wins.
pub fn project_meta(name: Option<&str>) -> Value {
    let Some(name) = name.filter(|n| !n.is_empty()) else {
        return json!({"origin": null, "domains": "required", "configured": false});
    };
    let mut pol = _POLICY.lock().unwrap();
    if now_ts() - pol.0 > 2.0 {
        *pol = (now_ts(), HashMap::new());
    }
    if !pol.1.contains_key(name) {
        let f = project_file(name);
        let d = if f.exists() { read_toml(&f) } else { obj() };
        let by = gstr(&d, "created_by");
        let origin = if is_agent_author(&by) {
            "agent"
        } else if by.starts_with("user") {
            "user"
        } else {
            "unknown"
        };
        let setup = gb(&d, "setup") || name == SETUP_PROJECT;
        let mut p = d.get("domains").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if p != "required" && p != "optional" {
            p = if origin == "user" || setup { "optional".into() } else { "required".into() };
        }
        pol.1.insert(
            name.to_string(),
            json!({"origin": origin, "created_by": if by.is_empty() { Value::Null } else { strv(&by) },
                   "domains": p, "configured": f.exists(), "setup": setup}),
        );
    }
    pol.1[name].clone()
}

static RX_APP: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"/([^/]+\.app)/Contents/").unwrap());

/// Is this reachable through a devctl domain (its owner's namespace), or only on localhost?
/// scope: namespaced | outside (listens/publishes on localhost, no owner-named domain) | none (no ports)
pub fn net_scope(r: &Resource) -> Value {
    if ["pod", "project", "global"].contains(&r.kind.as_str()) {
        return json!({"scope": "namespaced", "domain": r.domain});
    }
    let set_: BTreeSet<String> = r.ports.iter().map(|p| port_head(p)).collect();
    let mut published: Vec<String> = set_.into_iter().collect();
    published.sort_by_key(|x| if isdigit(x) { x.parse::<i64>().unwrap_or(0) } else { 0 });
    if published.is_empty() {
        return json!({"scope": "none"});
    }
    let loc = published.iter().map(|p| format!("localhost:{p}")).collect::<Vec<_>>().join(", ");
    let project = r.project.clone().filter(|p| !p.is_empty());
    if gb(&r.detail, "rule_localhost") {
        return json!({"scope": "host", "localhost": published, "summary": format!("on {loc}"),
                      "why": format!("declared in {}'s config ([processes.{}] localhost = true): you run it by hand on purpose",
                                     r.project.as_deref().unwrap_or("None"), py_str(&gv(&r.detail, "known_as")))});
    }
    if project.is_some() && gb(&project_meta(project.as_deref()), "setup") {
        return json!({"scope": "host", "localhost": published, "summary": format!("on {loc}"),
                      "why": "accepted into your setup: localhost is fine"});
    }
    if r.kind == "process" && project.is_some() && gstr(&project_meta(project.as_deref()), "domains") == "optional" {
        return json!({"scope": "host", "localhost": published, "summary": format!("on {loc}"),
                      "why": format!("Mac process of {}, whose domain policy is optional (a project you \
                                      created by hand for Mac processes): localhost is expected here",
                                     project.as_deref().unwrap())});
    }
    let mut ns: Option<String> = None;
    if let Some(p) = &project {
        let mut claimed: Option<String> = None;
        if let Value::Object(st) = load_state() {
            for (_t, v) in st {
                let vw = v.get("worktree").and_then(|x| x.as_str()).map(String::from);
                if v.get("repo").and_then(|x| x.as_str()) == Some(p.as_str()) && vw == r.worktree {
                    claimed = gs(&v, "domain");
                    break;
                }
            }
        }
        ns = Some(claimed.unwrap_or_else(|| {
            let wtn = r.worktree.clone().filter(|w| !w.is_empty()).unwrap_or_else(|| "main".into());
            let owner = project_owner(Some(p), r.folder.as_deref());
            default_domain(&wtn, Some(p), owner.as_deref())
        }));
    }
    let hay = format!("{} {}", gstr(&r.detail, "exe"), gstr(&r.detail, "command"));
    let app = RX_APP.captures(&hay).map(|c| c[1].to_string());
    if r.kind == "process" && app.is_some() && project.is_none() {
        let app = app.unwrap();
        return json!({"scope": "outside", "localhost": published, "summary": format!("only on {loc}"),
                      "expected": null, "unowned": true, "app": app,
                      "fix": format!("a desktop app ({app}). If no project depends on it, hide it: \
                                      devctl ignore '{}'. If a project uses it, assign it \
                                      (⇄ / `devctl assign`) so you know who relies on it.", py_re_escape(&app))});
    }
    let fix = if r.kind == "process" {
        let cmd = gstr(&r.detail, "command").replace(&home_s(), "~");
        let f = format!(
            "run it inside the workspace pod so it answers on {}: cd {} && devctl exec -d --name {} -- {}",
            ns.as_deref().unwrap_or("<workspace>.local"),
            r.folder.as_deref().filter(|f| !f.is_empty()).unwrap_or("<folder>"),
            slug40(&r.name),
            cut(&cmd, 120)
        );
        if project.is_none() { format!("first attribute it (⇄ assign / `devctl assign`), then {f}") } else { f }
    } else if r.kind == "compose" {
        format!(
            "move its services into devctl (`devctl service add … --scope worktree|project`) so they get \
             <service>.{} or <service>.{}",
            ns.as_deref().unwrap_or("<workspace>.local"),
            match &project {
                Some(p) => project_ns(p, None),
                None => "<project>.<owner>.local".into(),
            }
        )
    } else {
        "assign it to a project, or recreate it as a devctl service \
         (`devctl service add NAME --image …`) to give it an owner-named domain"
            .to_string()
    };
    json!({"scope": "outside", "localhost": published, "summary": format!("only on {loc}"),
           "expected": ns, "fix": fix, "unowned": project.is_none()})
}

pub fn collect() -> Vec<Resource> {
    let cfg = settings();
    let mut all = crate::procs::collect_containers(&cfg);
    all.extend(crate::procs::collect_processes(&cfg));
    let mut rs = apply_notes(all);
    apply_rules(&mut rs);
    for r in rs.iter_mut() {
        let n = net_scope(r);
        set(&mut r.detail, "net", n);
    }
    let min_age = gi(&cfg, "orphan_min_age").unwrap_or(60);
    for r in rs.iter_mut() {
        if r.status == "orphan" && r.age_s.map(|a| a < min_age).unwrap_or(false) {
            r.status = "active".into();
            r.reason = format!("{} (too recent to flag)", r.reason);
        }
    }
    let order = |s: &str| match s {
        "orphan" => 0,
        "idle" => 1,
        "unknown" => 2,
        "active" => 3,
        _ => 4,
    };
    rs.sort_by(|a, b| {
        (order(&a.status), &a.kind, -a.age_s.unwrap_or(0)).cmp(&(order(&b.status), &b.kind, -b.age_s.unwrap_or(0)))
    });
    rs
}

pub fn table(rs: &[Resource]) -> String {
    if rs.is_empty() {
        return "nothing running.".into();
    }
    let mut rows: Vec<[String; 6]> =
        vec![["STATUS", "ID", "OWNER", "DOMAIN/PORTS", "AGE", "NOTE / WHY"].map(String::from)];
    for r in rs {
        let owner = [r.project.as_deref(), r.worktree.as_deref()]
            .iter()
            .flatten()
            .filter(|x| !x.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join("/");
        let owner = if owner.is_empty() { "-".to_string() } else { owner };
        let joined = r.ports.join(",");
        let where_ = match r.domain.as_ref().filter(|d| !d.is_empty()) {
            Some(d) => d.clone(),
            None if !joined.is_empty() => format!("localhost:{joined}"),
            None => "-".into(),
        };
        let where_s = cut(&where_, 34) + if where_.chars().count() > 34 { "…" } else { "" };
        rows.push([
            if r.status == "orphan" { r.status.to_uppercase() } else { r.status.clone() },
            r.id.clone(),
            owner,
            where_s,
            human(r.age_s),
            match r.description.as_ref().filter(|d| !d.is_empty()) {
                Some(d) => format!("“{}” · {}", d, r.reason),
                None => r.reason.clone(),
            },
        ]);
    }
    let w: Vec<usize> = (0..6)
        .map(|i| rows.iter().map(|x| x[i].chars().count()).max().unwrap_or(0).min(if i == 5 { 70 } else { 48 }))
        .collect();
    rows.iter()
        .map(|row| {
            row.iter().enumerate().map(|(i, v)| ljust(&cut(v, w[i]), w[i])).collect::<Vec<_>>().join("  ").trim_end().to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn stop_resource(r: &Resource, quiet: bool) -> bool {
    let tail = r.id.split_once(':').map(|x| x.1.to_string()).unwrap_or_default();
    let ok = if r.kind == "process" {
        let pid: i64 = r.id.split(':').nth(1).unwrap_or("").parse().unwrap_or(0);
        crate::procs::kill_pids(pid, true, false, true)
    } else if r.kind == "compose" {
        run(&["docker", "compose", "-p", &r.name, "stop"], false).code == 0
    } else if r.kind == "pod" {
        pod_down(&r.name);
        true
    } else {
        run(&["docker", "stop", &tail], false).code == 0
    };
    if !quiet {
        say!("  {} {}", if ok { "stopped" } else { "FAILED " }, r.id);
    }
    ok
}

pub fn cmd_ls(a: &Args) {
    let mut rs = collect();
    if !a.b("all") {
        rs.retain(|r| !(r.kind == "process" && r.status == "active" && r.ports.is_empty()));
    }
    if a.b("orphans") {
        rs.retain(|r| r.status == "orphan");
    }
    if let Some(p) = a.s("project").filter(|s| !s.is_empty()) {
        rs.retain(|r| r.project.as_deref() == Some(p.as_str()));
    }
    if a.b("json") {
        say!("{}", dumps_pretty(&Value::Array(rs.iter().map(|r| r.asdict()).collect())));
        return;
    }
    say!("{}", table(&rs));
    let n = rs.iter().filter(|r| r.status == "orphan").count();
    if n > 0 {
        say!("\n{} leftover(s). Stop one: devctl stop <ID>   all: devctl reap --yes", n);
    }
}

pub fn cmd_reap(a: &Args) {
    let idle = a.b("idle");
    let rs: Vec<Resource> =
        collect().into_iter().filter(|r| r.status == "orphan" || (idle && r.status == "idle")).collect();
    if rs.is_empty() {
        say!("nothing to reap.");
        return;
    }
    if !a.b("yes") {
        say!("{}", table(&rs));
        say!("\ndry run. Re-run with --yes to stop these.");
        return;
    }
    for r in &rs {
        stop_resource(r, false);
    }
}

pub fn cmd_stop(a: &Args) {
    let mut rs: HashMap<String, Resource> = HashMap::new();
    for r in collect() {
        rs.insert(r.id.clone(), r);
    }
    for rid in a.list("ids") {
        let mut r = rs.get(&rid).cloned();
        if r.is_none() && (rid.starts_with("pid:") || rid.starts_with("container:")) {
            let kind = if rid.starts_with("pid:") { "process" } else { "container" };
            let name = rid.split_once(':').map(|x| x.1).unwrap_or("");
            r = Some(Resource::new(&rid, kind, name, None));
        }
        let Some(r) = r else {
            say!("  unknown id {} (see devctl ls --all)", rid);
            continue;
        };
        stop_resource(&r, false);
    }
}

extern "C" fn _sigint_quit(_: libc::c_int) {
    unsafe { libc::_exit(0) };
}

pub fn cmd_watch(a: &Args) {
    // Ctrl-C quits quietly (Python catches KeyboardInterrupt and returns)
    unsafe {
        libc::signal(libc::SIGINT, _sigint_quit as *const () as usize);
    }
    let n = a.i("n").unwrap_or(3);
    loop {
        let rs: Vec<Resource> = collect()
            .into_iter()
            .filter(|r| !(r.kind == "process" && r.status == "active" && r.ports.is_empty()))
            .collect();
        say_str("\x1b[2J\x1b[H");
        say!("devctl watch  {}  every {}s, Ctrl-C quits\n", strftime("%H:%M:%S"), n);
        say!("{}", table(&rs));
        let _ = std::io::stdout().flush();
        std::thread::sleep(Duration::from_secs(n.max(0) as u64));
    }
}

// ============================================================ domain cmds
pub fn cmd_domain(a: &Args) {
    let wt = worktree_info(None);
    let action = a.s("action").unwrap_or_default();
    let name = a.s("name").filter(|s| !s.is_empty());
    if action == "check" {
        let name = normalize_domain(&name.unwrap_or_else(|| die("usage: devctl domain check NAME")));
        let top = wt.as_ref().map(|w| gstr(w, "top")).unwrap_or_else(|| "\0".into());
        let repo = wt.as_ref().map(|w| gstr(w, "repo"));
        let clash = domain_conflicts(&name, &top, repo.as_deref());
        say!(
            "{}: {}{}",
            if clash.is_empty() { "free" } else { "taken" },
            name,
            if clash.is_empty() { String::new() } else { format!(" -> {}", clash.join("; ")) }
        );
        exit(if clash.is_empty() { 0 } else { 1 });
    }
    let Some(mut wt) = wt else { die("run this inside a project folder (not your home folder)") };
    if action == "set" {
        let n = normalize_domain(&name.unwrap_or_else(|| die("usage: devctl domain set NAME")));
        claim_domain(&mut wt, &n);
        if inspect(&gstr(&wt, "pod")).is_some() {
            crate::cmds::cmd_up(&Args::from_pairs(&[("domain", Value::Null), ("profile", Value::Null)]));
        }
    } else if action == "release" {
        let mut st = load_state();
        let top = gstr(&wt, "top");
        let popped = st.get_mut(&top).and_then(|e| e.as_object_mut()).and_then(|m| m.shift_remove("domain"));
        if popped.map(|v| truthy(&v)).unwrap_or(false) {
            save_state(&st);
            say!("released");
        }
    } else {
        say!(
            "{}{}",
            gstr(&wt, "domain"),
            if gb(&wt, "domain_claimed") { "" } else { "   (default, not claimed yet)" }
        );
    }
}

pub fn cmd_domains(a: &Args) {
    let st = load_state();
    let keys: Vec<String> = st.as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
    let stale: Vec<String> = keys.iter().filter(|t| !Path::new(t).is_dir()).cloned().collect();
    if a.b("prune") {
        // the same sweep the daemon runs: folder deleted, branch changed, unused too long
        let rel = sweep_domains(false);
        for (d, o, why) in &rel {
            say!("released {d} ({o}): {why}");
        }
        say!("released {} claim(s)", rel.len());
        return;
    }
    let ttl = gi(&settings(), "domain_ttl_days").unwrap_or(7);
    let mut rows: Vec<(String, String, String, String)> = Vec::new();
    if let Value::Object(m) = &st {
        for (t, v) in m {
            if truthy(&gv(v, "domain")) {
                let note = if stale.contains(t) {
                    "folder deleted".to_string()
                } else {
                    domain_expires_at(v, ttl)
                        .map(|t| {
                            let d = ((t - now_ts()) / 86400.0).ceil().max(0.0) as i64;
                            format!("released in {d}d unless used")
                        })
                        .unwrap_or_default()
                };
                rows.push((
                    gstr(v, "domain"),
                    "worktree".into(),
                    format!("{}/{}", py_str(&gv(v, "repo")), py_str(&gv(v, "worktree"))),
                    note,
                ));
            }
        }
    }
    if docker_ok() {
        let mut sh = crate::cmds::shared_rows("project", None);
        sh.extend(crate::cmds::shared_rows("global", None));
        for x in sh {
            let proj = gs(&x, "project");
            rows.push((
                gstr(&x, "domain"),
                if proj.is_some() { "project".into() } else { "global".into() },
                proj.unwrap_or_else(|| "-".into()),
                gstr(&x, "state"),
            ));
        }
    }
    if a.b("json") {
        let arr: Vec<Value> =
            rows.iter().map(|r| json!({"domain": r.0, "type": r.1, "owner": r.2, "note": r.3})).collect();
        say!("{}", dumps_pretty(&Value::Array(arr)));
        return;
    }
    let mut sorted = rows.clone();
    sorted.sort();
    for r in sorted {
        say!("{:<40} {:<9} {:<40} {}", r.0, r.1, r.2, r.3);
    }
    if !stale.is_empty() {
        say!("\n{} claim(s) of deleted worktrees: devctl domains --prune", stale.len());
    }
}

// ============================================================== hooks
/// a macOS notification, only when `notifications = true` in config.toml.
/// Sent through osascript, so macOS shows it as Script Editor's and a click opens
/// Script Editor: that is why it is off by default.
pub fn notify(title: &str, msg: &str) {
    if !notifications_on() {
        return;
    }
    run(
        &[
            "osascript".to_string(),
            "-e".to_string(),
            format!("display notification {} with title {}", dumps(&strv(msg)), dumps(&strv(title))),
        ],
        false,
    );
}

pub fn notifications_on() -> bool {
    gb(&settings(), "notifications")
}

// ============================================================ auto-registration
pub static SHELL_RX: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"^-?(zsh|bash|sh|fish|dash|tcsh|ksh|login|sudo|env|nohup|caffeinate|time|tmux.*|screen)$").unwrap()
});
pub static STOP_RX: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"(?i)(Terminal\.app|iTerm|Warp|Ghostty|kitty|Alacritty|WezTerm|Code Helper|Cursor|Electron|/claude\b|(^|/)claude( |$)|launchd|sshd|tmux: server)",
    )
    .unwrap()
});
/// runner + target
pub const RUNNERS_TARGET: [&str; 6] = ["make", "gmake", "just", "task", "rake", "mage"];
pub const GENERIC: [&str; 23] = [
    "run", "exec", "x", "dlx", "start", "python", "python3", "node", "bun", "deno", "go", "--", "-m", "uv",
    "poetry", "pdm", "hatch", "npm", "pnpm", "yarn", "npx", "cargo", "bundle",
];

fn is_generic(t: &str) -> bool {
    GENERIC.contains(&t)
}

/// the outermost command the developer typed: walk up the ancestors, skip shells,
/// stop at the terminal / a coding agent / launchd.
pub fn pick_launcher(command: &str, launchers: &[String]) -> String {
    let mut best = command.to_string();
    let arx: Vec<fancy_regex::Regex> = agents().iter().filter_map(|a| gs(a, "process")).filter_map(|p| rx(&p)).collect();
    for cmd in launchers {
        let tok: Vec<&str> = cmd.split_whitespace().collect();
        if tok.is_empty() {
            continue;
        }
        if STOP_RX.is_match(tok[0]) || STOP_RX.is_match(&cut(cmd, 80)) || arx.iter().any(|r| rsearch(r, tok[0])) {
            break;
        }
        if SHELL_RX.is_match(&py_name(tok[0])) {
            continue;
        }
        best = cmd.clone();
    }
    best
}

/// (regex, name) recognising this launcher again: `make run fake` -> `make run` (any mode),
/// `uv run python scripts/local/devcli run decoupled` -> up to `scripts/local/devcli`.
pub fn launcher_rule(cmd: &str) -> (String, String) {
    let replaced = cmd.replace(&home_s(), "~");
    let tok: Vec<&str> = replaced.split_whitespace().collect();
    let base = py_name(tok.first().copied().unwrap_or(""));
    let mut keep: Vec<String> = vec![base.clone()];
    if RUNNERS_TARGET.contains(&base.as_str()) {
        keep.extend(tok.iter().skip(1).take(1).filter(|t| !t.starts_with('-')).map(|t| t.to_string()));
    } else {
        for t in tok.iter().skip(1).take(5) {
            if t.starts_with('-') && *t != "-m" {
                continue;
            }
            keep.push(t.to_string());
            if !is_generic(t) {
                break;
            }
        }
    }
    let tre = |t: &str| -> String {
        if t.starts_with('/') || t.starts_with("~/") {
            // absolute path: match its tail (any worktree)
            let parts = py_parts(t);
            let tail = parts[parts.len().saturating_sub(2)..].join("/");
            return format!(r"\S*{}", py_re_escape(&tail));
        }
        py_re_escape(t)
    };
    let rx = format!(
        r"(^|/){}{}(\s|$)",
        py_re_escape(&base),
        keep[1..].iter().map(|t| format!(r"\s+{}", tre(t))).collect::<String>()
    );
    let spec = if keep.len() > 1 { py_name(keep.last().unwrap()) } else { String::new() };
    let name = slug(&if !spec.is_empty() && spec != base { format!("{base}-{spec}") } else { base.clone() }, 30);
    (rx, name)
}

pub fn project_config_file(repo: &str) -> PathBuf {
    match repo_local_file(Some(repo), None) {
        Some(lf) if lf.parent().map(|p| p.is_dir()).unwrap_or(false) => lf,
        _ => project_file(repo),
    }
}

fn short_cmd(c: &str) -> String {
    let r = c.replace(&home_s(), "~");
    let t: Vec<&str> = r.split_whitespace().collect();
    if t.is_empty() {
        return String::new();
    }
    let mut v = vec![py_name(t[0])];
    v.extend(t[1..].iter().map(|s| s.to_string()));
    cut(&v.join(" "), 100)
}

/// write a [processes.*] rule for each project process that listens on a port and that no rule,
/// assignment or accept covers yet. Marked auto/unreviewed: an agent reviews them later.
pub fn auto_register(rs: &[Resource], quiet: bool) -> Vec<String> {
    let mut done: HashSet<(String, String)> = HashSet::new();
    let mut added: Vec<String> = Vec::new();
    for r in rs {
        let d = &r.detail;
        let cr = gv(d, "creator");
        let project = r.project.clone().filter(|p| !p.is_empty());
        if r.kind == "container" && truthy(&cr) && project.is_some() && !truthy(&gv(d, "known_as")) {
            let project = project.unwrap();
            let f = project_config_file(&project);
            let mut cfg = read_toml(&f);
            let procs = entry(&mut cfg, "processes");
            let rx = format!("^{}$", py_re_escape(&r.name));
            let exists = procs
                .as_object()
                .map(|m| m.values().any(|v| v.get("match").and_then(|x| x.as_str()) == Some(rx.as_str())))
                .unwrap_or(false);
            if !exists {
                let launcher = gs(&cr, "launcher").unwrap_or_else(|| gstr(&cr, "command"));
                set(
                    procs,
                    &slug(&r.name, 30),
                    json!({
                        "kind": "container", "match": rx,
                        "description": format!("auto: created by `{}`", short_cmd(&launcher)),
                        "ports": sorted_int_ports(&r.ports),
                        "localhost": true, "auto": true, "reviewed": false,
                        "first_seen": strftime("%Y-%m-%dT%H:%M:%S"),
                        "example": cut(&gstr(&cr, "command"), 160),
                    }),
                );
                write_toml(&f, &cfg);
                added.push(format!("{}: [processes.{}] <- container {}", project, slug(&r.name, 30), r.name));
            }
            continue;
        }
        if r.kind != "process"
            || r.ports.is_empty()
            || project.is_none()
            || truthy(&gv(d, "known_as"))
            || truthy(&gv(d, "accepted"))
            || truthy(&gv(d, "assigned_by"))
            || r.status == "orphan"
            || gb(&project_meta(project.as_deref()), "setup")
        {
            continue;
        }
        let project = project.unwrap();
        let command = gstr(d, "command");
        let launcher = pick_launcher(&command, &glist(d, "launchers"));
        let (rx, mut name) = launcher_rule(&launcher);
        let key = (project.clone(), rx.clone());
        if done.contains(&key) {
            continue;
        }
        done.insert(key);
        let f = project_config_file(&project);
        let mut cfg = read_toml(&f);
        let procs = entry(&mut cfg, "processes");
        let pm = procs.as_object().cloned().unwrap_or_default();
        if pm.values().any(|v| {
            v.get("launcher").and_then(|x| x.as_str()) == Some(rx.as_str())
                || v.get("match").and_then(|x| x.as_str()) == Some(rx.as_str())
        }) {
            continue;
        }
        let (base, mut i) = (name.clone(), 2);
        while pm.contains_key(&name) {
            name = format!("{base}-{i}");
            i += 1;
        }
        let is_cmd = d.get("command").and_then(|x| x.as_str()) == Some(launcher.as_str());
        let mut rule = Map::new();
        rule.insert((if is_cmd { "match" } else { "launcher" }).into(), strv(&rx));
        rule.insert("description".into(), strv(format!("auto: started with `{}`", short_cmd(&launcher))));
        rule.insert("ports".into(), json!(sorted_int_ports(&r.ports)));
        rule.insert("localhost".into(), Value::Bool(true));
        rule.insert("auto".into(), Value::Bool(true));
        rule.insert("reviewed".into(), Value::Bool(false));
        rule.insert("first_seen".into(), strv(strftime("%Y-%m-%dT%H:%M:%S")));
        rule.insert("seen_in".into(), strv(r.worktree.clone().filter(|w| !w.is_empty()).unwrap_or_else(|| "main".into())));
        rule.insert("example".into(), strv(cut(&command, 160)));
        set(procs, &name, Value::Object(rule));
        write_toml(&f, &cfg);
        added.push(format!("{}: [processes.{}] <- {}", project, name, cut(&launcher, 80)));
        if !quiet {
            say!("auto-registered {} as {}  ({})", r.id, added.last().unwrap(), f.display());
        }
    }
    added
}

pub fn unreviewed_rules(repo: Option<&str>) -> Vec<Value> {
    let mut out_ = Vec::new();
    for f in glob_toml(&PROJECTS_DIR) {
        let stem = f.file_stem().unwrap().to_string_lossy().into_owned();
        if let Some(r) = repo.filter(|r| !r.is_empty()) {
            if stem != r {
                continue;
            }
        }
        for (n, r) in gmap(&read_project(Some(&stem), None), "processes") {
            if gb(&r, "auto") && !gb(&r, "reviewed") {
                let mut m = Map::new();
                m.insert("project".into(), strv(&stem));
                m.insert("name".into(), strv(&n));
                if let Value::Object(rm) = &r {
                    for (k, v) in rm {
                        m.insert(k.clone(), v.clone());
                    }
                }
                m.insert("file".into(), strv(ps(&project_config_file(&stem))));
                out_.push(Value::Object(m));
            }
        }
    }
    out_
}

static RX_DOCKER_EXE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"(^|/)docker(-compose)?$").unwrap());
/// how strongly a process command line looks like the docker command that created container
/// `name`: 0 = not a creator. Only the docker subcommand counts as the verb (`docker run`,
/// `docker container create`, `docker compose … up|run|create`, `docker start`), so a
/// watcher such as `docker events --filter event=create` is not taken for one.
pub fn creator_score(args: &str, name: &str) -> i64 {
    let tok: Vec<&str> = args.split_whitespace().collect();
    if tok.is_empty() || !RX_DOCKER_EXE.is_match(tok[0]) {
        return 0;
    }
    let compose_bin = tok[0].ends_with("docker-compose");
    // the subcommands, flags (and their values, roughly) skipped
    let words: Vec<&str> = tok[1..].iter().copied().filter(|t| !t.starts_with('-')).collect();
    let verb = match (compose_bin, words.first().copied()) {
        (true, _) => words.iter().copied().find(|w| matches!(*w, "up" | "run" | "create" | "start")),
        (false, Some("container")) => words.get(1).copied().filter(|w| matches!(*w, "run" | "create" | "start")),
        (false, Some("compose")) => words.iter().skip(1).copied().find(|w| matches!(*w, "up" | "run" | "create" | "start")),
        (false, Some(w)) if matches!(w, "run" | "create" | "start") => Some(w),
        _ => None,
    };
    if verb.is_none() {
        return 0;
    }
    let named = !name.is_empty() && tok.iter().any(|t| *t == name || t.ends_with(&format!("={name}")));
    2 + (named as i64) * 4
}

/// which process created container `name`: the best-scoring docker command that is not
/// devctl's own (`me` and its descendants). Ties go to the newest (highest pid).
/// `table`: pid -> (ppid, args).
pub fn pick_creator(table: &HashMap<i64, (i64, String)>, name: &str, me: i64) -> Option<i64> {
    let ours = |mut p: i64| {
        for _ in 0..32 {
            if p == me {
                return true;
            }
            match table.get(&p) {
                Some((pp, _)) if *pp > 1 && *pp != p => p = *pp,
                _ => return false,
            }
        }
        false
    };
    table
        .iter()
        .filter(|(pid, _)| !ours(**pid))
        .map(|(pid, (_, args))| (creator_score(args, name), *pid))
        .filter(|(score, _)| *score > 0)
        .max()
        .map(|(_, pid)| pid)
}

/// called on a container `create` event: find the docker command doing it and what launched it.
pub fn record_creator(name: &str) -> Option<Value> {
    let info = crate::procs::_ps_table("pid=,ppid=,args=", &[]);
    let table: HashMap<i64, (i64, String)> = info
        .iter()
        .filter(|(_, f)| f.len() >= 2)
        .map(|(pid, f)| (*pid, (f[0].trim().parse().unwrap_or(0), f[1].clone())))
        .collect();
    // nothing found (the command already exited, or devctl made it): leave it unrecorded
    // rather than guess
    let pid = pick_creator(&table, name, std::process::id() as i64)?;
    let args = table[&pid].1.clone();
    let mut anc: Vec<String> = Vec::new();
    let mut pp: i64 = info[&pid].first().and_then(|x| x.trim().parse().ok()).unwrap_or(0);
    while pp > 1 && info.contains_key(&pp) && anc.len() < 8 {
        let e = &info[&pp];
        anc.push(if e.len() > 1 { e[1].clone() } else { String::new() });
        pp = e.first().and_then(|x| x.trim().parse().ok()).unwrap_or(0);
    }
    let launcher = pick_launcher(&args, &anc);
    let cwd = crate::procs::_cwds(&[pid]).get(&pid).cloned();
    let roots = src_roots();
    let under = |x: &str| roots.iter().any(|r| x.starts_with(&format!("{r}/")));
    let hint: Option<String> = match &cwd {
        Some(c) if !c.is_empty() && under(c) => Some(c.clone()),
        _ => launcher.split_whitespace().find(|x| under(x)).map(String::from).or(cwd.clone()),
    };
    let (pr, wtn) = crate::procs::project_from_path(hint.as_deref(), &roots);
    let c = inspect(name).unwrap_or_else(obj);
    let rec = json!({"command": cut(&args, 300), "launcher": cut(&launcher, 300), "folder": hint,
                     "project": pr, "worktree": wtn, "created": gv(&c, "Created"),
                     "at": strftime("%Y-%m-%dT%H:%M:%S")});
    let mut cr = load_creators();
    set(&mut cr, name, rec.clone());
    write_json(&CREATORS, &cr);
    Some(rec)
}

pub fn flush_out() {
    let _ = std::io::stdout().flush();
}

/// background watcher (launchd keeps it running): records who creates containers and
/// auto-registers project processes. Nothing to configure.
pub fn cmd_daemon(a: &Args) {
    let quiet = a.b("quiet");
    let interval = a.i("interval").unwrap_or(60);
    std::thread::spawn(move || loop {
        if !docker_ok() {
            std::thread::sleep(Duration::from_secs(15));
            reset_docker();
            continue;
        }
        let child = std::process::Command::new("docker")
            .args(["events", "--filter", "type=container", "--filter", "event=create", "--format", "{{json .}}"])
            .stdout(std::process::Stdio::piped())
            .spawn();
        let Ok(mut p) = child else { return };
        if let Some(so) = p.stdout.take() {
            for line in std::io::BufReader::new(so).lines() {
                let Ok(line) = line else { break };
                let Ok(ev) = serde_json::from_str::<Value>(&line) else { continue };
                let attrs = ev.get("Actor").and_then(|x| x.get("Attributes")).cloned().unwrap_or_else(obj);
                if truthy(&gv(&attrs, "devctl.kind")) || truthy(&gv(&attrs, "com.docker.compose.project")) {
                    continue; // devctl's own / compose: already traceable
                }
                let rec = record_creator(&gstr(&attrs, "name"));
                if let Some(rec) = rec {
                    if !quiet {
                        say!(
                            "{} container {}: {} via `{}`",
                            strftime("%H:%M:%S"),
                            py_str(&gv(&attrs, "name")),
                            gs(&rec, "project").unwrap_or_else(|| "?".into()),
                            cut(&gstr(&rec, "launcher"), 80)
                        );
                        flush_out();
                    }
                }
            }
        }
        let _ = p.wait();
        std::thread::sleep(Duration::from_secs(5));
    });
    say!("devctl daemon: watching container creation and project processes every {}s", interval);
    flush_out();
    if !a.b("no_ui") && !a.b("once") {
        crate::report::spawn_ui_in_daemon();
    }
    loop {
        reset_docker();
        for (d, o, why) in sweep_domains(false) {
            say!("{} released domain {} ({}): {}", strftime("%H:%M:%S"), d, o, why);
            flush_out();
        }
        let added = auto_register(&collect(), true);
        for x in &added {
            say!("{} auto-registered {}", strftime("%H:%M:%S"), x);
            flush_out();
        }
        // forget creators of containers that are gone
        let cr = load_creators();
        if truthy(&cr) && docker_ok() {
            let live: HashSet<String> =
                out(&["docker", "ps", "-a", "--format", "{{.Names}}"]).split_whitespace().map(String::from).collect();
            let m = cr.as_object().cloned().unwrap_or_default();
            if m.keys().any(|k| !live.contains(k)) {
                let kept: Map<String, Value> = m.into_iter().filter(|(k, _)| live.contains(k)).collect();
                if let Err(e) = std::fs::write(&*CREATORS, dumps_pretty(&Value::Object(kept))) {
                    eprintln!("daemon: {e}");
                }
            }
        }
        if a.b("once") {
            return;
        }
        std::thread::sleep(Duration::from_secs(interval.max(0) as u64));
    }
}

pub fn cmd_review(a: &Args) {
    let rs = unreviewed_rules(a.s("project").as_deref());
    if a.b("json") {
        say!("{}", dumps_pretty(&Value::Array(rs)));
        return;
    }
    if rs.is_empty() {
        say!("nothing to review: no auto-registered rules pending.");
        return;
    }
    for r in &rs {
        let lm = if truthy(&gv(r, "launcher")) { gv(r, "launcher") } else { gv(r, "match") };
        say!("{}  [processes.{}]  {}", gstr(r, "project"), gstr(r, "name"), py_str(&lm));
        let seen_in = if truthy(&gv(r, "seen_in")) { py_str(&r["seen_in"]) } else { "-".into() };
        say!(
            "    seen {} in {}: {}",
            cut(&get_or(r, "first_seen", ""), 16),
            seen_in,
            cut(&get_or(r, "example", ""), 100)
        );
        say!("    ports {}   file {}", py_str(&gv(r, "ports")), gstr(r, "file"));
    }
    say!(
        "\nreview: rename/describe the rule, set localhost or move it into the namespace, then \
         `devctl review --done PROJECT NAME` (or edit reviewed = true)"
    );
}

pub fn cmd_review_done(a: &Args) {
    let project = a.s("project").unwrap_or_default();
    let name = a.s("name").unwrap_or_default();
    let f = project_config_file(&project);
    let mut d = read_toml(&f);
    let ok = d.get("processes").and_then(|p| p.get(&name)).map(truthy).unwrap_or(false);
    if !ok {
        die(&format!("no [processes.{}] in {}", name, f.display()));
    }
    set(&mut d["processes"][&name], "reviewed", Value::Bool(true));
    write_toml(&f, &d);
    say!("{}: [processes.{}] reviewed", project, name);
}

pub fn cmd_notify(a: &Args) {
    let allr = collect();
    auto_register(&allr, true);
    let rs: Vec<&Resource> = allr.iter().filter(|r| r.status == "orphan").collect();
    let state = STATE_DIR.join("last_notified");
    let mut ids: Vec<&str> = rs.iter().map(|r| r.id.as_str()).collect();
    ids.sort();
    let key = ids.join(",");
    let prev = if state.exists() { std::fs::read_to_string(&state).unwrap_or_default() } else { String::new() };
    if !rs.is_empty() && key != prev {
        let names = rs
            .iter()
            .take(3)
            .map(|r| r.project.clone().filter(|p| !p.is_empty()).unwrap_or_else(|| r.name.clone()))
            .collect::<Vec<_>>()
            .join(", ");
        notify(
            "devctl: leftover dev resources",
            &format!("{} running: {}{}. See `devctl ls --orphans`.", rs.len(), names, if rs.len() > 3 { "…" } else { "" }),
        );
    }
    if let Some(p) = state.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let _ = std::fs::write(&state, key);
}

pub fn cmd_hook(a: &Args) {
    let payload: Value = if a.b("no_stdin") || isatty(0) {
        obj()
    } else {
        let mut s = String::new();
        let _ = std::io::stdin().read_to_string(&mut s);
        let s = if s.is_empty() { "{}".to_string() } else { s };
        match serde_json::from_str::<Value>(&s) {
            Ok(v @ Value::Object(_)) => v,
            _ => obj(),
        }
    };
    let cwd_p = match gs(&payload, "cwd") {
        Some(c) => PathBuf::from(c),
        None => cwd(),
    };
    let event = a.s("event").unwrap_or_default();
    if event == "session-start" {
        let wt = worktree_info(Some(&cwd_p));
        let mut lines: Vec<String> = vec!["devctl manages this machine's dev services: every service gets a domain \
             naming its owner (isolated per worktree, shared per project or globally). \
             Load the `devctl` skill before starting, configuring or stopping services, \
             dev servers, databases or emulators; don't start them directly on localhost. \
             Describe what you start (`exec -d --desc`, `service add --desc`) and, when you \
             identify something unexplained, record it with `devctl note <PID|:PORT|ID> \"…\"`."
            .to_string()];
        if let Some(wt) = &wt {
            let repo = gstr(wt, "repo");
            let top = gstr(wt, "top");
            let r = resolve(&repo, Some(&top), None, false, Some(wt));
            if gb(&r["files_exist"], "project") || gb(&r["files_exist"], "worktree") {
                let act: Vec<String> = glist(&r, "active")
                    .iter()
                    .map(|n| {
                        let ep = &r["endpoints"][n];
                        let port = gv(ep, "port");
                        format!(
                            "{} ({}) {}:{}",
                            n,
                            py_str(&gv(&r["services"][n], "scope")),
                            py_str(&gv(ep, "host")),
                            if truthy(&port) { py_str(&port) } else { String::new() }
                        )
                    })
                    .collect();
                let act_s = act.join("; ");
                lines.push(format!(
                    "Here: project `{}`, workspace `{}` ({}), domain {}{}, profile {}; services: {}.",
                    repo,
                    gstr(wt, "worktree"),
                    gstr(wt, "kind"),
                    gstr(wt, "domain"),
                    if gb(wt, "domain_claimed") { "" } else { " (not claimed yet)" },
                    gs(&r, "profile").unwrap_or_else(|| "-".into()),
                    if act_s.is_empty() { "none".to_string() } else { act_s }
                ));
            } else {
                lines.push(format!(
                    "Project `{repo}` has no devctl setup yet (the devctl-setup skill configures it if the user asks)."
                ));
            }
            let pend = unreviewed_rules(Some(&repo));
            if !pend.is_empty() {
                lines.push(format!(
                    "devctl auto-registered {} thing(s) the user ran in `{}` and they await review \
                     (see `devctl review --project {}`): {}. When it fits your task, tell the user and offer to review them \
                     (give each a real name/description, decide localhost vs namespace).",
                    pend.len(),
                    repo,
                    repo,
                    pend.iter()
                        .take(5)
                        .map(|x| format!("{} ({})", gstr(x, "name"), cut(&get_or(x, "description", ""), 60)))
                        .collect::<Vec<_>>()
                        .join("; ")
                ));
            }
        }
        let orphans: Vec<Resource> = collect().into_iter().filter(|r| r.status == "orphan").collect();
        if !orphans.is_empty() {
            lines.push(format!(
                "Leftovers from other work are running (mention if relevant, never stop unasked): {}",
                orphans
                    .iter()
                    .take(8)
                    .map(|r| format!("{} ({})", r.id, r.project.clone().filter(|p| !p.is_empty()).unwrap_or_else(|| "-".into())))
                    .collect::<Vec<_>>()
                    .join("; ")
            ));
        }
        say!("{}", lines.join("\n"));
    } else if event == "session-end" {
        let (_ag, cpid, esid) = agent_from_env(None);
        let sid = gs(&payload, "session_id").or(esid);
        let cpid = cpid.filter(|p| *p != 0);
        let rs: Vec<Resource> = collect()
            .into_iter()
            .filter(|r| {
                r.kind == "process"
                    && !r.ports.is_empty()
                    && ((cpid.is_some() && gi(&r.detail, "agent_pid") == cpid)
                        || (sid.is_some() && r.session.is_some() && r.session == sid))
            })
            .collect();
        if rs.is_empty() {
            return;
        }
        if gstr(&settings(), "on_session_end") == "stop" {
            for r in &rs {
                stop_resource(r, true);
            }
            notify("devctl", &format!("Stopped {} process(es) left by the ended session.", rs.len()));
        } else {
            notify(
                "devctl: session left things running",
                &rs.iter()
                    .take(4)
                    .map(|r| {
                        format!(
                            "{} :{}",
                            r.project.clone().filter(|p| !p.is_empty()).unwrap_or_else(|| r.name.clone()),
                            r.ports.join(",")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
    }
}

#[cfg(test)]
mod creator_tests {
    use super::*;

    #[test]
    fn only_create_subcommands_score() {
        assert_eq!(creator_score("docker run --rm -v /a:/b rust:latest sh -c x", "loving_allen"), 2);
        assert_eq!(creator_score("/usr/local/bin/docker run --name api -d img", "api"), 6);
        assert_eq!(creator_score("docker container create --name=api img", "api"), 6);
        assert_eq!(creator_score("docker compose -f c.yml up -d", "x"), 2);
        assert_eq!(creator_score("docker-compose up", "x"), 2);
        // a watcher that mentions `create` is not a creator (the daemon's own event stream)
        assert_eq!(creator_score("docker events --filter type=container --filter event=create --format {{json .}}", "x"), 0);
        assert_eq!(creator_score("docker inspect api", "api"), 0);
        assert_eq!(creator_score("docker ps -a", "x"), 0);
        assert_eq!(creator_score("dockerd --run", "x"), 0);
        assert_eq!(creator_score("vim docker-run.md", "x"), 0);
    }

    #[test]
    fn skips_devctl_and_prefers_named_then_newest() {
        let me = 100;
        let mut t: HashMap<i64, (i64, String)> = HashMap::new();
        t.insert(100, (1, "devctl daemon".into()));
        // the daemon's own children: never the creator, even when they mention the name
        t.insert(101, (100, "docker events --filter event=create".into()));
        t.insert(102, (101, "docker run --name web img".into()));
        // the user's build: a real `docker run`
        t.insert(500, (400, "docker run --rm rust:latest cargo test".into()));
        assert_eq!(pick_creator(&t, "loving_allen", me), Some(500));
        // a named match beats an anonymous one
        t.insert(300, (200, "docker run --name web img".into()));
        assert_eq!(pick_creator(&t, "web", me), Some(300));
        // two equal candidates: the newest wins
        t.insert(600, (400, "docker run --rm alpine true".into()));
        assert_eq!(pick_creator(&t, "loving_allen", me), Some(600));
        // nothing but devctl's own docker commands: unknown, not devctl
        let mut only_ours: HashMap<i64, (i64, String)> = HashMap::new();
        only_ours.insert(100, (1, "devctl daemon".into()));
        only_ours.insert(101, (100, "docker events --filter event=create".into()));
        assert_eq!(pick_creator(&only_ours, "x", me), None);
    }
}
