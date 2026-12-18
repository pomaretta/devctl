//! up / env / exec / down / logs, context, shared (project/global) services and config editing
//! (Python lines 762-1342).
#![allow(dead_code)]

use crate::core::*;
use crate::util::*;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};

// ------------------------------------------------------------ local helpers
/// `a.k or None`: the option as a non-empty string
fn sopt(a: &Args, k: &str) -> Option<String> {
    a.s(k).filter(|s| !s.is_empty())
}

/// dict.pop(k, None) keeping the order of the other keys
fn pop(v: &mut Value, k: &str) -> Option<Value> {
    v.as_object_mut().and_then(|m| m.shift_remove(k))
}

/// repr() of a str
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

/// Path(p).name
fn path_name(p: &str) -> String {
    let t = p.trim_end_matches('/');
    let n = t.rsplit('/').next().unwrap_or("");
    if n == "." { String::new() } else { n.to_string() }
}

/// os.execvp: replace this process (stdin/stdout/stderr inherited, exit code is the command's)
fn execvp(args: &[String]) -> ! {
    use std::io::Write;
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    let err = std::process::Command::new(&args[0]).args(&args[1..]).exec();
    die(&format!("{}: {}", args[0], err))
}

fn join_ports(p: &[i64]) -> String {
    p.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",")
}

fn ports_of(v: &Value) -> Vec<i64> {
    match v {
        Value::Array(a) => a.iter().filter_map(|p| p.as_i64()).collect(),
        _ => vec![],
    }
}

fn ctx_of(pairs: &[(&str, String)]) -> Vec<(String, String)> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
}

// =============================================================== up / exec
pub fn cmd_up(a: &Args) {
    need_docker();
    let mut wt = need_wt();
    if let Some(d) = sopt(a, "domain") {
        claim_domain(&mut wt, &normalize_domain(&d));
    } else if !gb(&wt, "domain_claimed") {
        if let Some(l) = gs(&wt, "legacy_domain") {
            say!("domain now includes the owner: {} -> {}", l, gstr(&wt, "domain"));
        }
        let d = gstr(&wt, "domain");
        claim_domain(&mut wt, &d);
    }
    let repo = gstr(&wt, "repo");
    let top = gstr(&wt, "top");
    let profile = sopt(a, "profile");
    let r = resolve(&repo, Some(&top), profile.as_deref(), true, Some(&wt));
    let mut st = load_state();
    {
        let e = entry(&mut st, &top);
        if let Some(p) = &profile {
            set(e, "profile", strv(p));
        }
        set(e, "last_up", strv(now_iso()));
    }
    save_state(&st);
    let pod = gstr(&wt, "pod");
    let domain = gstr(&wt, "domain");
    let active = glist(&r, "active");
    let shared_used: Vec<String> = active
        .iter()
        .filter(|n| matches!(gstr(&r["services"][n.as_str()], "scope").as_str(), "project" | "global"))
        .map(|n| gstr(&r["endpoints"][n.as_str()], "host"))
        .collect();
    for old in out(&[
        "docker", "ps", "-a", "--filter", "label=devctl.kind=pod",
        "--filter", &format!("label=devctl.dir={top}"), "--format", "{{.Names}}",
    ])
    .split_whitespace()
    {
        if old != pod {
            say!("replacing pod {} -> {} (names now include the owner)", old, pod);
            pod_down(old);
        }
    }
    let mut plb = base_labels(Some(&wt), "pod", &[("domain", domain.clone())]);
    plb.insert("dev.orbstack.domains".into(), strv(&domain));
    for d in &shared_used {
        // who uses which shared service, for `project ls` / the UI
        plb.insert(format!("devctl.uses-{d}"), strv("1"));
    }
    let pinfo = inspect(&pod);
    if let Some(pi) = &pinfo {
        if pi["Config"]["Labels"].get("devctl.domain").and_then(|x| x.as_str()) != Some(domain.as_str()) {
            say!("domain changed: recreating pod and its services");
            pod_down(&pod);
        } else if !truthy(&pi["State"]["Running"]) {
            run(&["docker", "start", &pod], true);
            for m in pod_members(&pod, true) {
                // members that joined the old namespace
                if matches!(gstr(&m, "kind").as_str(), "forward" | "run") {
                    run(&["docker", "restart", &gstr(&m, "name")], false);
                }
            }
        }
    }
    let st_pod = ensure(
        &pod,
        POD_IMAGE,
        &strs(&["--hostname", &domain, "--restart", "no"]),
        &strs(&["sleep", "infinity"]),
        &plb,
    );
    if st_pod == "recreated" {
        // namespace replaced: drop members that joined the old one
        for m in pod_members(&pod, true) {
            if matches!(gstr(&m, "kind").as_str(), "forward" | "run") {
                run(&["docker", "rm", "-f", &gstr(&m, "name")], false);
            }
        }
    }
    let mut wanted: HashSet<String> = HashSet::new();
    wanted.insert(pod.clone());
    let mut report: Vec<(String, String, String, Vec<i64>, String, bool)> = Vec::new();
    for n in &active {
        let s = &r["services"][n.as_str()];
        let scope = gstr(s, "scope");
        let host = gstr(&r["endpoints"][n.as_str()], "host");
        let st: String;
        if scope == "worktree" {
            let cname = svc_container(&scope, n, &repo, &pod);
            let ctx = ctx_of(&[
                ("pod", pod.clone()),
                ("worktree", top.clone()),
                ("repo", slug40(&repo)),
                ("wt", slug40(&gstr(&wt, "worktree"))),
                ("service", slug40(n)),
            ]);
            let (args, cmd) = svc_args(s, &ctx, &r);
            let mut lb = base_labels(
                Some(&wt),
                "wt-service",
                &[
                    ("service", n.clone()),
                    ("domain", host.clone()),
                    ("ports", join_ports(&svc_ports(s))),
                    ("desc", s.get("description").map(vstr).unwrap_or_default()),
                ],
            );
            lb.insert("dev.orbstack.domains".into(), strv(&host));
            let mut full = strs(&["--hostname", &host]);
            full.extend(args);
            st = ensure(&cname, &gstr(s, "image"), &full, &cmd, &lb);
            wanted.insert(cname);
        } else if scope == "project" || scope == "global" {
            let (_cname, s2) = ensure_shared(&scope, &repo, n, s, &r);
            st = s2;
        } else {
            st = "external".into();
        }
        if gb(s, "localhost") {
            let rport_src = if scope == "external" { Some(gstr(s, "external")) } else { None };
            // localhost_port: listen on another port inside the pod (e.g. a project's tests
            // expect localhost:4568 for a service that listens on 4566)
            let lport = s.get("localhost_port").filter(|v| truthy(v)).and_then(|_| gi(s, "localhost_port"));
            let sports = svc_ports(s);
            for &port in &sports {
                let rport = match &rport_src {
                    Some(src) => src.rsplit_once(':').and_then(|(_, p)| p.trim().parse().ok()).unwrap_or(port),
                    None => port,
                };
                let listen = match lport {
                    Some(l) if sports.len() == 1 => l,
                    _ => port,
                };
                let fname = format!("{}-fwd-{}-{}", pod, slug(n, 20), listen);
                ensure(
                    &fname,
                    FWD_IMAGE,
                    &strs(&["--network", &format!("container:{pod}")]),
                    &[
                        format!("TCP6-LISTEN:{listen},ipv6only=0,fork,reuseaddr"),
                        format!("TCP:{host}:{rport}"),
                    ],
                    &base_labels(Some(&wt), "forward", &[("service", n.clone()), ("uses", host.clone())]),
                );
                wanted.insert(fname);
            }
        }
        report.push((n.clone(), scope.clone(), host.clone(), svc_ports(s), st, gb(s, "localhost")));
    }
    let mut removed = Vec::new();
    for m in pod_members(&pod, true) {
        let name = gstr(&m, "name");
        if !wanted.contains(&name) && matches!(gstr(&m, "kind").as_str(), "wt-service" | "forward") {
            run(&["docker", "rm", "-f", &name], false);
            removed.push(name);
        }
    }
    say!(
        "{}/{}  pod {}  profile {}",
        repo,
        gstr(&wt, "worktree"),
        domain,
        gs(&r, "profile").unwrap_or_else(|| "(all project services)".into())
    );
    for (n, scope, host, ports, st, lh) in &report {
        let p = join_ports(ports);
        let p = if p.is_empty() { "-".to_string() } else { p };
        say!("  {:<14} {:<9} {}:{:<6} {}{}", n, scope, host, p, st, if *lh { "  (+ localhost)" } else { "" });
    }
    for x in &removed {
        say!("  removed {} (not in profile any more)", x);
    }
    if report.is_empty() {
        say!("  no services configured: devctl service add NAME --image IMG --port N");
    } else {
        say!("apps get DEVCTL_<SERVICE>=host:port (see `devctl env`)");
    }
}

