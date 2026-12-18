//! Workspaces, owners, domains, the config model (resolve) and containers.
#![allow(dead_code)]

use crate::util::*;
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

pub fn pod_name(repo: &str, wt: &str, owner: Option<&str>) -> String {
    match owner {
        Some(o) if !o.is_empty() => format!("dc-{}-{}-{}", slug(o, 16), slug(repo, 24), slug(wt, 30)),
        _ => format!("dc-{}-{}", slug(repo, 24), slug(wt, 30)),
    }
}

/// the pre-owner default (<workspace>.local); claims equal to it are migrated on `up`.
pub fn legacy_domain(wt: &str) -> String {
    slug(wt, 50) + SUFFIX
}

static _OWNER: LazyLock<Mutex<HashMap<(String, String), Option<String>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

static RX_ORG: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"[:/]([^/:]+)/[^/]+?(?:\.git)?$").unwrap());

/// _OWNER.clear()
pub fn owner_cache_clear() {
    _OWNER.lock().unwrap().clear();
}

pub fn _remote_org(path: &Path) -> Option<String> {
    let url = out(&["git", "-C", &ps(path), "remote", "get-url", "origin"]);
    RX_ORG.captures(url.trim()).map(|c| c[1].to_string())
}

/// the folder right under a source root: ~/Documents/src/acme/api -> acme.
pub fn owner_from_path(path: Option<&str>) -> Option<String> {
    let p = path.filter(|p| !p.is_empty())?;
    let p = ps(&PathBuf::from(p));
    for root in src_roots() {
        if let Some(rest) = p.strip_prefix(&(root.clone() + "/")) {
            let parts: Vec<&str> = rest.split('/').collect();
            if parts.len() >= 2 {
                return Some(parts[0].to_string());
            }
        }
    }
    None
}

/// owner (org/user) of a project: `owner = "…"` in its project file or .devctl.toml >
/// the folder under your source root > the git remote's org. None: no owner level.
pub fn project_owner(repo: Option<&str>, path: Option<&str>) -> Option<String> {
    let repo = repo.filter(|r| !r.is_empty())?;
    let key = (repo.to_string(), path.unwrap_or("").to_string());
    if let Some(v) = _OWNER.lock().unwrap().get(&key) {
        return v.clone();
    }
    let pf = project_file(repo);
    let mut o = if pf.exists() { gs(&read_toml(&pf), "owner") } else { None };
    if o.is_none() {
        if let Some(path) = path.filter(|p| !p.is_empty()) {
            o = gs(&read_workspace(Some(path)), "owner").or_else(|| owner_from_path(Some(path)));
            if o.is_none() && Path::new(path).is_dir() {
                o = _remote_org(Path::new(path));
            }
        }
    }
    if o.is_none() {
        // find the project on disk: workspaces we know of, its folders, then <root>/<owner>/<repo>
        let mut known: Vec<String> = Vec::new();
        if let Value::Object(st) = load_state() {
            for (t, v) in st {
                if gs(&v, "repo").as_deref() == Some(repo) {
                    known.push(t);
                }
            }
        }
        if pf.exists() {
            known.extend(glist(&read_toml(&pf), "paths"));
        }
        for t in known {
            o = owner_from_path(Some(&t)).or_else(|| {
                if Path::new(&t).is_dir() { _remote_org(Path::new(&t)) } else { None }
            });
            if o.is_some() {
                break;
            }
        }
    }
    if o.is_none() {
        for root in src_roots() {
            let mut hits: Vec<PathBuf> = std::fs::read_dir(&root)
                .map(|rd| {
                    rd.filter_map(|e| e.ok())
                        .map(|e| e.path().join(repo))
                        .filter(|p| p.exists())
                        .collect()
                })
                .unwrap_or_default();
            hits.sort();
            if hits.len() == 1 && hits[0].is_dir() {
                o = hits[0].parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
                break;
            }
        }
    }
    let o = o.map(|o| slug(&o, 30));
    _OWNER.lock().unwrap().insert(key, o.clone());
    o
}

/// the project's namespace: <project>.<owner>.local (or <project>.local without an owner).
/// `owner`: None = look it up; Some("") = no owner level.
pub fn project_ns(repo: &str, owner: Option<&str>) -> String {
    let owner = match owner {
        Some(o) => Some(o.to_string()),
        None => project_owner(Some(repo), None),
    };
    match owner.filter(|o| !o.is_empty()) {
        Some(o) => format!("{}.{}{}", slug40(repo), o, SUFFIX),
        None => format!("{}{}", slug40(repo), SUFFIX),
    }
}

/// <workspace>.<project>.<owner>.local; a main checkout is main.<project>.<owner>.local.
pub fn default_domain(wt: &str, repo: Option<&str>, owner: Option<&str>) -> String {
    match repo.filter(|r| !r.is_empty()) {
        None => legacy_domain(wt),
        Some(r) => format!("{}.{}", slug(wt, 50), project_ns(r, owner)),
    }
}

