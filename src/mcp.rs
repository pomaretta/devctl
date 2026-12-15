//! `devctl mcp`: a Model Context Protocol server over stdio (newline-delimited JSON-RPC),
//! so any MCP-capable coding agent can use devctl as tools. Every tool runs the devctl CLI
//! in a subprocess: the protocol stream never sees stray output, and a tool behaves exactly
//! like the command a person would type.
use crate::core::*;
use crate::util::*;
use serde_json::{Map, Value};
use std::io::{BufRead, Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const MCP_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
pub const MCP_INSTRUCTIONS: &str = "devctl manages this machine's local dev services. Every service gets a domain that \
names its owner (<service>.<workspace>.<project>.<owner>.local) instead of an anonymous localhost port, \
and everything running is attributed to a project.
- Start of a task in a repo: call `context` (or `agent_context`) with cwd set to the folder you work in.
- Don't start databases, emulators or dev servers directly on localhost: use `up` then `env`, and `exec` \
with detach=true (and a name and description) for servers. They answer on the workspace's domain.
- Describe what you start or identify (`note`). For things the user starts by hand, add a rule (`register`).
- Setting up a project: `init`, then `service_add` / `register`; check with `namespace`. Review rules \
devctl wrote automatically with `review`.
- `stop`, `kill` and `down` only for what you started, or with the user's explicit OK.";

pub fn _CWD() -> Value {
    json!({"cwd": {"type": "string", "description": "Folder to run in: the repo, worktree or folder you are working \
in (absolute path). Defaults to the server's working directory."}})
}

/// Python's str() of a JSON value
fn pstr(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::String(s) => s.clone(),
        Value::Number(_) => py_dumps(v, false, None, false),
        _ => py_repr(v),
    }
}

/// Python's repr() of a JSON value (for lists/dicts passed where a string was expected)
fn py_repr(v: &Value) -> String {
    match v {
        Value::String(s) => {
            let q = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
            let mut o = String::from(q);
            for c in s.chars() {
                match c {
                    '\\' => o.push_str("\\\\"),
                    '\n' => o.push_str("\\n"),
                    '\r' => o.push_str("\\r"),
                    '\t' => o.push_str("\\t"),
                    c if c == q => {
                        o.push('\\');
                        o.push(c)
                    }
                    c => o.push(c),
                }
            }
            o.push(q);
            o
        }
        Value::Array(a) => format!("[{}]", a.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(m) => format!(
            "{{{}}}",
            m.iter().map(|(k, x)| format!("{}: {}", py_repr(&json!(k)), py_repr(x))).collect::<Vec<_>>().join(", ")
        ),
        other => pstr(other),
    }
}

/// Python's `v in (None, "", False)` (0 == False too)
fn is_blank(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.is_empty(),
        Value::Bool(b) => !*b,
        Value::Number(n) => n.as_f64() == Some(0.0),
        _ => false,
    }
}

pub fn _opt(mut argv: Vec<String>, flag: &str, v: &Value) -> Vec<String> {
    if !is_blank(v) {
        if *v == Value::Bool(true) {
            argv.push(flag.to_string());
        } else {
            argv.push(flag.to_string());
            argv.push(pstr(v));
        }
    }
    argv
}

fn get(a: &Value, k: &str) -> Value {
    a.get(k).cloned().unwrap_or(Value::Null)
}

fn bool_v(a: &Value, k: &str) -> Value {
    Value::Bool(truthy(&get(a, k)))
}

/// the items of a list-ish argument (`a.get(k) or []` iterated)
fn items(v: &Value) -> Result<Vec<Value>, String> {
    if !truthy(v) {
        return Ok(vec![]);
    }
    match v {
        Value::Array(x) => Ok(x.clone()),
        Value::String(s) => Ok(s.chars().map(|c| json!(c.to_string())).collect()),
        Value::Object(m) => Ok(m.keys().map(|k| json!(k)).collect()),
        Value::Number(n) => Err(format!("'{}' object is not iterable", if n.is_f64() { "float" } else { "int" })),
        Value::Bool(_) => Err("'bool' object is not iterable".into()),
        Value::Null => Ok(vec![]),
    }
}

fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

pub fn _exec_argv(a: &Value) -> Result<Vec<String>, String> {
    let cmdv = get(a, "command");
    let cmd: Vec<Value> = if let Value::String(s) = &cmdv {
        match shlex_split(s) {
            Some(v) => v.into_iter().map(Value::String).collect(),
            None => return Err("No closing quotation".into()),
        }
    } else {
        items(&cmdv)?
    };
    let mut argv = vec!["exec".to_string()];
    argv = _opt(argv, "-d", &bool_v(a, "detach"));
    for (k, f) in [("name", "--name"), ("description", "--desc"), ("image", "--image")] {
        argv = _opt(argv, f, &get(a, k));
    }
    argv.push("--".into());
    argv.extend(cmd.iter().map(pstr));
    Ok(argv)
}

pub fn _service_argv(a: &Value) -> Result<Vec<String>, String> {
    let mut argv = vec!["service".to_string(), "add".into(), pstr(&get(a, "name"))];
    for (k, f) in [
        ("image", "--image"),
        ("scope", "--scope"),
        ("external", "--external"),
        ("command", "--command"),
        ("description", "--desc"),
        ("to", "--to"),
    ] {
        argv = _opt(argv, f, &get(a, k));
    }
    for pt in items(&get(a, "ports"))? {
        argv.push("--port".into());
        argv.push(pstr(&pt));
    }
    let env = get(a, "env");
    if truthy(&env) {
        match &env {
            Value::Object(m) => {
                for (k, v) in m {
                    argv.push("--env".into());
                    argv.push(format!("{k}={}", pstr(v)));
                }
            }
            other => return Err(format!("'{}' object has no attribute 'items'", type_name(other))),
        }
    }
    for v in items(&get(a, "volumes"))? {
        argv.push("--volume".into());
        argv.push(pstr(&v));
    }
    for k in ["persistent", "localhost"] {
        let v = get(a, k);
        if !v.is_null() {
            argv.push(if truthy(&v) { format!("--{k}") } else { format!("--no-{k}") });
        }
    }
    Ok(argv)
}

pub fn _register_argv(a: &Value) -> Result<Vec<String>, String> {
    let mut argv = vec!["register".to_string(), pstr(&get(a, "target"))];
    if truthy(&get(a, "name")) {
        argv.push(pstr(&get(a, "name")));
    }
    for (k, f) in [("launcher", "--launcher"), ("match", "--match"), ("description", "--desc"), ("project", "--project")]
    {
        argv = _opt(argv, f, &get(a, k));
    }
    argv = _opt(argv, "--localhost", &bool_v(a, "localhost"));
    argv = _opt(argv, "--anywhere", &bool_v(a, "anywhere"));
    Ok(argv)
}

fn S_(desc: Option<&str>) -> Value {
    match desc {
        Some(d) => json!({"type": "string", "description": d}),
        None => json!({"type": "string"}),
    }
}

fn S_enum(e: &[&str], desc: Option<&str>) -> Value {
    match desc {
        Some(d) => json!({"type": "string", "enum": e, "description": d}),
        None => json!({"type": "string", "enum": e}),
    }
}

fn B_(d: &str) -> Value {
    json!({"type": "boolean", "description": d})
}

fn props(pairs: Vec<(&str, Value)>) -> Value {
    let mut m = Map::new();
    for (k, v) in pairs {
        m.insert(k.to_string(), v);
    }
    Value::Object(m)
}

pub type Builder = fn(&Value) -> Result<Vec<String>, String>;

/// name: (title, description, properties, required, argv builder, kind, timeout)
/// kind: read | write | destructive
pub struct Tool {
    pub name: &'static str,
    pub title: &'static str,
    pub desc: &'static str,
    pub props: Value,
    pub req: Vec<&'static str>,
    pub build: Builder,
    pub kind: &'static str,
    pub timeout: u64,
}