pub fn cmd_env(a: &Args) {
    let wt = need_wt();
    let r = resolve(&gstr(&wt, "repo"), Some(&gstr(&wt, "top")), None, false, Some(&wt));
    let env = app_env(&wt, &r);
    if a.b("json") {
        say!("{}", dumps_pretty(&Value::Object(env)));
    } else if a.b("dotenv") {
        say!("{}", env.iter().map(|(k, v)| format!("{}={}", k, vstr(v))).collect::<Vec<_>>().join("\n"));
    } else {
        say!(
            "{}",
            env.iter().map(|(k, v)| format!("export {}={}", k, shlex_quote(&vstr(v)))).collect::<Vec<_>>().join("\n")
        );
    }
}

pub fn cmd_exec(a: &Args) {
    need_docker();
    let mut wt = need_wt();
    let mut cmd = a.list("cmd");
    if cmd.first().map(|c| c == "--").unwrap_or(false) {
        cmd.remove(0);
    }
    if cmd.is_empty() {
        die("usage: devctl exec [-d] [--name N] -- CMD...");
    }
    let pi = inspect(&gstr(&wt, "pod"));
    if pi.as_ref().map(|p| !truthy(&p["State"]["Running"])).unwrap_or(true) {
        cmd_up(&Args::from_pairs(&[("domain", Value::Null), ("profile", Value::Null)]));
        wt = need_wt();
    }
    let top = gstr(&wt, "top");
    let pod = gstr(&wt, "pod");
    let domain = gstr(&wt, "domain");
    let r = resolve(&gstr(&wt, "repo"), Some(&top), None, true, Some(&wt));
    let image = sopt(a, "image").unwrap_or_else(|| gstr(&r, "exec_image"));
    let mut env: Vec<String> = Vec::new();
    for (k, v) in app_env(&wt, &r) {
        env.push("-e".into());
        env.push(format!("{}={}", k, vstr(&v)));
    }
    for f in glist(&r, "env_files") {
        let p = Path::new(&top).join(&f);
        if p.exists() {
            env.push("--env-file".into());
            env.push(ps(&p));
        }
    }
    let ctx = ctx_of(&[("pod", pod.clone()), ("worktree", top.clone()), ("repo", slug40(&gstr(&wt, "repo")))]);
    let mut mounts = strs(&["-v", &format!("{top}:{top}")]);
    for v in glist(&r, "volumes") {
        mounts.push("-v".into());
        mounts.push(subst(&v, &ctx));
    }
    let mut base = strs(&["--network", &format!("container:{pod}")]);
    base.extend(mounts);
    base.push("-w".into());
    base.push(ps(&cwd()));
    base.extend(env);
    if a.b("detach") {
        let short = sopt(a, "name").unwrap_or_else(|| path_name(&cmd[0]));
        let name = format!("{}-run-{}", pod, slug(&short, 16));
        if inspect(&name).is_some() {
            die(&format!("{name} already exists: devctl stop container:{name}, or pass --name"));
        }
        let lb = base_labels(
            Some(&wt),
            "run",
            &[
                ("cmd", shlex_join(&cmd).chars().take(200).collect()),
                ("domain", domain.clone()),
                ("desc", sopt(a, "desc").unwrap_or_default()),
            ],
        );
        let mut c = strs(&["docker", "run", "-d", "--name", &name]);
        c.extend(base);
        c.extend(labels_args(&lb));
        c.push(image);
        c.extend(cmd.iter().cloned());
        let r2 = run(&c, false);
        if r2.code != 0 {
            die(r2.stderr.trim());
        }
        say!("started {}: reachable at http://{}:<port>", name, domain);
        say!("  logs: devctl logs {}    stop: devctl stop container:{}", short, name);
    } else {
        let tty = if isatty(0) && isatty(1) { "-it" } else { "-i" };
        let mut c = strs(&["docker", "run", "--rm", tty]);
        c.extend(base);
        c.extend(labels_args(&base_labels(Some(&wt), "run", &[])));
        c.push(image);
        c.extend(cmd);
        execvp(&c);
    }
}