/// (worktree top, main checkout) of the git repo a folder is in
pub fn _git_top(path: &Path) -> Option<(String, PathBuf)> {
    let p = ps(path);
    let top = out(&["git", "-C", &p, "rev-parse", "--show-toplevel"]).trim().to_string();
    if top.is_empty() {
        return None;
    }
    let common =
        out(&["git", "-C", &p, "rev-parse", "--path-format=absolute", "--git-common-dir"]).trim().to_string();
    let main = if common.ends_with("/.git") {
        PathBuf::from(&common).parent().map(|x| x.to_path_buf()).unwrap_or_else(|| PathBuf::from(&top))
    } else {
        PathBuf::from(&top)
    };
    Some((top, main))
}

fn parents(p: &Path) -> Vec<PathBuf> {
    p.ancestors().skip(1).map(|x| x.to_path_buf()).collect()
}

/// The workspace for a folder: a git worktree, a folder marked with .devctl.toml,
/// a folder claimed earlier with `devctl up`, or else the folder itself.
/// The deepest candidate wins, so a marked sub-folder of a repo is its own workspace.
pub fn worktree_info(path: Option<&Path>) -> Option<Value> {
    let path = resolve_path(&path.map(|p| p.to_path_buf()).unwrap_or_else(cwd));
    let root_fs = PathBuf::from("/");
    if path == *HOME || path == root_fs {
        return None;
    }
    let st_all = load_state();
    let mut cands: Vec<(PathBuf, &str)> = Vec::new();
    let g = _git_top(&path);
    if let Some((top, _)) = &g {
        cands.push((resolve_path(Path::new(top)), "git"));
    }
    let mut chain = vec![path.clone()];
    chain.extend(parents(&path));
    for d in chain {
        if d == *HOME || d == root_fs {
            break;
        }
        if d.join(LOCAL_FILE).is_file() || d.join(LOCAL_DIR).is_dir() {
            cands.push((d, "marked"));
            break;
        }
    }
    if let Value::Object(m) = &st_all {
        for t in m.keys() {
            let tp = PathBuf::from(t);
            if path == tp || path.starts_with(&tp) {
                cands.push((tp, "claimed"));
            }
        }
    }
    if cands.is_empty() {
        cands.push((path.clone(), "folder"));
    }
    // max by depth; the first of equal depth wins (Python max keeps the first)
    let mut best = 0;
    for (i, c) in cands.iter().enumerate() {
        if c.0.components().count() > cands[best].0.components().count() {
            best = i;
        }
    }
    let root = cands[best].0.clone();
    let top = ps(&root);
    let st = st_all.get(&top).cloned().unwrap_or_else(obj);
    let local = read_workspace(Some(&top));
    let (repo, wt, wkind, owner, dflt, legacy);
    if g.as_ref().map(|(t, _)| resolve_path(Path::new(t)) == root).unwrap_or(false) {
        let repo_root = g.as_ref().unwrap().1.clone();
        repo = gs(&local, "project")
            .unwrap_or_else(|| repo_root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        let is_main = root == resolve_path(&repo_root);
        wt = if is_main { "main".to_string() } else { root.file_name().unwrap().to_string_lossy().into_owned() };
        wkind = if is_main { "git-main" } else { "git-worktree" };
        owner = gs(&local, "owner").or_else(|| project_owner(Some(&repo), Some(&ps(&repo_root))));
        dflt = default_domain(&wt, Some(&repo), owner.as_deref());
        legacy = legacy_domain(&if is_main { format!("{repo}-main") } else { wt.clone() });
    } else {
        let mut proj_paths: HashMap<PathBuf, String> = HashMap::new();
        for f in glob_toml(&PROJECTS_DIR) {
            let stem = f.file_stem().unwrap().to_string_lossy().into_owned();
            for pp in glist(&read_toml(&f), "paths") {
                proj_paths.insert(resolve_path(&expanduser(&pp)), stem.clone());
            }
        }
        let mut chain = vec![root.clone()];
        chain.extend(parents(&root));
        let owner_proj = chain.iter().find_map(|x| proj_paths.get(x).cloned());
        let name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        repo = gs(&local, "project").or_else(|| gs(&st, "repo")).or(owner_proj).unwrap_or_else(|| name.clone());
        wt = name;
        wkind = "folder";
        owner = gs(&local, "owner").or_else(|| project_owner(Some(&repo), Some(&top)));
        dflt = if owner.is_none() && repo == wt {
            legacy_domain(&wt) // a lone folder: <folder>.local
        } else {
            default_domain(if repo == wt { "main" } else { &wt }, Some(&repo), owner.as_deref())
        };
        legacy = legacy_domain(&wt);
    }
    if let Some(o) = &owner {
        // this run: the project named `repo` is this owner's
        _OWNER.lock().unwrap().insert((repo.clone(), String::new()), Some(slug(o, 30)));
    }
    let mut claimed = gs(&st, "domain");
    if claimed.as_deref() == Some(legacy.as_str()) && claimed.as_deref() != Some(dflt.as_str()) {
        claimed = None; // an old default without the owner: `devctl up` moves it to the new one
    }
    let legacy_out = if gs(&st, "domain").is_some() && claimed.is_none() { gs(&st, "domain") } else { None };
    let pod = pod_name(&repo, &wt, owner.as_deref());
    Some(json!({
        "top": top, "repo": repo, "owner": owner,
        "repo_root": g.as_ref().map(|(_, r)| ps(r)).unwrap_or_else(|| top.clone()),
        "kind": wkind, "git": g.is_some(), "worktree": wt, "pod": pod,
        "domain": claimed.clone().unwrap_or(dflt), "domain_claimed": claimed.is_some(),
        "legacy_domain": legacy_out,
    }))
}

pub fn need_wt() -> Value {
    worktree_info(None).unwrap_or_else(|| die("run this inside a project folder (not your home folder)"))
}

/// *.toml files in a folder, sorted
pub fn glob_toml(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.extension().map(|x| x == "toml").unwrap_or(false))
                .filter(|p| !p.file_name().map(|n| n.to_string_lossy().starts_with('.')).unwrap_or(true))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

pub fn git_exclude(top: &str, entry: &str) {
    let common = out(&["git", "-C", top, "rev-parse", "--path-format=absolute", "--git-common-dir"]);
    let excl = PathBuf::from(common.trim()).join("info/exclude");
    if let Some(p) = excl.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let cur = std::fs::read_to_string(&excl).unwrap_or_default();
    if !cur.split_whitespace().any(|w| w == entry) {
        let _ = std::fs::write(&excl, format!("{}\n{}\n", cur.trim_end_matches('\n'), entry));
    }
}

// ================================================================= domains
static RX_LABEL: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?(\.[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?)*$").unwrap()
});