fn sv(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn tool(
    name: &'static str,
    title: &'static str,
    desc: &'static str,
    props: Value,
    req: &[&'static str],
    build: Builder,
    kind: &'static str,
    timeout: u64,
) -> Tool {
    Tool { name, title, desc, props, req: req.to_vec(), build, kind, timeout }
}

pub fn MCP_TOOLS() -> Vec<Tool> {
    vec![
        tool("context", "Where am I", "The current workspace: project, owner, domain, profile, configured services, \
endpoints and env. Call it first in a repo.", props(vec![]), &[], |_| Ok(sv(&["context", "--json"])), "read", 30),
        tool("agent_context", "What to know here", "Short briefing for a coding agent in this folder: project, setup \
state, what other sessions left running.", props(vec![]), &[], |_| Ok(sv(&["agent", "context"])), "read", 30),
        tool("list", "Everything running", "Every dev resource on the machine (workspace pods, shared services, compose \
stacks, containers, Mac processes) with owner, status (active/idle/orphan/unknown), domain, ports \
and why.",
            props(vec![("project", S_(Some("Only this project"))),
                       ("all", B_("Include idle and unrelated things")),
                       ("orphans", B_("Only leftovers and things without an owner"))]), &[],
            |a| Ok(_opt(_opt(_opt(sv(&["ls", "--json"]), "--project", &get(a, "project")), "--all", &bool_v(a, "all")),
                        "--orphans", &bool_v(a, "orphans"))), "read", 60),
        tool("processes", "Mac processes", "Project processes running on the Mac itself (not in containers): owner, \
ports, entry file, memory, who started them.",
            props(vec![("project", S_(Some("Only this project"))), ("all", B_("Include everything devctl sees"))]), &[],
            |a| Ok(_opt(_opt(sv(&["ps", "--json"]), "--project", &get(a, "project")), "--all", &bool_v(a, "all"))),
            "read", 60),
        tool("ports", "Who listens where", "Which process or container listens on which port (Mac and containers).",
            props(vec![("port", json!({"type": "integer", "description": "Only this port"})),
                       ("all", B_("Every listener, not only dev ones"))]), &[],
            |a| {
                let mut argv = sv(&["ports", "--json"]);
                if truthy(&get(a, "port")) {
                    argv.push(pstr(&get(a, "port")));
                }
                Ok(_opt(_opt(argv, "--all", &bool_v(a, "all")), "", &Value::Null))
            }, "read", 60),
        tool("trace", "Trace a process or port", "Who is this: command, entry file, folder, git branch, ports, open \
project files, parents, children, which session started it. A port held by a container resolves \
to the container.", props(vec![("target", S_(Some("PID or :PORT, e.g. 4242 or :3000")))]), &["target"],
            |a| Ok(vec!["trace".into(), pstr(&get(a, "target")), "--json".into()]), "read", 60),
        tool("namespace", "Namespace check", "Which project resources answer on their owner-named domain and which only \
on localhost (a misconfiguration), each with the fix.",
            props(vec![("project", S_(Some("Only this project"))), ("all", B_("Include allowed localhost use"))]), &[],
            |a| Ok(_opt(_opt(sv(&["namespace", "--json"]), "--project", &get(a, "project")), "--all",
                        &bool_v(a, "all"))), "read", 60),
        tool("review", "Rules to review", "Process rules devctl registered automatically when the user ran something, \
waiting for a real name, description and decision (localhost or namespace).",
            props(vec![("project", S_(Some("Only this project")))]), &[],
            |a| Ok(_opt(sv(&["review", "--json"]), "--project", &get(a, "project"))), "read", 30),
        tool("review_done", "Mark a rule reviewed", "Mark an automatically registered rule as reviewed, after renaming \
or describing it.", props(vec![("project", S_(None)), ("name", S_(Some("Rule name")))]), &["project", "name"],
            |a| Ok(vec!["review".into(), "--done".into(), pstr(&get(a, "project")), pstr(&get(a, "name"))]), "write", 30),
        tool("report", "Machine report", "Snapshot for reporting: resources with memory/CPU, projects, domains, drift, \
disk. Read-only.", props(vec![]), &[], |_| Ok(sv(&["report", "--json", "--no-history"])), "read", 120),
        tool("config", "Configuration", "The configuration in effect here (show) or which files and folders it comes \
from (path).", props(vec![("what", S_enum(&["show", "path"], Some("Default: show")))]), &[],
            |a| {
                let w = get(a, "what");
                Ok(vec!["config".into(), if truthy(&w) { pstr(&w) } else { "show".into() }, "--json".into()])
            }, "read", 30),
        tool("env", "Service endpoints", "The env the app gets in this workspace: DEVCTL_<SVC>=host:port plus the \
project's own variables (DATABASE_URL…).", props(vec![]), &[], |_| Ok(sv(&["env", "--json"])), "read", 30),
        tool("logs", "Logs", "Recent logs of a service or a background run (exec detach).",
            props(vec![("name", S_(Some("Service or run name"))),
                       ("tail", json!({"type": "integer", "description": "Lines, default 200"}))]),
            &["name"], |a| {
                let t = get(a, "tail");
                Ok(vec!["logs".into(), pstr(&get(a, "name")), "--tail".into(),
                        if truthy(&t) { pstr(&t) } else { "200".into() }])
            }, "read", 30),
        tool("up", "Start services", "Create or update this workspace's pod and its services (and the project's \
shared ones).", props(vec![("profile", S_(Some("Profile to use (set of services)")))]), &[],
            |a| Ok(_opt(sv(&["up"]), "--profile", &get(a, "profile"))), "write", 300),
        tool("exec", "Run in the workspace", "Run a command inside the workspace's network namespace with the service \
env. detach=true runs a server in the background at <workspace>.<project>.<owner>.local:<port>; \
give it a name and a description.",
            props(vec![("command", json!({"type": "array", "items": {"type": "string"}, "description": "Command and arguments"})),
                       ("detach", B_("Run in the background (servers)")), ("name", S_(Some("Name for a background run"))),
                       ("description", S_(Some("What it is for (shown everywhere)"))),
                       ("image", S_(Some("Container image to run in (default: the project's exec_image)"))),
                       ("timeout", json!({"type": "integer", "description": "Seconds to wait when not detached (default 120)"}))]),
            &["command"], _exec_argv, "write", 120),
        tool("note", "Describe something", "Record what a process, port or container is for, so people and agents \
can identify it later. Empty text removes the note.",
            props(vec![("target", S_(Some("PID, :PORT or resource id"))), ("text", S_(None))]), &["target", "text"],
            |a| {
                let mut argv = vec!["note".to_string(), pstr(&get(a, "target"))];
                let t = get(a, "text");
                if truthy(&t) {
                    match &t {
                        Value::String(s) => argv.extend(s.split_whitespace().map(String::from)),
                        other => return Err(format!("'{}' object has no attribute 'split'", type_name(other))),
                    }
                } else {
                    argv.push("--clear".into());
                }
                Ok(argv)
            }, "write", 30),
        tool("register", "Remember something run by hand", "Add a process rule so devctl recognises something the user \
starts by hand every time (whatever its PID): by what launches it (launcher, e.g. 'make run') \
or a regex on its command line / container name (match).",
            props(vec![("target", S_(Some("PID, :PORT, container or compose name that is running now"))),
                       ("name", S_(Some("Rule name"))), ("launcher", S_(Some("Regex on what starts it"))),
                       ("match", S_(Some("Regex on its command line, or container/compose name"))),
                       ("description", S_(None)), ("localhost", B_("It may stay on localhost")),
                       ("anywhere", B_("Match outside the project's folders too")), ("project", S_(None))]),
            &["target"], _register_argv, "write", 60),
        tool("init", "Set up devctl here", "Create <repo>/.devctl/project.toml (untracked, shared by all worktrees).",
            props(vec![]), &[], |_| Ok(sv(&["init"])), "write", 60),
        tool("service_add", "Add a service", "Add or update a service in this project's config.",
            props(vec![("name", S_(None)), ("image", S_(None)), ("ports", json!({"type": "array", "items": {"type": "integer"}})),
                       ("scope", S_enum(&["worktree", "project", "global"], Some("Default: worktree"))),
                       ("env", json!({"type": "object", "additionalProperties": {"type": "string"}})),
                       ("volumes", json!({"type": "array", "items": {"type": "string"}})), ("command", S_(None)),
                       ("external", S_(Some("HOST:PORT of a service devctl doesn't run"))),
                       ("persistent", B_("Keep its data across down/up")), ("localhost", B_("Also forward to localhost")),
                       ("description", S_(None)), ("to", S_enum(&["project", "worktree", "global", "central"], None))]),
            &["name"], _service_argv, "write", 60),
        tool("down", "Stop this workspace", "Remove this workspace's pod and its private services (shared services \
stay). Only with the user's OK unless you started them.", props(vec![]), &[], |_| Ok(sv(&["down"])), "destructive", 120),
        tool("stop", "Stop resources", "Stop containers, pods or services by id. Only what you started, or with the \
user's explicit OK.", props(vec![("ids", json!({"type": "array", "items": {"type": "string"}}))]), &["ids"],
            |a| {
                let mut argv = sv(&["stop"]);
                argv.extend(items(&get(a, "ids"))?.iter().map(pstr));
                Ok(argv)
            }, "destructive", 120),
        tool("kill", "Kill processes", "SIGTERM processes (children first with tree), SIGKILL after 5 s with force. \
Only what you started, or with the user's explicit OK.",
            props(vec![("targets", json!({"type": "array", "items": {"type": "string"}, "description": "PIDs or :PORTs"})),
                       ("tree", B_("Its children too")), ("force", B_("SIGKILL if it doesn't exit"))]), &["targets"],
            |a| {
                let mut argv = sv(&["kill"]);
                argv.extend(items(&get(a, "targets"))?.iter().map(pstr));
                Ok(_opt(_opt(argv, "--tree", &bool_v(a, "tree")), "--force", &bool_v(a, "force")))
            }, "destructive", 60),
    ]
}

pub fn mcp_tool_list() -> Vec<Value> {
    let mut res = vec![];
    for t in MCP_TOOLS() {
        let mut p = t.props.as_object().cloned().unwrap_or_default();
        if !["report", "list", "processes", "ports", "trace", "kill", "note", "review", "review_done"].contains(&t.name) {
            for (k, v) in _CWD().as_object().unwrap() {
                p.insert(k.clone(), v.clone());
            }
        }
        res.push(json!({"name": t.name, "title": t.title, "description": t.desc,
                        "inputSchema": {"type": "object", "properties": Value::Object(p), "required": t.req},
                        "annotations": {"title": t.title, "readOnlyHint": t.kind == "read",
                                        "destructiveHint": t.kind == "destructive",
                                        "idempotentHint": t.kind == "read", "openWorldHint": false}}));
    }
    res
}

pub enum CallError {
    /// KeyError: unknown tool
    Unknown,
    /// any other exception: its message
    Other(String),
}

fn text_result(text: &str, is_error: bool) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": is_error})
}

/// int(x) of a JSON value
fn py_int(v: &Value) -> Result<i64, String> {
    match v {
        Value::Bool(b) => Ok(*b as i64),
        Value::Number(n) => Ok(n.as_i64().unwrap_or_else(|| n.as_f64().unwrap_or(0.0).trunc() as i64)),
        Value::String(s) => s
            .trim()
            .replace('_', "")
            .parse::<i64>()
            .map_err(|_| format!("invalid literal for int() with base 10: {}", py_repr(v))),
        other => Err(format!(
            "int() argument must be a string, a bytes-like object or a real number, not '{}'",
            type_name(other)
        )),
    }
}

pub fn mcp_call(name: &str, args: &Value) -> Result<Value, CallError> {
    let tools = MCP_TOOLS();
    let Some(t) = tools.iter().find(|t| t.name == name) else {
        return Err(CallError::Unknown);
    };
    let missing: Vec<&str> = t
        .req
        .iter()
        .filter(|r| match args.get(**r) {
            None | Some(Value::Null) => true,
            Some(Value::String(s)) => s.is_empty(),
            Some(Value::Array(a)) => a.is_empty(),
            _ => false,
        })
        .copied()
        .collect();
    if !missing.is_empty() {
        return Ok(text_result(&format!("missing: {}", missing.join(", ")), true));
    }
    let argv: Vec<String> = (t.build)(args).map_err(CallError::Other)?.into_iter().filter(|x| !x.is_empty()).collect();
    let cwdv = get(args, "cwd");
    let cwd_s = if truthy(&cwdv) { pstr(&cwdv) } else { ps(&cwd()) };
    let cwd_p = expanduser(&cwd_s);
    let cwd_txt = ps(&cwd_p);
    if !cwd_p.is_dir() {
        return Ok(text_result(&format!("no such folder: {cwd_txt}"), true));
    }
    let mut timeout = t.timeout as i64;
    if name == "exec" && !truthy(&get(args, "detach")) {
        let tv = get(args, "timeout");
        timeout = if truthy(&tv) { py_int(&tv).map_err(CallError::Other)? } else { 120 };
    }
    let (code, stdout, stderr, timed_out) = run_self(&argv, &cwd_p, timeout);
    if timed_out {
        return Ok(text_result(&format!("timed out after {timeout}s (use detach for servers)\n"), true));
    }
    let text = stdout.trim().to_string();
    let err = stderr.trim().to_string();
    let full = format!("{}{}", text, if err.is_empty() { String::new() } else { format!("\n{err}") });
    let full = full.trim();
    let mut out = text_result(if full.is_empty() { "done" } else { full }, code != 0);
    if text.is_empty() || text.starts_with('[') || text.starts_with('{') {
        if let Ok(data) = serde_json::from_str::<Value>(&text) {
            let sc = if data.is_object() { data } else { json!({"items": data}) };
            out.as_object_mut().unwrap().insert("structuredContent".into(), sc);
        }
    }
    Ok(out)
}

/// run devctl itself (stdin closed, NO_COLOR=1 DEVCTL_VIA=mcp); on timeout kill it and return
/// without waiting for whatever it left holding the pipes (like subprocess.run)
fn run_self(argv: &[String], cwd: &std::path::Path, timeout: i64) -> (i32, String, String, bool) {
    let mut c = Command::new(SELF.as_str());
    c.args(argv).current_dir(cwd).env("NO_COLOR", "1").env("DEVCTL_VIA", "mcp");
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) => return (1, String::new(), e.to_string(), false),
    };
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
    let start = Instant::now();
    let limit = Duration::from_secs(timeout.max(0) as u64);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) => {
                if start.elapsed() >= limit {
                    let _ = child.kill();
                    let _ = child.wait();
                    return (-9, String::new(), String::new(), true);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => break None,
        }
    };
    // subprocess.run's communicate() also waits for the pipes to close
    let stdout = String::from_utf8_lossy(&t1.join().unwrap_or_default()).into_owned();
    let stderr = String::from_utf8_lossy(&t2.join().unwrap_or_default()).into_owned();
    (status.map(|s| exit_code(&s)).unwrap_or(1), stdout, stderr, false)
}