pub fn cmd_down(a: &Args) {
    let wt = need_wt();
    let n = pod_down(&gstr(&wt, "pod"));
    say!(
        "removed {} and its worktree services ({} containers). Project/global services keep running: devctl project ls",
        gstr(&wt, "domain"),
        n
    );
    // the name is free again unless asked to keep it
    if gb(&wt, "domain_claimed") && !a.b("keep_domain") {
        let mut st = load_state();
        if let Some(m) = st.get_mut(gstr(&wt, "top").as_str()).and_then(|e| e.as_object_mut()) {
            m.shift_remove("domain");
            m.shift_remove("branch");
            m.shift_remove("claimed_at");
        }
        save_state(&st);
        say!("released {} (keep it next time with --keep-domain)", gstr(&wt, "domain"));
    }
}

pub fn cmd_logs(a: &Args) {
    let wt = worktree_info(None);
    let name = a.s("target").unwrap_or_default();
    let mut cands = vec![name.clone()];
    if let Some(wt) = &wt {
        let pod = gstr(wt, "pod");
        cands.push(format!("{}-{}", pod, slug(&name, 24)));
        cands.push(format!("{}-run-{}", pod, slug(&name, 16)));
        cands.push(svc_container("project", &name, &gstr(wt, "repo"), ""));
    }
    cands.push(svc_container("global", &name, "", ""));
    for c in &cands {
        if inspect(c).is_some() {
            let mut args = strs(&["docker", "logs"]);
            if a.b("follow") {
                args.push("-f".into());
            }
            args.push("--tail".into());
            args.push(vstr(&a.v("tail")));
            args.push(c.clone());
            execvp(&args);
        }
    }
    die(&format!("no container for {}", py_repr(&name)));
}

// ================================================================ context
pub fn describe(wt: &Value, r: &Value) -> Value {
    let running: HashSet<String> = if docker_ok() {
        out(&["docker", "ps", "--format", "{{.Names}}"]).split_whitespace().map(String::from).collect()
    } else {
        HashSet::new()
    };
    let active = glist(r, "active");
    let repo = gstr(wt, "repo");
    let pod = gstr(wt, "pod");
    let mut svcs = Vec::new();
    for (n, s) in gmap(r, "services") {
        let scope = gstr(&s, "scope");
        let cname = if scope == "external" { None } else { Some(svc_container(&scope, &n, &repo, &pod)) };
        let ep = &r["endpoints"][n.as_str()];
        let host = gstr(ep, "host");
        let endpoint = if truthy(&gv(ep, "port")) { format!("{}:{}", host, vstr(&ep["port"])) } else { host.clone() };
        svcs.push(json!({
            "name": n, "scope": scope, "active": active.contains(&n), "image": gv(&s, "image"),
            "domain": gv(ep, "host"), "ports": gv(ep, "ports"), "defined_in": gv(&s, "_from"),
            "container": cname, "running": cname.as_ref().map(|c| running.contains(c)),
            "endpoint": endpoint,
            "env_var": format!("DEVCTL_{}", envname(&n)), "localhost": gb(&s, "localhost"),
            "persistent": gb(&s, "persistent"),
        }));
    }
    let runs: Vec<String> = if docker_ok() {
        pod_members(&pod, false).iter().filter(|m| gstr(m, "kind") == "run").map(|m| gstr(m, "name")).collect()
    } else {
        vec![]
    };
    let mut profiles = Map::new();
    for (k, v) in gmap(r, "profiles") {
        profiles.insert(k, v.get("services").cloned().unwrap_or_else(|| json!([])));
    }
    json!({
        "project": gv(wt, "repo"), "worktree": gv(wt, "worktree"), "path": gv(wt, "top"),
        "kind": gv(wt, "kind"), "git": gv(wt, "git"),
        "pod": pod, "pod_running": running.contains(&pod),
        "domain": gv(wt, "domain"), "domain_claimed": gv(wt, "domain_claimed"),
        "profile": gv(r, "profile"), "profiles": profiles,
        "exec_image": gv(r, "exec_image"), "env": app_env(wt, r), "services": svcs,
        "background_runs": runs, "config_files": gv(r, "files"), "config_exists": gv(r, "files_exist"),
        "problems": gv(r, "problems"),
    })
}