pub fn normalize_domain(name: &str) -> String {
    let mut name = name.trim().to_lowercase().trim_end_matches('.').to_string();
    if !name.ends_with(SUFFIX) {
        name += SUFFIX;
    }
    let label = &name[..name.len() - SUFFIX.len()];
    if !RX_LABEL.is_match(label) {
        die(&format!("invalid domain '{name}': use letters, digits, '-' and '.'"));
    }
    if label == "global" || label.ends_with(".global") {
        die(&format!("{name}: *.global.local is reserved for global services"));
    }
    if label == &UI_DOMAIN[..UI_DOMAIN.len() - SUFFIX.len()] {
        die(&format!("{name} is reserved for the devctl dashboard"));
    }
    name
}

/// every domain in use -> who uses it (insertion ordered)
pub fn domain_owners() -> Vec<(String, Vec<String>)> {
    let mut owners: Vec<(String, Vec<String>)> = Vec::new();
    let mut add = |d: String, who: String| {
        if let Some(e) = owners.iter_mut().find(|(k, _)| *k == d) {
            e.1.push(who);
        } else {
            owners.push((d, vec![who]));
        }
    };
    if let Value::Object(st) = load_state() {
        for (top, v) in st {
            if let Some(d) = gs(&v, "domain") {
                add(d, format!("worktree {top}"));
            }
        }
    }
    for f in glob_toml(&PROJECTS_DIR) {
        let stem = f.file_stem().unwrap().to_string_lossy().into_owned();
        let ns = project_ns(&stem, None);
        add(ns.clone(), format!("project {stem} (its namespace)"));
        for n in gmap(&read_toml(&f), "services").keys() {
            add(format!("{}.{}", slug40(n), ns), format!("project {stem} (shared service {n})"));
        }
    }
    if docker_ok() {
        for line in out(&[
            "docker", "ps", "-a", "--filter", "label=dev.orbstack.domains", "--format",
            "{{.Names}}\t{{.Label \"dev.orbstack.domains\"}}\t{{.Label \"devctl.dir\"}}",
        ])
        .lines()
        {
            let mut parts: Vec<&str> = line.split('\t').collect();
            parts.resize(3, "");
            let (name, doms, d) = (parts[0], parts[1], parts[2]);
            for dom in doms.split(',') {
                if !dom.trim().is_empty() {
                    let extra = if d.is_empty() { String::new() } else { format!(" (worktree {d})") };
                    add(dom.trim().to_string(), format!("container {name}{extra}"));
                }
            }
        }
    }
    if let Ok(hosts) = std::fs::read_to_string("/etc/hosts") {
        for line in hosts.lines() {
            let l = line.split('#').next().unwrap_or("");
            for h in l.split_whitespace().skip(1) {
                add(h.to_lowercase(), "/etc/hosts".into());
            }
        }
    }
    owners
}

pub fn domain_conflicts(name: &str, top: &str, repo: Option<&str>) -> Vec<String> {
    let owners = domain_owners();
    let mine = repo.map(|r| format!("project {r} (its namespace)"));
    let not_mine = |o: &String| !o.contains(top) && Some(o) != mine.as_ref();
    let mut clash: Vec<String> = owners
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.iter().filter(|o| not_mine(o)).cloned().collect())
        .unwrap_or_default();
    // a worktree domain must not sit under someone else's domain or vice versa
    // (workspaces sit inside their own project's namespace: that is allowed)
    for (dom, who) in &owners {
        if dom != name && (dom.ends_with(&format!(".{name}")) || name.ends_with(&format!(".{dom}"))) {
            clash.extend(who.iter().filter(|o| not_mine(o)).map(|o| format!("{o} via {dom}")));
        }
    }
    clash
}