/// json.dumps(msg, separators=(",", ":")) (ensure_ascii)
fn compact(v: &Value) -> String {
    match v {
        Value::Array(a) => format!("[{}]", a.iter().map(compact).collect::<Vec<_>>().join(",")),
        Value::Object(m) => format!(
            "{{{}}}",
            m.iter()
                .map(|(k, x)| format!("{}:{}", py_dumps(&json!(k), false, None, true), compact(x)))
                .collect::<Vec<_>>()
                .join(",")
        ),
        other => py_dumps(other, false, None, true),
    }
}

fn send(msg: &Value) {
    let mut o = std::io::stdout().lock();
    let _ = o.write_all((compact(msg) + "\n").as_bytes());
    let _ = o.flush();
}

fn rpc_error(mid: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": mid, "error": {"code": code, "message": message}})
}

fn handle(m: &Map<String, Value>) -> Option<Value> {
    let mid = m.get("id").cloned().unwrap_or(Value::Null);
    let method = m.get("method").cloned().unwrap_or(Value::Null);
    let params = m.get("params").cloned().filter(truthy).unwrap_or_else(obj);
    if method.is_null() {
        return None; // a response to us: we send no requests
    }
    if mid.is_null() {
        return None; // notifications (initialized, cancelled…)
    }
    // params.get on something that isn't a dict: an exception, answered as an error
    let no_get = || Some(rpc_error(&mid, -32603, &format!("'{}' object has no attribute 'get'", type_name(&params))));
    let empty = Map::new();
    let pm = params.as_object().unwrap_or(&empty);
    let method_s = method.as_str().unwrap_or("");
    let res = if method.is_string() && method_s == "initialize" {
        if !params.is_object() {
            return no_get();
        }
        let want = pm.get("protocolVersion").cloned().unwrap_or(Value::Null);
        let pv = match want.as_str() {
            Some(w) if MCP_VERSIONS.contains(&w) => w.to_string(),
            _ => MCP_VERSIONS[0].to_string(),
        };
        json!({"protocolVersion": pv,
               "capabilities": {"tools": {"listChanged": false}},
               "serverInfo": {"name": "devctl", "title": "devctl", "version": VERSION},
               "instructions": MCP_INSTRUCTIONS})
    } else if method.is_string() && method_s == "ping" {
        json!({})
    } else if method.is_string() && method_s == "tools/list" {
        json!({"tools": mcp_tool_list()})
    } else if method.is_string() && method_s == "tools/call" {
        if !params.is_object() {
            return no_get();
        }
        let namev = pm.get("name").cloned().unwrap_or(json!(""));
        let args = pm.get("arguments").cloned().filter(truthy).unwrap_or_else(obj);
        if !args.is_object() {
            return Some(rpc_error(&mid, -32603, &format!("'{}' object has no attribute 'get'", type_name(&args))));
        }
        let r = match namev.as_str() {
            Some(n) => mcp_call(n, &args),
            None => Err(CallError::Unknown),
        };
        match r {
            Ok(v) => v,
            Err(CallError::Unknown) => {
                let shown = pm.get("name").map(pstr).unwrap_or_else(|| "None".into());
                return Some(rpc_error(&mid, -32602, &format!("unknown tool: {shown}")));
            }
            Err(CallError::Other(e)) => return Some(rpc_error(&mid, -32603, &e)),
        }
    } else if method.is_string() && (method_s == "resources/list" || method_s == "prompts/list") {
        let key = method_s.split('/').next().unwrap();
        json!({ (key): [] })
    } else {
        return Some(rpc_error(&mid, -32601, &format!("no method {}", pstr(&method))));
    };
    Some(json!({"jsonrpc": "2.0", "id": mid, "result": res}))
}

/// serve MCP over stdio until stdin closes.
pub fn cmd_mcp(a: &Args) {
    let stdin = std::io::stdin();
    let mut reader = stdin.lock();
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&buf);
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => {
                send(&json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error"}}));
                continue;
            }
        };
        let batch = match msg {
            Value::Array(v) => v,
            other => vec![other],
        };
        for m in batch {
            if let Value::Object(o) = &m {
                if let Some(r) = handle(o) {
                    send(&r);
                }
            }
        }
    }
}