pub fn cmd_context(a: &Args) {
    let wt = need_wt();
    let d = describe(&wt, &resolve(&gstr(&wt, "repo"), Some(&gstr(&wt, "top")), None, false, Some(&wt)));
    if a.b("json") {
        say!("{}", dumps_pretty(&d));
        return;
    }
    say!("project {}   workspace {} ({})   {}", vstr(&d["project"]), vstr(&d["worktree"]), vstr(&d["kind"]), vstr(&d["path"]));
    say!(
        "domain  {}{}   pod {}",
        vstr(&d["domain"]),
        if gb(&d, "domain_claimed") { "" } else { "  (default, not claimed yet)" },
        if gb(&d, "pod_running") { "running" } else { "not running" }
    );
    let profs: Vec<String> = gmap(&d, "profiles").keys().cloned().collect();
    say!(
        "profile {}{}",
        gs(&d, "profile").unwrap_or_else(|| "(none: all project services)".into()),
        if profs.is_empty() { String::new() } else { format!("   available: {}", profs.join(", ")) }
    );
    say!("exec    {}", vstr(&d["exec_image"]));
    let services = garr(&d, "services");
    if !services.is_empty() {
        say!("services (* active here):");
        for s in &services {
            let state = match &s["running"] {
                Value::Null => "ext",
                v if truthy(v) => "up",
                _ => "down",
            };
            say!(
                " {} {:<14} {:<9} {:<5} {:<40} ${}{}",
                if gb(s, "active") { "*" } else { " " },
                gstr(s, "name"),
                gstr(s, "scope"),
                state,
                gstr(s, "endpoint"),
                gstr(s, "env_var"),
                if gb(s, "localhost") { "  +localhost" } else { "" }
            );
        }
    } else {
        say!("services: none configured");
    }
    let runs = glist(&d, "background_runs");
    if !runs.is_empty() {
        say!("background: {}", runs.join(", "));
    }
    for k in ["global", "project", "worktree"] {
        if truthy(&d["config_exists"][k]) {
            say!("config  {}: {}", k, vstr(&d["config_files"][k]));
        }
    }
    for p in glist(&d, "problems") {
        say!("PROBLEM {}", p);
    }
}

// ======================================================= project / global
/// (services of that scope, the resolved config)
pub fn shared_services(scope: &str, repo: Option<&str>) -> (Value, Value) {
    let r = resolve(repo.unwrap_or(""), None, None, false, None);
    let mut m = Map::new();
    for (n, s) in gmap(&r, "services") {
        if gstr(&s, "scope") == scope {
            m.insert(n, s);
        }
    }
    (Value::Object(m), r)
}

pub fn shared_rows(scope: &str, repo: Option<&str>) -> Vec<Value> {
    let mut args = strs(&["docker", "ps", "-a", "--filter", &format!("label=devctl.kind={scope}-service")]);
    if let Some(rp) = repo.filter(|r| !r.is_empty()) {
        args.push("--filter".into());
        args.push(format!("label=devctl.repo={rp}"));
    }
    args.push("--format".into());
    args.push(
        "{{.Names}}\t{{.Label \"devctl.repo\"}}\t{{.Label \"devctl.service\"}}\t\
         {{.State}}\t{{.Label \"devctl.domain\"}}\t{{.Label \"devctl.persistent\"}}\t\
         {{.Label \"devctl.ports\"}}"
            .into(),
    );
    let mut rows = Vec::new();
    for line in out(&args).lines() {
        let p: Vec<&str> = line.split('\t').collect();
        if p.len() != 7 {
            continue;
        }
        let (n, rp, svc, st, dom, pers, ports) = (p[0], p[1], p[2], p[3], p[4], p[5], p[6]);
        let ports: Vec<i64> = ports.split(',').filter(|x| !x.is_empty()).filter_map(|x| x.trim().parse().ok()).collect();
        rows.push(json!({"container": n, "project": if rp.is_empty() { Value::Null } else { strv(rp) },
                         "service": svc, "state": st,
                         "domain": dom, "ports": ports,
                         "persistent": pers == "true", "used_by": users_of(dom)}));
    }
    rows
}

static RX_PROJECT_NAME: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"^[A-Za-z0-9._-]+$").unwrap());