pub fn claim_domain(wt: &mut Value, name: &str) {
    let top = gstr(wt, "top");
    let clash = domain_conflicts(name, &top, gs(wt, "repo").as_deref());
    if !clash.is_empty() {
        die(&format!(
            "domain {name} is taken by: {}\ncheck another: devctl domain check <name>",
            clash.join("; ")
        ));
    }
    let mut st = load_state();
    let e = entry(&mut st, &top);
    let changed = gs(e, "domain").as_deref() != Some(name);
    set(e, "domain", strv(name));
    set(e, "repo", gv(wt, "repo"));
    set(e, "worktree", gv(wt, "worktree"));
    set(e, "kind", strv(gs(wt, "kind").unwrap_or_else(|| "git-worktree".into())));
    set(e, "owner", gv(wt, "owner"));
    if e.get("claimed_at").is_none() || changed {
        set(e, "claimed_at", strv(now_iso()));
    }
    // the branch the name was claimed for: if the folder moves to another
    // branch (a reused worktree), the daemon releases the name
    match git_branch(&top) {
        Some(b) => set(e, "branch", strv(b)),
        None => {
            if let Some(m) = e.as_object_mut() {
                m.shift_remove("branch");
            }
        }
    }
    save_state(&st);
    if changed {
        say!("domain {} claimed for {}/{}", name, gstr(wt, "repo"), gstr(wt, "worktree"));
    }
    set(wt, "domain", strv(name));
    set(wt, "domain_claimed", Value::Bool(true));
}

/// the checked-out branch of a folder, None when detached or not a git checkout
pub fn git_branch(top: &str) -> Option<String> {
    let r = run(&["git", "-C", top, "symbolic-ref", "--short", "-q", "HEAD"], false);
    let b = r.stdout.trim();
    if r.code == 0 && !b.is_empty() {
        Some(b.to_string())
    } else {
        None
    }
}

/// why a claimed domain should be released now, if it should.
/// `folder_exists`, `branch_now` and `pod_running` are passed in so the rule is testable.
pub fn domain_release_reason(
    e: &Value,
    folder_exists: bool,
    branch_now: Option<&str>,
    pod_running: bool,
    ttl_days: i64,
    now: f64,
) -> Option<String> {
    if !folder_exists {
        return Some("folder deleted".into());
    }
    if pod_running {
        return None;
    }
    if let Some(b) = gs(e, "branch") {
        if branch_now != Some(b.as_str()) {
            return Some(format!("branch {b} is no longer checked out"));
        }
    }
    if ttl_days > 0 {
        let last = [gs(e, "last_up"), gs(e, "claimed_at")]
            .iter()
            .flatten()
            .filter_map(|s| parse_iso(s))
            .fold(f64::MIN, f64::max);
        if last > f64::MIN && now - last > (ttl_days * 86400) as f64 {
            return Some(format!("unused for more than {ttl_days} day(s)"));
        }
    }
    None
}

/// when an unused claim expires (epoch seconds), None if it never does
pub fn domain_expires_at(e: &Value, ttl_days: i64) -> Option<f64> {
    if ttl_days <= 0 {
        return None;
    }
    [gs(e, "last_up"), gs(e, "claimed_at")]
        .iter()
        .flatten()
        .filter_map(|s| parse_iso(s))
        .reduce(f64::max)
        .map(|t| t + (ttl_days * 86400) as f64)
}

pub fn pod_running(e: &Value) -> bool {
    let pod = pod_name(&gstr(e, "repo"), &gstr(e, "worktree"), gs(e, "owner").as_deref());
    inspect(&pod).map(|c| gb(&c["State"], "Running")).unwrap_or(false)
}

/// release claimed domains nobody uses any more: folder deleted, branch changed
/// (a reused worktree), or nothing up for `domain_ttl_days`. Returns (domain, owner, reason).
pub fn sweep_domains(dry_run: bool) -> Vec<(String, String, String)> {
    let ttl = gi(&settings(), "domain_ttl_days").unwrap_or(7);
    let mut st = load_state();
    let now = now_ts();
    let mut released = Vec::new();
    let mut drop_entries = Vec::new();
    if let Value::Object(m) = &mut st {
        for (top, e) in m.iter_mut() {
            let Some(dom) = gs(e, "domain") else { continue };
            let exists = Path::new(top).is_dir();
            let branch = if exists { git_branch(top) } else { None };
            let running = exists && docker_ok() && pod_running(e);
            if let Some(why) = domain_release_reason(e, exists, branch.as_deref(), running, ttl, now) {
                released.push((dom, format!("{}/{}", gstr(e, "repo"), gstr(e, "worktree")), why));
                if !exists {
                    drop_entries.push(top.clone());
                } else if let Some(o) = e.as_object_mut() {
                    o.shift_remove("domain");
                    o.shift_remove("branch");
                    o.shift_remove("claimed_at");
                }
            }
        }
        for t in drop_entries {
            m.shift_remove(&t);
        }
    }
    if !dry_run && !released.is_empty() {
        save_state(&st);
    }
    released
}

// ============================================================ config model
pub fn project_file(repo: &str) -> PathBuf {
    PROJECTS_DIR.join(format!("{repo}.toml"))
}

/// main checkout of a project: from a workspace path, else the `root` devctl init recorded.
pub fn repo_root_of(repo: Option<&str>, top: Option<&str>) -> Option<String> {
    if let Some(top) = top.filter(|t| !t.is_empty()) {
        return Some(_git_top(Path::new(top)).map(|g| ps(&g.1)).unwrap_or_else(|| top.to_string()));
    }
    if let Some(r) = repo.filter(|r| !r.is_empty()) {
        if project_file(r).exists() {
            return gs(&read_toml(&project_file(r)), "root");
        }
    }
    None
}

/// <main checkout>/.devctl/project.toml: the project's config kept next to the code, untracked,
/// shared by every worktree (they all read it from the main checkout).
pub fn repo_local_file(repo: Option<&str>, top: Option<&str>) -> Option<PathBuf> {
    repo_root_of(repo, top).map(|r| PathBuf::from(r).join(LOCAL_DIR).join("project.toml"))
}

pub fn ws_local_file(top: &str) -> PathBuf {
    PathBuf::from(top).join(LOCAL_DIR).join("workspace.toml")
}

/// central ~/.config/devctl/projects/<repo>.toml merged with the repo's .devctl/project.toml.
pub fn read_project(repo: Option<&str>, top: Option<&str>) -> Value {
    let c = match repo.filter(|r| !r.is_empty()) {
        Some(r) => read_toml(&project_file(r)),
        None => obj(),
    };
    match repo_local_file(repo, top) {
        Some(f) if f.exists() => deep_merge(&c, &read_toml(&f)),
        _ => c,
    }
}

pub fn read_workspace(top: Option<&str>) -> Value {
    let Some(top) = top.filter(|t| !t.is_empty()) else { return obj() };
    deep_merge(&read_toml(&PathBuf::from(top).join(LOCAL_FILE)), &read_toml(&ws_local_file(top)))
}

pub fn svc_ports(s: &Value) -> Vec<i64> {
    let ports = garr(s, "ports");
    if !ports.is_empty() {
        return ports.iter().filter_map(|p| gi(&json!({"p": p}), "p")).collect();
    }
    if let Some(p) = gi(s, "port").filter(|p| *p != 0) {
        return vec![p];
    }
    if let Some(e) = gs(s, "external") {
        if let Some((_, p)) = e.rsplit_once(':') {
            if let Ok(p) = p.parse() {
                return vec![p];
            }
        }
    }
    vec![]
}

pub fn svc_domain(scope: &str, name: &str, repo: &str, wt_domain: &str) -> String {
    match scope {
        "worktree" => format!("{}.{}", slug40(name), wt_domain),
        "project" => format!("{}.{}", slug40(name), project_ns(repo, None)),
        _ => format!("{}.global{}", slug40(name), SUFFIX),
    }
}

pub fn svc_container(scope: &str, name: &str, repo: &str, pod: &str) -> String {
    match scope {
        "worktree" => format!("{}-{}", pod, slug(name, 24)),
        "project" => match project_owner(Some(repo), None) {
            Some(o) => format!("dcp-{}-{}-{}", slug(&o, 16), slug(repo, 24), slug(name, 24)),
            None => format!("dcp-{}-{}", slug(repo, 24), slug(name, 24)),
        },
        _ => format!("dcg-{}", slug(name, 40)),
    }
}

fn str_list(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        _ => vec![],
    }
}