/// devctl project create|paths|delete NAME [--path P]... ; true when handled.
pub fn cmd_project_admin(a: &Args) -> bool {
    let action = a.s("action").unwrap_or_default();
    if !matches!(action.as_str(), "create" | "paths" | "delete") {
        return false;
    }
    let services = a.list("services");
    if services.is_empty() {
        die(&format!("usage: devctl project {action} NAME [--path DIR]..."));
    }
    let name = &services[0];
    if !RX_PROJECT_NAME.is_match(name) {
        die("project names: letters, digits, '.', '_' and '-'");
    }
    let f = project_file(name);
    if action == "delete" {
        if !f.exists() {
            die(&format!("no project {name}"));
        }
        if !a.b("force") {
            die(&format!("this deletes {} (services, profiles, paths). Add --force to confirm.", f.display()));
        }
        let _ = std::fs::remove_file(&f);
        say!("deleted project config {}", f.display());
        return true;
    }
    let mut d = read_toml(&f);
    if !f.exists() {
        set(&mut d, "created_by", strv(author()));
        set(&mut d, "created_at", strv(now_iso()));
    }
    if a.b("domains") {
        set(&mut d, "domains", a.v("domains"));
    }
    let owner = a.v("owner");
    if !owner.is_null() {
        if truthy(&owner) {
            set(&mut d, "owner", owner);
        } else {
            pop(&mut d, "owner");
        }
        owner_cache_clear();
    }
    if action == "create" && f.exists() && a.list("path").is_empty() && a.v("desc").is_null() && !a.b("domains") {
        say!("project {} already exists: {}", name, f.display());
        return true;
    }
    let mut paths: Vec<String> = glist(&d, "paths");
    for pth in a.list("path") {
        let rp = ps(&resolve_path(&expanduser(&pth)));
        if !Path::new(&rp).is_dir() {
            die(&format!("{pth} is not a folder"));
        }
        if !paths.contains(&rp) {
            paths.push(rp);
        }
    }
    for pth in a.list("remove_path") {
        let rp = ps(&resolve_path(&expanduser(&pth)));
        paths.retain(|x| *x != rp);
    }
    if !paths.is_empty() {
        set(&mut d, "paths", json!(paths));
    } else {
        pop(&mut d, "paths");
    }
    if let Some(desc) = a.s("desc") {
        set(&mut d, "description", strv(desc));
    }
    write_toml(&f, &d);
    say!(
        "project {}: {}{}",
        name,
        f.display(),
        if !paths.is_empty() {
            format!("\n  folders: {}", paths.join(", "))
        } else {
            "\n  no folders yet (add: --path DIR)".to_string()
        }
    );
    true
}

pub fn cmd_shared(a: &Args, scope: &str) {
    if scope == "project" && cmd_project_admin(a) {
        return;
    }
    need_docker();
    let mut repo: Option<String> = None;
    if scope == "project" {
        repo = Some(
            sopt(a, "repo")
                .or_else(|| worktree_info(None).and_then(|w| gs(&w, "repo")))
                .unwrap_or_else(|| die("use --repo NAME")),
        );
    }
    let repo_s = repo.clone().unwrap_or_default();
    let action = a.s("action").unwrap_or_default();
    if action == "ls" {
        let mut rows = shared_rows(scope, if a.b("all") { None } else { repo.as_deref() });
        let (svcs, _) = shared_services(scope, repo.as_deref());
        let have: HashSet<String> = rows
            .iter()
            .filter(|x| x["project"].is_null() || x["project"].as_str() == repo.as_deref())
            .map(|x| gstr(x, "service"))
            .collect();
        for (n, s) in svcs.as_object().cloned().unwrap_or_default() {
            if have.contains(&n) {
                continue;
            }
            rows.push(json!({"container": svc_container(scope, &n, &repo_s, ""), "project": repo,
                             "service": n, "state": "not created",
                             "domain": svc_domain(scope, &n, &repo_s, ""), "ports": svc_ports(&s),
                             "persistent": gb(&s, "persistent"), "used_by": []}));
        }
        if a.b("json") {
            say!("{}", dumps_pretty(&Value::Array(rows)));
        } else if rows.is_empty() {
            say!("no {} services{}", scope, repo.as_ref().map(|r| format!(" for {r}")).unwrap_or_default());
        } else {
            for x in &rows {
                let dp = format!("{}:{}", gstr(x, "domain"), join_ports(&ports_of(&x["ports"])));
                let used = glist(x, "used_by");
                say!(
                    "{:<14} {:<12} {:<40} {}used by: {}",
                    gstr(x, "service"),
                    gstr(x, "state"),
                    dp,
                    if gb(x, "persistent") { "persistent " } else { "" },
                    if used.is_empty() { "nobody".to_string() } else { used.join(", ") }
                );
            }
        }
        return;
    }
    let (svcs, r) = shared_services(scope, repo.as_deref());
    let mut names = a.list("services");
    if names.is_empty() {
        names = svcs.as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
    }
    for n in &names {
        let Some(s) = svcs.get(n.as_str()) else {
            die(&format!("no {}-scoped service {}", scope, py_repr(n)));
        };
        let cname = svc_container(scope, n, &repo_s, "");
        if action == "up" {
            let (_, st) = ensure_shared(scope, &repo_s, n, s, &r);
            say!("{}: {}  {}", n, st, svc_domain(scope, n, &repo_s, ""));
            continue;
        }
        let users = users_of(&svc_domain(scope, n, &repo_s, ""));
        if !users.is_empty() && !a.b("force") {
            say!("{}: still used by {} (add --force)", n, users.join(", "));
            continue;
        }
        if action == "down" {
            run(&["docker", "stop", &cname], false);
            say!("{}: stopped (data kept; `devctl {} rm {}` removes the container)", n, scope, n);
        } else {
            run(&["docker", "rm", "-f", &cname], false);
            say!("{}: removed", n);
        }
    }
}