pub fn resolve(repo: &str, top: Option<&str>, profile: Option<&str>, strict: bool, wt: Option<&Value>) -> Value {
    let g = read_toml(&GLOBAL_FILE);
    let p = read_project(Some(repo), top);
    let w = read_workspace(top);
    let mut services: Map<String, Value> = Map::new();
    for (name, s) in gmap(&g, "services") {
        let mut s = if s.is_object() { s } else { obj() };
        if s.get("scope").is_none() {
            let sc = if s.get("external").is_some() { "external" } else { "global" };
            set(&mut s, "scope", strv(sc));
        }
        set(&mut s, "_from", strv("global"));
        services.insert(name, s);
    }
    for (src, d) in [("project", &p), ("worktree", &w)] {
        for (name, s) in gmap(d, "services") {
            let prev = services.get(&name).cloned();
            let mut m = deep_merge(prev.as_ref().unwrap_or(&obj()), &s);
            if m.get("scope").is_none() {
                let sc = if m.get("external").is_some() { "external" } else { "worktree" };
                set(&mut m, "scope", strv(sc));
            }
            let from = match &prev {
                None => src.to_string(),
                Some(pv) => format!("{}+{}", gstr(pv, "_from"), src),
            };
            set(&mut m, "_from", strv(from));
            services.insert(name, m);
        }
    }
    let profiles = deep_merge(&gv(&p, "profiles"), &gv(&w, "profiles"));
    let st = match top {
        Some(t) => load_state().get(t).cloned().unwrap_or_else(obj),
        None => obj(),
    };
    let mut prof: Option<String> = profile
        .filter(|x| !x.is_empty())
        .map(|x| x.to_string())
        .or_else(|| gs(&st, "profile"))
        .or_else(|| gs(&w, "default_profile"))
        .or_else(|| gs(&p, "default_profile"));
    let mut problems: Vec<String> = Vec::new();
    if let Some(pr) = &prof {
        if profiles.get(pr).is_none() {
            let have: Vec<String> = profiles.as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
            problems.push(format!(
                "profile '{}' does not exist (have: {})",
                pr,
                if have.is_empty() { "none".into() } else { have.join(", ") }
            ));
            prof = None;
        }
    }
    let pd = prof.as_ref().and_then(|pr| profiles.get(pr).cloned()).unwrap_or_else(obj);
    let mut active: Vec<String> = if prof.is_some() {
        glist(&pd, "services")
    } else {
        let mut a: Vec<String> =
            services.iter().filter(|(_, s)| gstr(s, "_from") != "global").map(|(n, _)| n.clone()).collect();
        for u in glist(&p, "uses").into_iter().chain(glist(&w, "uses")) {
            if !a.contains(&u) {
                a.push(u);
            }
        }
        a
    };
    for n in &active {
        if !services.contains_key(n) {
            problems.push(format!("unknown service '{}' (profile {} / uses)", n, prof.as_deref().unwrap_or("-")));
        }
    }
    active.retain(|n| services.contains_key(n));
    for n in &active {
        let s = &services[n];
        let sc = gstr(s, "scope");
        if !SCOPES.contains(&sc.as_str()) {
            problems.push(format!("service {n}: bad scope '{sc}'"));
        }
        if sc != "external" && gs(s, "image").is_none() {
            problems.push(format!("service {n}: no image"));
        }
    }
    let mut seen: HashMap<i64, String> = HashMap::new();
    for n in &active {
        if gb(&services[n], "localhost") {
            for port in svc_ports(&services[n]) {
                if let Some(o) = seen.get(&port) {
                    problems.push(format!("localhost:{port} wanted by both {o} and {n}"));
                }
                seen.insert(port, n.clone());
            }
        }
    }
    if !problems.is_empty() && strict {
        die(&format!("config problems:\n  {}", problems.join("\n  ")));
    }
    let wt_domain = wt.and_then(|w| gs(w, "domain")).unwrap_or_else(|| "worktree.local".into());
    let mut endpoints = Map::new();
    for (n, s) in &services {
        let host = if gstr(s, "scope") == "external" {
            let e = gstr(s, "external");
            e.rsplit_once(':').map(|(h, _)| h.to_string()).unwrap_or(e)
        } else {
            svc_domain(&gstr(s, "scope"), n, repo, &wt_domain)
        };
        let ports = svc_ports(s);
        endpoints.insert(n.clone(), json!({"host": host, "port": ports.first(), "ports": ports}));
    }
    let env = deep_merge(&deep_merge(&gv(&p, "env"), &gv(&pd, "env")), &gv(&w, "env"));
    let mut env_files = str_list(&gv(&p, "env_files"));
    env_files.extend(str_list(&gv(&w, "env_files")));
    let mut volumes = str_list(&gv(&p, "volumes"));
    volumes.extend(str_list(&gv(&w, "volumes")));
    let rlf = repo_local_file(Some(repo), top);
    let pf = project_file(repo);
    json!({
        "repo": repo, "top": top, "profile": prof, "profiles": profiles,
        "services": services, "active": active, "problems": problems, "endpoints": endpoints,
        "exec_image": gs(&w, "exec_image").or_else(|| gs(&pd, "exec_image")).or_else(|| gs(&p, "exec_image"))
            .unwrap_or_else(|| "alpine:3".into()),
        "env": env,
        "env_files": env_files,
        "volumes": volumes,
        "files": {"global": ps(&GLOBAL_FILE), "project": if repo.is_empty() { Value::Null } else { strv(ps(&pf)) },
                  "repo": rlf.as_ref().map(|f| ps(f)),
                  "worktree": top.map(ws_local_file).map(|f| ps(&f))},
        "files_exist": {"global": GLOBAL_FILE.exists(),
                        "project": !repo.is_empty() && pf.exists(),
                        "repo": rlf.as_ref().map(|f| f.exists()).unwrap_or(false),
                        "worktree": top.map(|t| ws_local_file(t).exists() || Path::new(t).join(LOCAL_FILE).exists()).unwrap_or(false)},
    })
}

static RX_EXPAND: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\$\{([A-Za-z0-9_.-]+)\}").unwrap());

/// ${svc} -> host:port, ${svc.host}, ${svc.port}.
pub fn expand(v: &str, r: &Value) -> String {
    RX_EXPAND
        .replace_all(v, |c: &regex::Captures| {
            let full = &c[1];
            let (name, attr) = full.split_once('.').unwrap_or((full, ""));
            let Some(ep) = r["endpoints"].get(name) else { return c[0].to_string() };
            let host = gstr(ep, "host");
            let port = gi(ep, "port");
            match attr {
                "host" => host,
                "port" => port.map(|p| p.to_string()).unwrap_or_default(),
                _ => match port {
                    Some(p) if p != 0 => format!("{host}:{p}"),
                    _ => host,
                },
            }
        })
        .into_owned()
}

/// the env vars the app gets (ordered)
pub fn app_env(wt: &Value, r: &Value) -> Map<String, Value> {
    let mut env = Map::new();
    env.insert("DEVCTL_PROJECT".into(), gv(wt, "repo"));
    env.insert("DEVCTL_WORKTREE".into(), gv(wt, "worktree"));
    env.insert("DEVCTL_DOMAIN".into(), gv(wt, "domain"));
    for n in glist(r, "active") {
        let ep = &r["endpoints"][&n];
        let k = envname(&n);
        let host = gstr(ep, "host");
        env.insert(format!("DEVCTL_{k}_HOST"), strv(&host));
        if let Some(p) = gi(ep, "port").filter(|p| *p != 0) {
            env.insert(format!("DEVCTL_{k}_PORT"), strv(p.to_string()));
            env.insert(format!("DEVCTL_{k}"), strv(format!("{host}:{p}")));
        }
    }
    for (k, v) in gmap(r, "env") {
        env.insert(k, strv(expand(&vstr(&v), r)));
    }
    env
}