// ========================================================= config editing
pub fn parse_kv(items: &[String]) -> Value {
    let mut d = Map::new();
    for it in items {
        let Some((k, v)) = it.split_once('=') else {
            die(&format!("expected KEY=VALUE, got {}", py_repr(it)));
        };
        d.insert(k.to_string(), strv(v));
    }
    Value::Object(d)
}

pub fn parse_value(v: &str) -> Value {
    serde_json::from_str::<Value>(v).unwrap_or_else(|_| strv(v))
}

pub fn config_target(a: &Args, scope: Option<&str>) -> PathBuf {
    let to = sopt(a, "to").unwrap_or_else(|| if scope == Some("global") { "global".into() } else { "project".into() });
    if to == "global" {
        return GLOBAL_FILE.clone();
    }
    if to == "worktree" {
        let wt = need_wt();
        if gb(&wt, "git") {
            git_exclude(&gstr(&wt, "top"), &format!("{LOCAL_DIR}/"));
        }
        return ws_local_file(&gstr(&wt, "top"));
    }
    if to == "central" {
        return project_file(&sopt(a, "repo").unwrap_or_else(|| gstr(&need_wt(), "repo")));
    }
    let wt = worktree_info(None);
    let repo = sopt(a, "repo").unwrap_or_else(|| gstr(&wt.clone().unwrap_or_else(need_wt), "repo"));
    let top = wt.as_ref().filter(|w| gstr(w, "repo") == repo).map(|w| gstr(w, "top"));
    let lf = repo_local_file(Some(&repo), top.as_deref());
    if let Some(lf) = lf {
        if lf.parent().map(|p| p.is_dir()).unwrap_or(false) {
            return lf; // the repo was set up with `devctl init`: config lives in its .devctl/
        }
    }
    project_file(&repo)
}

pub fn cmd_service(a: &Args) {
    let action = a.s("action").unwrap_or_default();
    if action == "ls" {
        let wt = worktree_info(None);
        let repo = sopt(a, "repo").unwrap_or_else(|| wt.as_ref().map(|w| gstr(w, "repo")).unwrap_or_default());
        let top = wt.as_ref().and_then(|w| gs(w, "top"));
        let r = resolve(&repo, top.as_deref(), None, false, wt.as_ref());
        let active = glist(&r, "active");
        let mut rows = Vec::new();
        for (n, s) in gmap(&r, "services") {
            let mut m = Map::new();
            m.insert("name".into(), strv(&n));
            if let Value::Object(sm) = &s {
                for (k, v) in sm {
                    m.insert(k.clone(), v.clone());
                }
            }
            m.insert("domain".into(), gv(&r["endpoints"][n.as_str()], "host"));
            m.insert("active".into(), Value::Bool(active.contains(&n)));
            rows.push(Value::Object(m));
        }
        if a.b("json") {
            say!("{}", dumps_pretty(&Value::Array(rows)));
        } else {
            for x in &rows {
                let dp = format!("{}:{}", gstr(x, "domain"), join_ports(&svc_ports(x)));
                say!(
                    "{} {:<14} {:<9} {:<40} {}  ({})",
                    if gb(x, "active") { "*" } else { " " },
                    gstr(x, "name"),
                    gstr(x, "scope"),
                    dp,
                    gs(x, "image").unwrap_or_default(),
                    vstr(&x["_from"])
                );
            }
        }
        return;
    }
    let scope_arg = sopt(a, "scope");
    let path = config_target(a, scope_arg.as_deref());
    let mut d = read_toml(&path);
    entry(&mut d, "services");
    let names = a.list("names");
    if action == "rm" {
        for n in &names {
            let had = pop(entry(&mut d, "services"), n).is_some();
            say!("{}: {}{}", n, if had { "removed from " } else { "not in " }, path.display());
        }
        if let Some(Value::Object(profs)) = d.get_mut("profiles") {
            for (_, pr) in profs.iter_mut() {
                if !pr.is_object() {
                    continue;
                }
                let kept: Vec<Value> = garr(pr, "services")
                    .into_iter()
                    .filter(|x| !x.as_str().map(|s| names.iter().any(|n| n == s)).unwrap_or(false))
                    .collect();
                set(pr, "services", Value::Array(kept));
            }
        }
        write_toml(&path, &d);
        return;
    }
    if names.len() != 1 {
        die("service add takes one NAME");
    }
    let n = &names[0];
    let svcs = entry(&mut d, "services");
    let existed = svcs.get(n.as_str()).is_some();
    let mut s = svcs.get(n.as_str()).cloned().unwrap_or_else(obj);
    let mut upd = Map::new();
    if let Some(img) = sopt(a, "image") {
        upd.insert("image".into(), strv(img));
    }
    if let Some(sc) = &scope_arg {
        upd.insert("scope".into(), strv(sc));
    }
    let port = garr(&Value::Object(a.0.clone()), "port");
    if !port.is_empty() {
        pop(&mut s, "port");
        pop(&mut s, "ports");
        if port.len() == 1 {
            upd.insert("port".into(), port[0].clone());
        } else {
            upd.insert("ports".into(), Value::Array(port));
        }
    }
    let env_items = a.list("env");
    if !env_items.is_empty() {
        let cur = s.get("env").cloned().unwrap_or_else(obj);
        upd.insert("env".into(), deep_merge(&cur, &parse_kv(&env_items)));
    }
    let vol = garr(&Value::Object(a.0.clone()), "volume");
    if !vol.is_empty() {
        let mut vols: Vec<Value> = Vec::new();
        for v in garr(&s, "volumes").into_iter().chain(vol) {
            if !vols.contains(&v) {
                vols.push(v);
            }
        }
        upd.insert("volumes".into(), Value::Array(vols));
    }
    if let Some(c) = a.s("command") {
        upd.insert("command".into(), strv(c));
    }
    if let Some(ext) = sopt(a, "external") {
        upd.insert("external".into(), strv(ext));
        upd.insert("scope".into(), strv("external"));
    }
    if let Some(desc) = a.s("desc") {
        upd.insert("description".into(), strv(desc));
    }
    for k in ["persistent", "localhost"] {
        let v = a.v(k);
        if !v.is_null() {
            upd.insert(k.into(), v);
        }
    }
    let s = deep_merge(&s, &Value::Object(upd));
    if gs(&s, "scope").unwrap_or_else(|| "worktree".into()) != "external" && !gb(&s, "image") {
        die("--image is required");
    }
    if s.get("scope").and_then(|x| x.as_str()) == Some("global") && path != *GLOBAL_FILE {
        die("global services live in the global config: add --to global");
    }
    set(entry(&mut d, "services"), n, s.clone());
    write_toml(&path, &d);
    say!("{}: {} in {}\n  {}", n, if existed { "updated" } else { "added" }, path.display(), _tval(&s));
}

pub fn cmd_profile(a: &Args) {
    let action = a.s("action").unwrap_or_default();
    let name = a.s("name");
    if action == "ls" {
        let wt = worktree_info(None);
        let repo = sopt(a, "repo").unwrap_or_else(|| wt.as_ref().map(|w| gstr(w, "repo")).unwrap_or_default());
        let top = wt.as_ref().and_then(|w| gs(w, "top"));
        let r = resolve(&repo, top.as_deref(), None, false, None);
        let cur = gs(&r, "profile");
        let profiles = gmap(&r, "profiles");
        for (n, p) in &profiles {
            let env_keys: Vec<String> = match p.get("env") {
                Some(Value::Object(m)) => m.keys().cloned().collect(),
                Some(v) => list_str(v),
                None => vec![],
            };
            say!(
                "{} {:<14} {}{}",
                if cur.as_deref() == Some(n.as_str()) { "*" } else { " " },
                n,
                glist(p, "services").join(", "),
                if gb(p, "env") { format!("   env: {}", env_keys.join(", ")) } else { String::new() }
            );
        }
        if profiles.is_empty() {
            say!("no profiles: all project services are active");
        }
        return;
    }
    if action == "use" {
        let wt = need_wt();
        let top = gstr(&wt, "top");
        let mut st = load_state();
        {
            let e = entry(&mut st, &top);
            match name.as_deref() {
                None | Some("none") | Some("-") => {
                    pop(e, "profile");
                }
                Some(nm) => {
                    resolve(&gstr(&wt, "repo"), Some(&top), Some(nm), true, None); // validates
                    set(e, "profile", strv(nm));
                }
            }
        }
        save_state(&st);
        say!(
            "{}: profile {}",
            gstr(&wt, "worktree"),
            name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| "none".into())
        );
        if inspect(&gstr(&wt, "pod")).is_some() {
            cmd_up(&Args::from_pairs(&[("domain", Value::Null), ("profile", Value::Null)]));
        }
        return;
    }
    let Some(name) = name.filter(|n| !n.is_empty()) else {
        die(&format!("usage: devctl profile {action} NAME"));
    };
    let path = config_target(a, None);
    let mut d = read_toml(&path);
    entry(&mut d, "profiles");
    if action == "rm" {
        pop(entry(&mut d, "profiles"), &name);
        if d.get("default_profile").and_then(|x| x.as_str()) == Some(name.as_str()) {
            pop(&mut d, "default_profile");
        }
        write_toml(&path, &d);
        say!("profile {} removed from {}", name, path.display());
        return;
    }
    let mut p = entry(&mut d, "profiles").get(name.as_str()).cloned().unwrap_or_else(obj);
    if let Some(sv) = a.s("services") {
        let list: Vec<Value> = sv.split(',').filter(|x| !x.is_empty()).map(strv).collect();
        set(&mut p, "services", Value::Array(list));
    }
    let env_items = a.list("env");
    if !env_items.is_empty() {
        let cur = p.get("env").cloned().unwrap_or_else(obj);
        set(&mut p, "env", deep_merge(&cur, &parse_kv(&env_items)));
    }
    if let Some(ei) = sopt(a, "exec_image") {
        set(&mut p, "exec_image", strv(ei));
    }
    set(entry(&mut d, "profiles"), &name, p.clone());
    if a.b("default") {
        set(&mut d, "default_profile", strv(&name));
    }
    write_toml(&path, &d);
    say!("profile {} saved in {}: {}", name, path.display(), _tval(&p));
}