// =========================================================== containers
pub fn inspect(name: &str) -> Option<Value> {
    let r = run(&["docker", "inspect", name], false);
    if r.code != 0 {
        return None;
    }
    serde_json::from_str::<Value>(&r.stdout).ok().and_then(|v| v.get(0).cloned())
}

pub fn labels_args(lb: &Map<String, Value>) -> Vec<String> {
    let mut a = Vec::new();
    for (k, v) in lb {
        a.push("--label".into());
        a.push(format!("{}={}", k, vstr(v)));
    }
    a
}

pub fn subst(v: &str, ctx: &[(String, String)]) -> String {
    let mut v = v.to_string();
    for (k, x) in ctx {
        v = v.replace(&format!("{{{k}}}"), x);
    }
    v
}

pub fn svc_args(s: &Value, ctx: &[(String, String)], r: &Value) -> (Vec<String>, Vec<String>) {
    let mut a = Vec::new();
    for (k, v) in gmap(s, "env") {
        a.push("-e".into());
        a.push(format!("{}={}", k, expand(&subst(&vstr(&v), ctx), r)));
    }
    for v in glist(s, "volumes") {
        a.push("-v".into());
        a.push(subst(&v, ctx));
    }
    let cmd: Vec<String> = match s.get("command") {
        Some(Value::String(c)) => shlex_split(c).unwrap_or_default(),
        Some(Value::Array(_)) => glist(s, "command"),
        _ => vec![],
    };
    (a, cmd.iter().map(|c| expand(&subst(c, ctx), r)).collect())
}

/// create or reuse a container; recreated when its definition changed.
pub fn ensure(name: &str, image: &str, args: &[String], cmd: &[String], labels: &Map<String, Value>) -> String {
    let lb_hash: Map<String, Value> =
        labels.iter().filter(|(k, _)| k.as_str() != "devctl.session").map(|(k, v)| (k.clone(), v.clone())).collect();
    let h = chash(&json!([image, args, cmd, lb_hash]));
    let mut labels = labels.clone();
    labels.insert("devctl.hash".into(), strv(&h));
    let info = inspect(name);
    if let Some(info) = &info {
        if info["Config"]["Labels"].get("devctl.hash").and_then(|x| x.as_str()) == Some(h.as_str()) {
            if !info["State"]["Running"].as_bool().unwrap_or(false) {
                run(&["docker", "start", name], true);
                return "started".into();
            }
            return "running".into();
        }
        run(&["docker", "rm", "-f", name], false);
    }
    let mut c: Vec<String> = strs(&["docker", "run", "-d", "--name", name]);
    c.extend(args.iter().cloned());
    c.extend(labels_args(&labels));
    c.push(image.into());
    c.extend(cmd.iter().cloned());
    run(&c, true);
    if info.is_some() { "recreated".into() } else { "created".into() }
}

pub fn base_labels(wt: Option<&Value>, kind: &str, extra: &[(&str, String)]) -> Map<String, Value> {
    let mut lb = Map::new();
    lb.insert("devctl.kind".into(), strv(kind));
    if let Some(wt) = wt {
        lb.insert("devctl.repo".into(), strv(gstr(wt, "repo")));
        lb.insert("devctl.worktree".into(), strv(gstr(wt, "worktree")));
        lb.insert("devctl.dir".into(), strv(gstr(wt, "top")));
        lb.insert("devctl.pod-name".into(), strv(gstr(wt, "pod")));
    }
    let (ag, _apid, sid) = agent_from_env(None);
    if let Some(sid) = sid {
        lb.insert("devctl.session".into(), strv(sid));
    }
    if let Some(ag) = ag {
        lb.insert("devctl.agent".into(), strv(ag));
    }
    for (k, v) in extra {
        lb.insert(format!("devctl.{k}"), strv(v));
    }
    lb
}

pub fn ensure_shared(scope: &str, repo: &str, name: &str, s: &Value, r: &Value) -> (String, String) {
    let cname = svc_container(scope, name, repo, "");
    let dom = svc_domain(scope, name, repo, "");
    let ctx = vec![
        ("service".to_string(), slug40(name)),
        ("repo".to_string(), slug40(if repo.is_empty() { "global" } else { repo })),
        ("name".to_string(), cname.clone()),
    ];
    let (args0, cmd) = svc_args(s, &ctx, r);
    let persistent = gb(s, "persistent");
    let mut args: Vec<String> = strs(&[
        "--hostname",
        &dom,
        "--restart",
        if persistent { "unless-stopped" } else { "no" },
    ]);
    args.extend(args0);
    let mut lb = Map::new();
    lb.insert("devctl.kind".into(), strv(format!("{scope}-service")));
    lb.insert("devctl.service".into(), strv(name));
    lb.insert("devctl.persistent".into(), strv(if persistent { "true" } else { "false" }));
    lb.insert("devctl.domain".into(), strv(&dom));
    lb.insert(
        "devctl.ports".into(),
        strv(svc_ports(s).iter().map(|p| p.to_string()).collect::<Vec<_>>().join(",")),
    );
    lb.insert("dev.orbstack.domains".into(), strv(&dom));
    lb.insert("devctl.desc".into(), strv(gstr(s, "description")));
    if scope == "project" {
        lb.insert("devctl.repo".into(), strv(repo));
        lb.insert("devctl.owner".into(), strv(project_owner(Some(repo), None).unwrap_or_default()));
        // renamed since (owner added to names): replace the old container, volumes are kept
        for old in out(&[
            "docker", "ps", "-a", "--filter", &format!("label=devctl.kind={scope}-service"),
            "--filter", &format!("label=devctl.repo={repo}"), "--filter", &format!("label=devctl.service={name}"),
            "--format", "{{.Names}}",
        ])
        .split_whitespace()
        {
            if old != cname {
                say!("renaming {} -> {} (domain {})", old, cname, dom);
                run(&["docker", "rm", "-f", old], false);
            }
        }
    }
    let image = gstr(s, "image");
    let st = ensure(&cname, &image, &args, &cmd, &lb);
    (cname, st)
}