pub fn cmd_set(a: &Args) {
    let path = config_target(a, None);
    let mut d = read_toml(&path);
    let key = a.s("key").unwrap_or_default();
    let keys: Vec<&str> = key.split('.').collect();
    let last = keys[keys.len() - 1];
    let msg;
    {
        let mut cur: &mut Value = &mut d;
        for k in &keys[..keys.len() - 1] {
            cur = cur.as_object_mut().unwrap().entry(k.to_string()).or_insert_with(obj);
            if !cur.is_object() {
                die(&format!("{key}: {k} is not a table"));
            }
        }
        if a.s("action").as_deref() == Some("unset") {
            pop(cur, last);
            msg = format!("unset {} in {}", key, path.display());
        } else {
            if SETTINGS().get(keys[0]).is_some() && path != *GLOBAL_FILE {
                die(&format!("{} is a global setting: add --to global", keys[0]));
            }
            let v = parse_value(&a.s("value").unwrap_or_default());
            let shown = _tval(&v);
            set(cur, last, v);
            msg = format!("{} = {}   ({})", key, shown, path.display());
        }
    }
    say!("{}", msg);
    write_toml(&path, &d);
}

pub fn cmd_config(a: &Args) {
    let wt = worktree_info(None);
    let action = a.s("action").unwrap_or_else(|| "show".into());
    if action == "path" && a.b("json") {
        say!(
            "{}",
            dumps_pretty(&json!({"config": ps(&CONFIG_DIR), "data": ps(&DATA_DIR), "state": ps(&STATE_DIR),
                                 "global": ps(&GLOBAL_FILE), "notes": ps(&NOTES), "assignments": ps(&ASSIGN),
                                 "history": ps(&STATE_DIR.join("history.jsonl")), "domains": ps(&WT_STATE)}))
        );
        return;
    }
    if action == "path" {
        say!("global   {}", GLOBAL_FILE.display());
        let arepo = sopt(a, "repo");
        if wt.is_some() || arepo.is_some() {
            let repo = arepo.unwrap_or_else(|| gstr(wt.as_ref().unwrap(), "repo"));
            say!("project  {}   (metadata, central)", project_file(&repo).display());
            let top = wt.as_ref().map(|w| gstr(w, "top"));
            if let Some(lf) = repo_local_file(Some(&repo), top.as_deref()) {
                say!("repo     {}{}", lf.display(), if lf.exists() { "" } else { "   (none: devctl init)" });
            }
        }
        if let Some(w) = &wt {
            say!("workspace {}", ws_local_file(&gstr(w, "top")).display());
        }
        say!("domains  {}", WT_STATE.display());
        say!();
        say!(
            "config   {}/   settings and projects (you/agents edit)   [DEVCTL_HOME > XDG_CONFIG_HOME]",
            CONFIG_DIR.display()
        );
        say!("data     {}/   notes, assignments (keep, back up)   [DEVCTL_DATA > XDG_DATA_HOME]", DATA_DIR.display());
        say!(
            "state    {}/   domain claims, report history (rebuildable)   [DEVCTL_STATE > XDG_STATE_HOME]",
            STATE_DIR.display()
        );
        return;
    }
    if action == "projects" {
        let mut names: Vec<String> = glob_toml(&PROJECTS_DIR)
            .iter()
            .filter(|p| !p.file_name().map(|n| n.to_string_lossy().starts_with('.')).unwrap_or(true))
            .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .collect();
        names.sort();
        for n in &names {
            let r = resolve(n, None, None, false, None);
            let svcs: Vec<String> = gmap(&r, "services")
                .iter()
                .filter(|(_, s)| gstr(s, "_from") != "global")
                .map(|(k, _)| k.clone())
                .collect();
            let profs: Vec<String> = gmap(&r, "profiles").keys().cloned().collect();
            say!(
                "{:<28} services: {}   profiles: {}",
                n,
                if svcs.is_empty() { "-".to_string() } else { svcs.join(", ") },
                if profs.is_empty() { "-".to_string() } else { profs.join(", ") }
            );
        }
        if names.is_empty() {
            say!("no project configs yet");
        }
        return;
    }
    let repo = sopt(a, "repo").unwrap_or_else(|| wt.as_ref().map(|w| gstr(w, "repo")).unwrap_or_default());
    let top: Option<String> = wt.as_ref().filter(|w| gstr(w, "repo") == repo).and_then(|w| gs(w, "top"));
    let legacy = top.as_ref().map(|t| Path::new(t).join(LOCAL_FILE)).filter(|p| p.exists());
    let files: Vec<(&str, Option<PathBuf>)> = vec![
        ("global", Some(GLOBAL_FILE.clone())),
        ("project", if repo.is_empty() { None } else { Some(project_file(&repo)) }),
        ("repo", repo_local_file(Some(&repo), top.as_deref())),
        ("workspace", top.as_deref().map(ws_local_file)),
        ("workspace (legacy)", legacy),
    ];
    if a.b("json") {
        let mut m = Map::new();
        for (k, p) in &files {
            m.insert(k.to_string(), p.as_ref().map(|p| read_toml(p)).unwrap_or_else(obj));
        }
        say!("{}", dumps_pretty(&Value::Object(m)));
        return;
    }
    for (k, p) in &files {
        if let Some(p) = p {
            say!("# ---- {}: {}{}", k, p.display(), if p.exists() { "" } else { " (none)" });
            if p.exists() {
                say!("{}\n", std::fs::read_to_string(p).unwrap_or_default().trim());
            }
        }
    }
}