pub fn pod_members(pod: &str, all_: bool) -> Vec<Value> {
    let mut args: Vec<String> = strs(&[
        "docker", "ps", "--filter", &format!("label=devctl.pod-name={pod}"), "--format",
        "{{.Names}}\t{{.Label \"devctl.kind\"}}\t{{.State}}",
    ]);
    if all_ {
        args.insert(2, "-a".into());
    }
    out(&args)
        .lines()
        .filter_map(|line| {
            let p: Vec<&str> = line.split('\t').collect();
            (p.len() >= 3).then(|| json!({"name": p[0], "kind": p[1], "state": p[2]}))
        })
        .collect()
}

pub fn pod_down(pod: &str) -> usize {
    let names: Vec<String> = pod_members(pod, true).iter().map(|m| gstr(m, "name")).collect();
    if !names.is_empty() {
        let mut c = strs(&["docker", "rm", "-f"]);
        c.extend(names.iter().cloned());
        run(&c, false);
    }
    names.len()
}

pub fn users_of(service_domain: &str) -> Vec<String> {
    let mut s: BTreeSet<String> = out(&[
        "docker", "ps", "-a", "--filter", &format!("label=devctl.uses={service_domain}"),
        "--format", "{{.Label \"devctl.pod-name\"}}",
    ])
    .split_whitespace()
    .map(String::from)
    .collect();
    s.extend(
        out(&[
            "docker", "ps", "-a", "--filter", "label=devctl.kind=pod",
            "--filter", &format!("label=devctl.uses-{service_domain}=1"), "--format", "{{.Names}}",
        ])
        .split_whitespace()
        .map(String::from),
    );
    s.into_iter().collect()
}

#[cfg(test)]
mod domain_tests {
    use super::*;
    use serde_json::json;

    fn iso(t: f64) -> String {
        chrono::DateTime::from_timestamp(t as i64, 0).unwrap().with_timezone(&chrono::Local).format("%Y-%m-%dT%H:%M:%S").to_string()
    }

    #[test]
    fn release_rules() {
        let now = 1_800_000_000.0;
        let day = 86400.0;
        let fresh = json!({"domain": "a.local", "branch": "feat/x", "claimed_at": iso(now - day), "last_up": iso(now - day)});
        let old = json!({"domain": "a.local", "branch": "feat/x", "claimed_at": iso(now - 30.0 * day), "last_up": iso(now - 8.0 * day)});
        // folder gone wins over everything
        assert_eq!(domain_release_reason(&fresh, false, None, true, 7, now).as_deref(), Some("folder deleted"));
        // something running keeps it, even if old or on another branch
        assert_eq!(domain_release_reason(&old, true, Some("main"), true, 7, now), None);
        // reused worktree: branch changed or detached
        assert!(domain_release_reason(&fresh, true, Some("main"), false, 7, now).unwrap().contains("feat/x"));
        assert!(domain_release_reason(&fresh, true, None, false, 7, now).is_some());
        // recent and same branch: kept
        assert_eq!(domain_release_reason(&fresh, true, Some("feat/x"), false, 7, now), None);
        // unused longer than the TTL (last_up counts, not the claim date)
        assert!(domain_release_reason(&old, true, Some("feat/x"), false, 7, now).unwrap().contains("7 day"));
        assert_eq!(domain_release_reason(&old, true, Some("feat/x"), false, 10, now), None);
        // TTL 0: never by age
        assert_eq!(domain_release_reason(&old, true, Some("feat/x"), false, 0, now), None);
        // no branch recorded (folders that are not git checkouts): only age and folder count
        let folder = json!({"domain": "f.local", "claimed_at": iso(now - day)});
        assert_eq!(domain_release_reason(&folder, true, None, false, 7, now), None);
    }

    #[test]
    fn expiry_from_latest_use() {
        let now = 1_800_000_000.0;
        let e = json!({"claimed_at": iso(now - 10.0 * 86400.0), "last_up": iso(now - 86400.0)});
        let t = domain_expires_at(&e, 7).unwrap();
        assert!((t - (now + 6.0 * 86400.0)).abs() < 1.0);
        assert_eq!(domain_expires_at(&e, 0), None);
    }
}
