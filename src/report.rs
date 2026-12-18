//! Machine report (resources with memory/CPU, projects, domains, drift, disk, trends) and the
//! web dashboard (`devctl ui`). Python lines 3347-4534.
#![allow(dead_code)]

use crate::core::*;
use crate::util::*;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

// ============================================================ numeric helpers
/// Python `a + b` for JSON numbers (int + int stays int; anything else is float; None counts as 0)
fn num_add(a: &Value, b: &Value) -> Value {
    if is_int(a) && is_int(b) {
        json!(num_i(a) + num_i(b))
    } else {
        json!(num_f(a) + num_f(b))
    }
}

fn num_f(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::Bool(b) => *b as i64 as f64,
        _ => 0.0,
    }
}

fn num_i(v: &Value) -> i64 {
    match v {
        Value::Number(n) => n.as_i64().unwrap_or_else(|| n.as_f64().unwrap_or(0.0) as i64),
        Value::Bool(b) => *b as i64,
        _ => 0,
    }
}

fn is_int(v: &Value) -> bool {
    v.is_i64() || v.is_u64() || v.is_null() || v.is_boolean()
}

/// Python sum(values) (starts at int 0)
fn py_sum<'a, I: IntoIterator<Item = &'a Value>>(it: I) -> Value {
    let mut acc = json!(0);
    for v in it {
        acc = num_add(&acc, v);
    }
    acc
}

/// Python `a - b`
fn num_sub(a: &Value, b: &Value) -> Value {
    if is_int(a) && is_int(b) {
        json!(num_i(a) - num_i(b))
    } else {
        json!(num_f(a) - num_f(b))
    }
}

/// round(x, nd) for a float (correctly rounded decimal, ties to even like Python)
fn round_f(x: f64, nd: usize) -> f64 {
    format!("{:.*}", nd, x).parse().unwrap_or(x)
}

/// Python round(v, nd): ints stay ints
fn py_round(v: &Value, nd: usize) -> Value {
    if is_int(v) {
        json!(num_i(v))
    } else {
        json!(round_f(num_f(v), nd))
    }
}

/// lst[-n:] with Python slicing semantics
fn py_tail(v: &[Value], n: i64) -> Vec<Value> {
    let len = v.len() as i64;
    let start = if n > 0 { (len - n).max(0) } else { (-n).min(len) };
    v[start as usize..].to_vec()
}

/// json.dumps(v, separators=(",", ":")) (ensure_ascii like Python)
fn dumps_compact_ascii(v: &Value) -> String {
    let s = serde_json::to_string(v).unwrap_or_default();
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if (c as u32) > 0x7e {
            let mut buf = [0u16; 2];
            for u in c.encode_utf16(&mut buf) {
                out.push_str(&format!("\\u{:04x}", u));
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// a fresh `docker info` check (Python resets its cached `_docker` before reporting)
fn fresh_docker_ok() -> bool {
    reset_docker();
    docker_ok()
}

fn hostname() -> String {
    let mut buf = [0u8; 256];
    let r = unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
    if r != 0 {
        return String::new();
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

// ===================================================================== sizes
pub static _UNITS: LazyLock<HashMap<&'static str, f64>> = LazyLock::new(|| {
    HashMap::from([
        ("b", 1.0),
        ("kb", 1e3),
        ("mb", 1e6),
        ("gb", 1e9),
        ("tb", 1e12),
        ("kib", 1024.0),
        ("mib", 1024f64.powi(2)),
        ("gib", 1024f64.powi(3)),
        ("tib", 1024f64.powi(4)),
    ])
});

static RX_SIZE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^\s*([\d.]+)\s*([A-Za-z]*)").unwrap());

pub fn parse_size(v: &str) -> i64 {
    let Some(m) = RX_SIZE.captures(v) else { return 0 };
    let Ok(num) = m[1].parse::<f64>() else { return 0 };
    let unit = m[2].to_lowercase();
    let unit = if unit.is_empty() { "b".to_string() } else { unit };
    (num * _UNITS.get(unit.as_str()).copied().unwrap_or(1.0)) as i64
}

/// anything hbytes() accepts (Python takes any number or None)
pub trait HbArg {
    fn hb(&self) -> f64;
}
impl HbArg for i64 {
    fn hb(&self) -> f64 {
        *self as f64
    }
}
impl HbArg for i32 {
    fn hb(&self) -> f64 {
        *self as f64
    }
}
impl HbArg for u64 {
    fn hb(&self) -> f64 {
        *self as f64
    }
}
impl HbArg for usize {
    fn hb(&self) -> f64 {
        *self as f64
    }
}
impl HbArg for f64 {
    fn hb(&self) -> f64 {
        *self
    }
}
impl HbArg for Value {
    fn hb(&self) -> f64 {
        num_f(self)
    }
}
impl HbArg for &Value {
    fn hb(&self) -> f64 {
        num_f(self)
    }
}
impl HbArg for Option<i64> {
    fn hb(&self) -> f64 {
        self.unwrap_or(0) as f64
    }
}
impl HbArg for Option<f64> {
    fn hb(&self) -> f64 {
        self.unwrap_or(0.0)
    }
}
impl HbArg for &i64 {
    fn hb(&self) -> f64 {
        **self as f64
    }
}
impl HbArg for &f64 {
    fn hb(&self) -> f64 {
        **self
    }
}

pub fn hbytes<T: HbArg>(n: T) -> String {
    let mut n = n.hb();
    for u in ["B", "KB", "MB", "GB", "TB"] {
        if n < 1000.0 || u == "TB" {
            return if u == "B" { format!("{n:.0}{u}") } else { format!("{n:.1}{u}") };
        }
        n /= 1000.0;
    }
    unreachable!()
}

// ===================================================================== usage
pub fn docker_stats() -> Value {
    let mut stats = Map::new();
    for line in out(&["docker", "stats", "--no-stream", "--format", "{{json .}}"]).lines() {
        let Ok(d) = serde_json::from_str::<Value>(line) else { continue };
        let mem = gstr(&d, "MemUsage");
        let mem = mem.split('/').next().unwrap_or("");
        let cpu_s = gs(&d, "CPUPerc").unwrap_or_else(|| "0".into());
        let cpu_s = cpu_s.trim_end_matches('%');
        let cpu: f64 = if cpu_s.is_empty() { 0.0 } else { cpu_s.trim().parse().unwrap_or(0.0) };
        stats.insert(gstr(&d, "Name"), json!({"mem_bytes": parse_size(mem), "cpu_pct": cpu}));
    }
    Value::Object(stats)
}

pub fn docker_disk() -> Value {
    let mut disk = Map::new();
    for line in out(&["docker", "system", "df", "--format", "{{json .}}"]).lines() {
        let Ok(d) = serde_json::from_str::<Value>(line) else { continue };
        let typ = gs(&d, "Type");
        let key = match typ.as_deref() {
            Some("Images") => "images".to_string(),
            Some("Containers") => "containers".to_string(),
            Some("Local Volumes") => "volumes".to_string(),
            Some("Build Cache") => "build_cache".to_string(),
            _ => slug40(&typ.clone().unwrap_or_else(|| "other".into())),
        };
        disk.insert(
            key,
            json!({"count": gi(&d, "TotalCount").unwrap_or(0), "active": gi(&d, "Active").unwrap_or(0),
                   "size_bytes": parse_size(&gstr(&d, "Size")),
                   "reclaimable_bytes": parse_size(&gstr(&d, "Reclaimable"))}),
        );
    }
    let total: i64 = disk.values().filter(|v| v.is_object()).map(|v| num_i(&v["size_bytes"])).sum();
    disk.insert("total_bytes".into(), json!(total));
    let recl: i64 = disk.values().filter(|v| v.is_object()).map(|v| num_i(&v["reclaimable_bytes"])).sum();
    disk.insert("reclaimable_bytes".into(), json!(recl));
    Value::Object(disk)
}

pub fn proc_usage(pids: &[i64]) -> HashMap<i64, Value> {
    let mut res = HashMap::new();
    if pids.is_empty() {
        return res;
    }
    let list = pids.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(",");
    for line in out(&["ps", "-o", "pid=,rss=,%cpu=", "-p", &list]).lines() {
        let p: Vec<&str> = line.split_whitespace().collect();
        if p.len() == 3 {
            if let (Ok(pid), Ok(rss), Ok(cpu)) = (p[0].parse::<i64>(), p[1].parse::<i64>(), p[2].parse::<f64>()) {
                res.insert(pid, json!({"mem_bytes": rss * 1024, "cpu_pct": cpu}));
            }
        }
    }
    res
}

pub fn resource_containers(r: &Resource) -> Vec<String> {
    match r.kind.as_str() {
        "pod" => {
            let mut v = vec![r.name.clone()];
            v.extend(garr(&r.detail, "members").iter().map(|m| gstr(m, "name")));
            v
        }
        "compose" => glist(&r.detail, "containers"),
        "project" | "global" | "container" => {
            vec![r.id.split_once(':').map(|(_, b)| b.to_string()).unwrap_or_default()]
        }
        _ => vec![],
    }
}

// =================================================================== history
pub fn read_history() -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(&*HISTORY) else { return vec![] };
    text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).collect()
}

pub fn append_history(entry: &Value) {
    if let Some(p) = HISTORY.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let mut lines: Vec<String> = if HISTORY.exists() {
        std::fs::read_to_string(&*HISTORY).unwrap_or_default().lines().map(String::from).collect()
    } else {
        vec![]
    };
    lines.push(dumps_compact_ascii(entry));
    let start = lines.len().saturating_sub(HISTORY_KEEP);
    let _ = std::fs::write(&*HISTORY, lines[start..].join("\n") + "\n");
}

pub fn ns_summary(items: &[Value]) -> Value {
    let mut c: Vec<(&str, i64)> = vec![("namespaced", 0), ("outside", 0), ("host", 0), ("none", 0)];
    for x in items {
        let net = gv(&gv(x, "detail"), "net");
        let scope = match net.get("scope") {
            Some(Value::String(s)) => s.clone(),
            Some(other) => vstr(other),
            None => "none".into(),
        };
        if let Some(e) = c.iter_mut().find(|(k, _)| *k == scope) {
            e.1 += 1;
        }
    }
    let get = |k: &str| c.iter().find(|(x, _)| *x == k).map(|x| x.1).unwrap_or(0);
    let reach = get("namespaced") + get("outside"); // "host" (allowed on localhost) doesn't count against
    let mut m = Map::new();
    for (k, v) in &c {
        m.insert(k.to_string(), json!(v));
    }
    m.insert(
        "coverage_pct".into(),
        if reach != 0 {
            json!((100.0 * get("namespaced") as f64 / reach as f64).round_ties_even() as i64)
        } else {
            Value::Null
        },
    );
    Value::Object(m)
}

// ==================================================================== report
pub fn build_report(history_n: i64, write_history: bool) -> Value {
    let has_docker = fresh_docker_ok();
    let (rs, stats, disk): (Vec<Resource>, Value, Option<Value>) = std::thread::scope(|sc| {
        let f_stats = if has_docker { Some(sc.spawn(docker_stats)) } else { None };
        let f_disk = if has_docker { Some(sc.spawn(docker_disk)) } else { None };
        let rs = crate::rules::collect();
        let stats = f_stats.map(|h| h.join().unwrap_or_else(|_| obj())).unwrap_or_else(obj);
        let disk = f_disk.map(|h| h.join().unwrap_or_else(|_| obj()));
        (rs, stats, disk)
    });
    let pid_of = |r: &Resource| -> i64 { r.id.split(':').nth(1).and_then(|p| p.parse().ok()).unwrap_or(0) };
    let procs = proc_usage(&rs.iter().filter(|r| r.kind == "process").map(pid_of).collect::<Vec<_>>());

    let mut resources: Vec<Value> = Vec::new();
    for r in &rs {
        let mut d = r.asdict();
        if r.kind == "process" {
            let u = procs.get(&pid_of(r)).cloned().unwrap_or_else(obj);
            let mem = r.detail.get("mem_bytes").cloned().unwrap_or_else(|| u.get("mem_bytes").cloned().unwrap_or(json!(0)));
            let cpu = r.detail.get("cpu_pct").cloned().unwrap_or_else(|| u.get("cpu_pct").cloned().unwrap_or(json!(0.0)));
            set(&mut d, "mem_bytes", mem);
            set(&mut d, "cpu_pct", cpu);
            set(&mut d, "image", Value::Null);
        } else {
            let names = resource_containers(r);
            let st = |n: &String, k: &str, dflt: Value| -> Value {
                stats.get(n.as_str()).and_then(|s| s.get(k)).cloned().unwrap_or(dflt)
            };
            let mems: Vec<Value> = names.iter().map(|n| st(n, "mem_bytes", json!(0))).collect();
            let cpus: Vec<Value> = names.iter().map(|n| st(n, "cpu_pct", json!(0.0))).collect();
            set(&mut d, "containers", json!(names));
            set(&mut d, "mem_bytes", py_sum(&mems));
            set(&mut d, "cpu_pct", py_round(&py_sum(&cpus), 2));
            let img = r.detail.get("image").filter(|v| truthy(v)).cloned().unwrap_or_else(|| {
                if r.kind == "pod" {
                    let imgs: BTreeSet<String> =
                        garr(&r.detail, "members").iter().map(|m| gstr(m, "image")).collect();
                    json!(imgs.into_iter().collect::<Vec<_>>().join(", "))
                } else {
                    Value::Null
                }
            });
            set(&mut d, "image", img);
        }
        resources.push(d);
    }

    // projects (same grouping as the dashboard) + memory per project
    let ui = ui_state(Some(&rs));
    let mut mem_by_id: HashMap<String, Value> = HashMap::new();
    for d in &resources {
        mem_by_id.insert(gstr(d, "id"), gv(d, "mem_bytes"));
    }
    let mut projects: Vec<Value> = Vec::new();
    for p in garr(&ui, "projects") {
        let mut ids: Vec<String> =
            garr(&p, "shared").iter().chain(garr(&p, "other").iter()).map(|x| gstr(x, "id")).collect();
        for w in garr(&p, "worktrees") {
            if truthy(&gv(&w, "pod")) {
                ids.push(gstr(&w["pod"], "id"));
            }
        }
        let config = gv(&p, "config");
        let config = if truthy(&config) { config } else { obj() };
        let name = gstr(&p, "name");
        let shared_services: Vec<Value> = garr(&p, "shared")
            .iter()
            .map(|x| {
                json!({"name": gv(x, "name"), "domain": gv(x, "domain"), "state": gv(x, "status"),
                       "used_by": x["detail"].get("used_by").cloned().unwrap_or(json!([])),
                       "persistent": x["detail"].get("persistent").cloned().unwrap_or(json!(false)),
                       "image": gv(&x["detail"], "image")})
            })
            .collect();
        let svcs = gv(&config, "services");
        let configured_shared: Vec<Value> = if truthy(&svcs) {
            svcs.as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .filter(|s| gstr(s, "scope") == "project")
                .map(|s| gv(s, "name"))
                .collect()
        } else {
            vec![]
        };
        let worktrees: Vec<Value> = garr(&p, "worktrees")
            .iter()
            .map(|w| {
                let pod = gv(w, "pod");
                let pod = if truthy(&pod) { pod } else { obj() };
                let members = garr(&gv(&pod, "detail"), "members");
                let services: Vec<Value> = members
                    .iter()
                    .filter(|m| gstr(m, "kind") == "wt-service")
                    .map(|m| json!({"name": gv(m, "service"), "domain": gv(m, "domain"), "kind": gv(m, "kind")}))
                    .collect();
                let runs: Vec<Value> = members
                    .iter()
                    .filter(|m| gstr(m, "kind") == "run")
                    .map(|m| if truthy(&gv(m, "cmd")) { gv(m, "cmd") } else { gv(m, "name") })
                    .collect();
                json!({"worktree": gv(w, "worktree"), "path": gv(w, "path"),
                       "folder_exists": gv(w, "exists"), "domain": gv(w, "domain"),
                       "profile": gv(w, "profile"), "pod_running": truthy(&gv(w, "pod")),
                       "services": services, "runs": runs})
            })
            .collect();
        let mine: Vec<Value> = resources.iter().filter(|x| gv(x, "project") == gv(&p, "name")).cloned().collect();
        let meta = crate::rules::project_meta(Some(&name));
        let mem = py_sum(ids.iter().map(|i| mem_by_id.get(i).unwrap_or(&Value::Null)).collect::<Vec<_>>());
        projects.push(json!({
            "name": gv(&p, "name"),
            "config_file": gv(&config, "file"),
            "profiles": config.get("profiles").cloned().unwrap_or_else(obj),
            "shared_services": shared_services,
            "configured_shared": configured_shared,
            "worktrees": worktrees,
            "unmanaged": garr(&p, "other").iter().map(|x| gv(x, "id")).collect::<Vec<_>>(),
            "namespace": ns_summary(&mine),
            "origin": gv(&meta, "origin"),
            "owner": gv(&p, "owner"), "namespace_domain": gv(&p, "ns"),
            "domain_policy": gv(&meta, "domains"),
            "mem_bytes": mem,
        }));
    }

    let st = load_state();
    let now = now_ts();
    let mut domains: Vec<Value> = Vec::new();
    if let Value::Object(m) = &st {
        for (t, v) in m {
            if truthy(&gv(v, "domain")) {
                domains.push(json!({"domain": gv(v, "domain"), "project": gv(v, "repo"),
                                    "worktree": gv(v, "worktree"), "path": t, "profile": gv(v, "profile"),
                                    "claimed_at": gv(v, "claimed_at"), "last_up": gv(v, "last_up"),
                                    "stale": !Path::new(t).is_dir()}));
            }
        }
    }

    // drift
    let running_pods: HashSet<String> = resources
        .iter()
        .filter(|d| gstr(d, "kind") == "pod")
        .map(|d| match d.get("folder") {
            Some(Value::String(s)) => s.clone(),
            _ => "\0none".into(),
        })
        .collect();
    let mut idle_wt: Vec<Value> = Vec::new();
    for dm in &domains {
        if gb(dm, "stale") || running_pods.contains(&gstr(dm, "path")) {
            continue;
        }
        let rf = if truthy(&gv(dm, "last_up")) { gv(dm, "last_up") } else { gv(dm, "claimed_at") };
        let days = if truthy(&rf) { parse_iso(&vstr(&rf)).map(|t| (now - t) / 86400.0) } else { None };
        if let Some(days) = days {
            if days > STALE_POD_DAYS as f64 {
                idle_wt.push(json!({"domain": gv(dm, "domain"), "path": gv(dm, "path"),
                                    "days_without_pod": round_f(days, 1)}));
            }
        }
    }
    let mut by_image: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for d in &resources {
        if gstr(d, "kind") == "project" && truthy(&gv(d, "image")) {
            by_image.entry(vstr(&d["image"])).or_default().insert(vstr(&gv(d, "project")));
        }
    }
    let net_of = |d: &Value| -> Value { gv(&gv(d, "detail"), "net") };
    let drift = json!({
        "services_not_in_config": resources.iter()
            .filter(|d| matches!(gstr(d, "kind").as_str(), "project" | "global")
                    && gstr(d, "reason") == "no longer in the config")
            .map(|d| gv(d, "id")).collect::<Vec<_>>(),
        "stale_domain_claims": domains.iter().filter(|d| gb(d, "stale"))
            .map(|d| json!({"domain": gv(d, "domain"), "path": gv(d, "path")})).collect::<Vec<_>>(),
        "worktrees_without_pod": idle_wt,
        "auto_registered_unreviewed": crate::rules::unreviewed_rules(None).iter()
            .map(|x| json!({"project": gv(x, "project"), "rule": gv(x, "name"),
                            "launcher": if truthy(&gv(x, "launcher")) { gv(x, "launcher") } else { gv(x, "match") },
                            "first_seen": gv(x, "first_seen")})).collect::<Vec<_>>(),
        "global_candidates": by_image.iter().filter(|(_, ps)| ps.len() >= 2)
            .map(|(i, ps)| json!({"image": i, "projects": ps.iter().collect::<Vec<_>>()})).collect::<Vec<_>>(),
        "outside_namespace": resources.iter().filter(|d| gstr(&net_of(d), "scope") == "outside")
            .map(|d| { let n = net_of(d); json!({"id": gv(d, "id"), "project": gv(d, "project"),
                       "worktree": gv(d, "worktree"), "localhost": gv(&n, "localhost"),
                       "expected": gv(&n, "expected"), "fix": gv(&n, "fix")}) }).collect::<Vec<_>>(),
    });

    let kinds = ["pod", "project", "global", "compose", "container", "process"];
    let mut by_status = Map::new();
    for k in ["active", "idle", "orphan", "unknown"] {
        by_status.insert(k.into(), json!(resources.iter().filter(|d| gstr(d, "status") == k).count()));
    }
    let mut by_kind = Map::new();
    for k in kinds {
        by_kind.insert(k.into(), json!(resources.iter().filter(|d| gstr(d, "kind") == k).count()));
    }
    let cont: Vec<&Value> = resources.iter().filter(|d| gstr(d, "kind") != "process").collect();
    let disk_get = |k: &str| disk.as_ref().map(|d| gv(d, k)).unwrap_or(Value::Null);
    let summary = json!({
        "by_status": by_status, "by_kind": by_kind,
        "containers_mem_bytes": py_sum(cont.iter().map(|d| &d["mem_bytes"]).collect::<Vec<_>>()),
        "containers_cpu_pct": py_round(&py_sum(cont.iter().map(|d| &d["cpu_pct"]).collect::<Vec<_>>()), 2),
        "processes_mem_bytes": py_sum(resources.iter().filter(|d| gstr(d, "kind") == "process")
                                      .map(|d| &d["mem_bytes"]).collect::<Vec<_>>()),
        "docker_disk_bytes": disk_get("total_bytes"),
        "docker_reclaimable_bytes": disk_get("reclaimable_bytes"),
    });

    let ts = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string();
    let mut orphans: Vec<String> =
        resources.iter().filter(|d| gstr(d, "status") == "orphan").map(|d| gstr(d, "id")).collect();
    orphans.sort();
    let mut unknown: Vec<String> =
        resources.iter().filter(|d| gstr(d, "status") == "unknown").map(|d| gstr(d, "id")).collect();
    unknown.sort();
    let mut mem_by_project = Map::new();
    for p in &projects {
        mem_by_project.insert(gstr(p, "name"), gv(p, "mem_bytes"));
    }
    let entry = json!({"ts": ts, "counts": summary["by_status"], "kinds": summary["by_kind"],
                       "orphans": orphans, "unknown": unknown,
                       "mem_by_project": mem_by_project,
                       "disk": {"total": summary["docker_disk_bytes"],
                                "reclaimable": summary["docker_reclaimable_bytes"]}});
    let mut hist = read_history();
    if write_history {
        append_history(&entry);
        hist.push(entry.clone());
        let start = hist.len().saturating_sub(HISTORY_KEEP);
        hist = hist[start..].to_vec();
    } else {
        hist.push(entry.clone());
    }

    // trends
    let mut orphan_trend = Map::new();
    for rid in &orphans {
        let (mut runs, mut first) = (0, Value::Null);
        for h in hist.iter().rev() {
            if garr(h, "orphans").iter().any(|x| x.as_str() == Some(rid)) {
                runs += 1;
                first = gv(h, "ts");
            } else {
                break;
            }
        }
        orphan_trend.insert(rid.clone(), json!({"orphan_runs": runs, "first_seen_orphan": first}));
    }
    let window = if history_n != 0 { py_tail(&hist, history_n) } else { hist.clone() };
    let mut mem_trend = Map::new();
    for (name, cur) in entry["mem_by_project"].as_object().cloned().unwrap_or_default() {
        let hit = window.iter().find(|h| gmap(h, "mem_by_project").contains_key(&name));
        let past = hit.map(|h| h["mem_by_project"][&name].clone()).unwrap_or_else(|| cur.clone());
        let since = hit.map(|h| gv(h, "ts")).unwrap_or_else(|| json!(ts));
        mem_trend.insert(name, json!({"mem_bytes": cur, "change_bytes": num_sub(&cur, &past), "since": since}));
    }

    let mut rep = json!({
        "schema": 1, "generated_at": ts, "host": hostname(),
        "devctl_version": VERSION, "docker": has_docker, "summary": summary,
        "resources": resources, "projects": projects, "domains": domains, "drift": drift,
        "disk": disk.unwrap_or(Value::Null),
        "trends": {"orphans": orphan_trend, "project_mem": mem_trend, "history_lines": hist.len()},
    });
    if history_n != 0 {
        set(&mut rep, "history", Value::Array(py_tail(&hist, history_n)));
    }
    rep
}

pub fn cmd_report(a: &Args) {
    let rep = build_report(a.i("history").unwrap_or(0), !a.b("no_history"));
    if a.b("json") {
        say!("{}", dumps_pretty(&rep));
        return;
    }
    let s = &rep["summary"];
    let c = &s["by_status"];
    say!(
        "devctl report  {}  docker {}",
        vstr(&rep["generated_at"]),
        if gb(&rep, "docker") { "up" } else { "DOWN" }
    );
    let kinds: Vec<String> = s["by_kind"]
        .as_object()
        .map(|m| m.iter().filter(|(_, v)| truthy(v)).map(|(k, v)| format!("{} {}", vstr(v), k)).collect())
        .unwrap_or_default();
    say!(
        "  {} active, {} idle, {} leftover, {} unknown   ({})",
        vstr(&c["active"]),
        vstr(&c["idle"]),
        vstr(&c["orphan"]),
        vstr(&c["unknown"]),
        kinds.join(", ")
    );
    if gb(&rep, "docker") {
        say!(
            "  containers: {} RAM, {}% CPU   docker disk: {} ({} reclaimable)",
            hbytes(&s["containers_mem_bytes"]),
            vstr(&s["containers_cpu_pct"]),
            hbytes(&s["docker_disk_bytes"]),
            hbytes(&s["docker_reclaimable_bytes"])
        );
    }
    let mut left: Vec<Value> = garr(&rep, "resources").into_iter().filter(|d| gstr(d, "status") == "orphan").collect();
    if !left.is_empty() {
        say!("\nleftovers:");
        left.sort_by(|x, y| {
            let fx = -num_f(&x["mem_bytes"]);
            let fy = -num_f(&y["mem_bytes"]);
            fx.partial_cmp(&fy).unwrap_or(std::cmp::Ordering::Equal)
        });
        for d in left.iter().take(8) {
            let t = rep["trends"]["orphans"].get(gstr(d, "id")).cloned().unwrap_or_else(obj);
            let pw: Vec<String> = [gs(d, "project"), gs(d, "worktree")].into_iter().flatten().collect();
            let pw = if pw.is_empty() { "-".to_string() } else { pw.join("/") };
            let runs = t.get("orphan_runs").map(vstr).unwrap_or_else(|| "1".into());
            say!(
                "  {:<34} {:<34} {:>8}  {} old, seen in {} report(s)",
                gstr(d, "id"),
                pw,
                hbytes(&d["mem_bytes"]),
                human(gi(d, "age_s")),
                runs
            );
        }
    }
    let mut busy = garr(&rep, "projects");
    busy.sort_by(|x, y| {
        (-num_f(&x["mem_bytes"])).partial_cmp(&-num_f(&y["mem_bytes"])).unwrap_or(std::cmp::Ordering::Equal)
    });
    busy.truncate(5);
    if busy.iter().any(|p| truthy(&p["mem_bytes"])) {
        say!("\nbusiest projects:");
        for p in &busy {
            if truthy(&p["mem_bytes"]) {
                let ch = rep["trends"]["project_mem"]
                    .get(gstr(p, "name"))
                    .and_then(|x| x.get("change_bytes"))
                    .cloned()
                    .unwrap_or(json!(0));
                let tail = if truthy(&ch) {
                    let f = num_f(&ch);
                    format!("  ({}{} over history)", if f >= 0.0 { "+" } else { "-" }, hbytes(f.abs()))
                } else {
                    String::new()
                };
                say!("  {:<30} {:>8}{}", gstr(p, "name"), hbytes(&p["mem_bytes"]), tail);
            }
        }
    }
    let dr = &rep["drift"];
    let n = |k: &str| garr(dr, k).len();
    let mut notes: Vec<String> = Vec::new();
    if n("services_not_in_config") > 0 {
        notes.push(format!("{} service(s) running but no longer configured", n("services_not_in_config")));
    }
    if n("stale_domain_claims") > 0 {
        notes.push(format!("{} domain claim(s) of deleted worktrees", n("stale_domain_claims")));
    }
    if n("worktrees_without_pod") > 0 {
        notes.push(format!("{} worktree(s) with no pod for >{}d", n("worktrees_without_pod"), STALE_POD_DAYS));
    }
    if n("auto_registered_unreviewed") > 0 {
        notes.push(format!(
            "{} auto-registered rule(s) awaiting review (devctl review)",
            n("auto_registered_unreviewed")
        ));
    }
    if n("outside_namespace") > 0 {
        let ids: Vec<String> = garr(dr, "outside_namespace").iter().take(6).map(|x| gstr(x, "id")).collect();
        notes.push(format!(
            "{} project resource(s) only on localhost, outside their domain namespace: {}  (devctl namespace)",
            n("outside_namespace"),
            ids.join(", ")
        ));
    }
    if n("global_candidates") > 0 {
        let g: Vec<String> = garr(dr, "global_candidates")
            .iter()
            .map(|g| format!("{} in {}", gstr(g, "image"), glist(g, "projects").join(", ")))
            .collect();
        notes.push(format!("could be global: {}", g.join("; ")));
    }
    if !notes.is_empty() {
        say!("\ndrift:\n  {}", notes.join("\n  "));
    }
}

// ======================================================================== ui
pub fn ui_state(rs: Option<&[Resource]>) -> Value {
    let owned;
    let rs: &[Resource] = match rs {
        Some(r) => r,
        None => {
            owned = crate::rules::collect();
            &owned
        }
    };
    let st = load_state();
    // name -> project dict; worktrees kept as a dict (top -> wt) until the end
    let mut projects: Map<String, Value> = Map::new();

    fn proj<'a>(projects: &'a mut Map<String, Value>, name: &str) -> &'a mut Value {
        if !projects.contains_key(name) {
            projects.insert(
                name.to_string(),
                json!({"name": name, "config": null, "worktrees": {}, "shared": [], "other": [],
                       "owner": project_owner(Some(name), None), "ns": project_ns(name, None)}),
            );
        }
        projects.get_mut(name).unwrap()
    }

    for f in glob_toml(&PROJECTS_DIR) {
        let stem = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let r = resolve(&stem, None, None, false, None);
        let raw = read_toml(&f);
        let meta = crate::rules::project_meta(Some(&stem));
        let mut profiles = Map::new();
        for (k, v) in gmap(&r, "profiles") {
            profiles.insert(k, v.get("services").cloned().unwrap_or(json!([])));
        }
        let mut services: Vec<Value> = Vec::new();
        for (n, s) in gmap(&r, "services") {
            if gstr(&s, "_from") == "global" {
                continue;
            }
            let scope = gstr(&s, "scope");
            let domain = if scope != "worktree" {
                gv(&gv(&gv(&r, "endpoints"), &n), "host")
            } else {
                json!(format!("{}.<workspace>.{}", slug40(&n), project_ns(&stem, None)))
            };
            services.push(json!({"name": n, "scope": gv(&s, "scope"), "image": gv(&s, "image"),
                                 "ports": svc_ports(&s), "localhost": gb(&s, "localhost"),
                                 "domain": domain}));
        }
        let config = json!({"file": ps(&f), "profiles": profiles,
                            "default_profile": gv(&read_toml(&f), "default_profile"),
                            "services": services});
        let p = proj(&mut projects, &stem);
        let paths = gv(&raw, "paths");
        set(p, "paths", if truthy(&paths) { paths } else { json!([]) });
        set(p, "meta", meta);
        set(p, "description", gv(&raw, "description"));
        set(p, "config", config);
    }
    let ttl = gi(&settings(), "domain_ttl_days").unwrap_or(7);
    if let Value::Object(m) = &st {
        for (top, v) in m {
            if truthy(&gv(v, "repo")) {
                let p = proj(&mut projects, &vstr(&v["repo"]));
                let expires = if truthy(&gv(v, "domain")) { domain_expires_at(v, ttl) } else { None };
                let w = json!({"worktree": gv(v, "worktree"), "path": top, "domain": gv(v, "domain"),
                               "profile": gv(v, "profile"), "exists": Path::new(top).is_dir(), "pod": null,
                               "branch": gv(v, "branch"), "last_up": gv(v, "last_up"),
                               "expires_at": expires.map(|t| json!(t as i64)).unwrap_or(Value::Null)});
                set(entry(p, "worktrees"), top, w);
            }
        }
    }
    let mut global_svcs: Vec<Value> = Vec::new();
    let mut other: Vec<Value> = Vec::new();
    for r in rs {
        let d = r.asdict();
        let project = r.project.clone().filter(|p| !p.is_empty());
        if r.kind == "pod" && project.is_some() {
            let key = r.folder.clone().filter(|f| !f.is_empty()).unwrap_or_else(|| r.id.clone());
            let wts = entry(proj(&mut projects, project.as_deref().unwrap()), "worktrees");
            let wm = wts.as_object_mut().unwrap();
            let w = wm.entry(key).or_insert_with(|| {
                json!({"worktree": r.worktree, "path": r.folder, "domain": r.domain, "profile": null,
                       "exists": r.folder_exists, "pod": null})
            });
            set(w, "pod", d);
        } else if r.kind == "project" && project.is_some() {
            let p = proj(&mut projects, project.as_deref().unwrap());
            if let Some(a) = p["shared"].as_array_mut() {
                a.push(d);
            }
        } else if r.kind == "global" {
            global_svcs.push(d);
        } else if project.is_some() && (r.kind == "compose" || r.kind == "process") {
            let p = proj(&mut projects, project.as_deref().unwrap());
            if let Some(a) = p["other"].as_array_mut() {
                a.push(d);
            }
        } else {
            other.push(d);
        }
    }
    for p in projects.values_mut() {
        let mut wts: Vec<Value> = gmap(p, "worktrees").into_iter().map(|(_, w)| w).collect();
        wts.sort_by(|a, b| {
            let ka = (gstr(a, "worktree") != "main", gstr(a, "worktree"));
            let kb = (gstr(b, "worktree") != "main", gstr(b, "worktree"));
            ka.cmp(&kb)
        });
        set(p, "worktrees", Value::Array(wts));
    }
    let gsv = gv(&read_toml(&GLOBAL_FILE), "services");
    let g = if truthy(&gsv) { gsv.as_object().cloned().unwrap_or_default() } else { Map::new() };
    let mut plist: Vec<Value> = projects.into_iter().map(|(_, v)| v).collect();
    plist.sort_by_key(|p| gstr(p, "name"));
    let mut counts = Map::new();
    for k in ["active", "idle", "orphan", "unknown"] {
        counts.insert(k.into(), json!(rs.iter().filter(|r| r.status == k).count()));
    }
    json!({"generated": strftime("%H:%M:%S"),
           "projects": plist,
           "global": {"running": global_svcs,
                      "config": g.iter().map(|(n, s)| json!({"name": n, "image": gv(s, "image"),
                                                             "ports": svc_ports(s),
                                                             "domain": svc_domain("global", n, "", "")}))
                                 .collect::<Vec<_>>()},
           "other": other,
           "resources": rs.iter().map(|r| r.asdict()).collect::<Vec<_>>(),
           "counts": counts})
}

/// why a dashboard action could not be turned into a command line
#[derive(Debug, PartialEq)]
pub enum ActErr {
    /// KeyError / TypeError: 400 bad request
    Bad,
    /// any other exception (e.g. int("abc")): Python's handler crashes, no JSON reply
    Crash,
}

pub const UI_ACTIONS: [&str; 13] = [
    "stop",
    "kill",
    "assign",
    "project-edit",
    "ignore",
    "accept",
    "project-delete",
    "project-create",
    "note",
    "project-up",
    "project-down",
    "global-up",
    "global-down",
];

/// b[k] (KeyError -> Bad)
fn bk(b: &Value, k: &str) -> Result<Value, ActErr> {
    b.get(k).cloned().ok_or(ActErr::Bad)
}

/// str(b[k])
fn bks(b: &Value, k: &str) -> Result<String, ActErr> {
    bk(b, k).map(|v| vstr(&v))
}

/// str(b.get(k, ""))
fn bget_str(b: &Value, k: &str) -> String {
    b.get(k).map(vstr).unwrap_or_default()
}

/// [x for pth in str(b.get(k, "")).split(",") if pth.strip() for x in (flag, pth.strip())]
fn split_paths(b: &Value, k: &str, flag: &str) -> Vec<String> {
    let mut v = Vec::new();
    for pth in bget_str(b, k).split(',') {
        if !pth.trim().is_empty() {
            v.push(flag.to_string());
            v.push(pth.trim().to_string());
        }
    }
    v
}

fn domains_opt(b: &Value) -> Vec<String> {
    match b.get("domains") {
        Some(Value::String(s)) if s == "required" || s == "optional" => vec!["--domains".into(), s.clone()],
        _ => vec![],
    }
}

/// int(x) as Python does it
fn py_int(v: &Value) -> Result<i64, ActErr> {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else {
                let f = n.as_f64().unwrap_or(f64::NAN);
                if f.is_finite() { Ok(f.trunc() as i64) } else { Err(ActErr::Crash) }
            }
        }
        Value::Bool(b) => Ok(*b as i64),
        Value::String(s) => s.trim().replace('_', "").parse::<i64>().map_err(|_| ActErr::Crash),
        _ => Err(ActErr::Bad),
    }
}

/// UI_ACTIONS[op](b): the devctl command line for a dashboard action
pub fn ui_action(op: &str, b: &Value) -> Result<Vec<String>, ActErr> {
    let s = |x: &str| x.to_string();
    Ok(match op {
        "stop" => vec![s("stop"), bks(b, "id")?],
        "kill" => {
            let mut v = vec![s("kill"), py_int(&bk(b, "pid")?)?.to_string(), s("--tree")];
            if gb(b, "force") {
                v.push(s("--force"));
            }
            v
        }
        "assign" => {
            let mut v = vec![s("assign"), bks(b, "id")?];
            if bget_str(b, "project").trim().is_empty() {
                v.push(s("--clear"));
            } else {
                v.push(bks(b, "project")?);
                v.push(s("--create"));
                if gb(b, "workspace") {
                    v.push(s("--workspace"));
                    v.push(bks(b, "workspace")?);
                }
            }
            v
        }
        "project-edit" => {
            let mut v = vec![s("project"), s("paths"), bks(b, "name")?];
            v.extend(domains_opt(b));
            v.extend(split_paths(b, "add", "--path"));
            let remove: Vec<String> = match b.get("remove") {
                None => vec![],
                Some(Value::Array(a)) => a.iter().map(vstr).collect(),
                Some(Value::String(st)) => st.chars().map(|c| c.to_string()).collect(),
                Some(Value::Object(m)) => m.keys().cloned().collect(),
                Some(_) => return Err(ActErr::Bad),
            };
            for pth in remove {
                v.push(s("--remove-path"));
                v.push(pth);
            }
            match b.get("desc") {
                None | Some(Value::Null) => {}
                Some(d) => {
                    v.push(s("--desc"));
                    v.push(vstr(d));
                }
            }
            v
        }
        "ignore" => vec![s("ignore"), bks(b, "pattern")?],
        "accept" => {
            let mut v = vec![s("accept"), bks(b, "id")?];
            if gb(b, "clear") {
                v.push(s("--clear"));
            }
            v
        }
        "project-delete" => vec![s("project"), s("delete"), bks(b, "name")?, s("--force")],
        "project-create" => {
            let mut v = vec![s("project"), s("create"), bks(b, "name")?];
            v.extend(split_paths(b, "paths", "--path"));
            if gb(b, "desc") {
                v.push(s("--desc"));
                v.push(bks(b, "desc")?);
            }
            v.extend(domains_opt(b));
            v
        }
        "note" => {
            let mut v = vec![s("note"), bks(b, "id")?];
            if bget_str(b, "text").trim().is_empty() {
                v.push(s("--clear"));
            } else {
                v.push(s("--"));
                v.push(bks(b, "text")?.chars().take(300).collect());
            }
            v
        }
        "project-up" => vec![s("project"), s("up"), bks(b, "service")?, s("--repo"), bks(b, "repo")?],
        "project-down" => {
            vec![s("project"), s("down"), bks(b, "service")?, s("--repo"), bks(b, "repo")?, s("--force")]
        }
        "global-up" => vec![s("global"), s("up"), bks(b, "service")?],
        "global-down" => vec![s("global"), s("down"), bks(b, "service")?, s("--force")],
        _ => return Err(ActErr::Bad),
    })
}

pub const UI_HTML: &str = include_str!("ui.html");

static UI_STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn ui_on_signal(_: libc::c_int) {
    UI_STOP.store(true, Ordering::SeqCst);
}

/// secrets.token_urlsafe(n)
fn token_urlsafe(n: usize) -> String {
    let mut bytes = vec![0u8; n];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut bytes);
    }
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for ch in bytes.chunks(3) {
        let b = [ch[0], *ch.get(1).unwrap_or(&0), *ch.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        let chars = ch.len() + 1;
        for i in 0..chars {
            out.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

/// webbrowser.open(url)
fn open_browser(url: &str) {
    let prog = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    if let Ok(mut ch) = std::process::Command::new(prog)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        std::thread::spawn(move || {
            let _ = ch.wait();
        });
    }
}

fn header(req: &tiny_http::Request, name: &str) -> Option<String> {
    req.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str().to_string())
}

fn send(req: tiny_http::Request, code: u16, body: impl Into<Vec<u8>>, ctype: &str) {
    let resp = tiny_http::Response::from_data(body.into())
        .with_status_code(code)
        .with_header(tiny_http::Header::from_bytes("Content-Type", ctype).unwrap())
        .with_header(tiny_http::Header::from_bytes("Cache-Control", "no-store").unwrap());
    let _ = req.respond(resp);
}

fn send_json(req: tiny_http::Request, code: u16, body: impl Into<Vec<u8>>) {
    send(req, code, body, "application/json")
}

/// BaseHTTPRequestHandler.send_error(501, "Unsupported method (...)")
fn send_unsupported(req: tiny_http::Request) {
    let method = req.method().as_str().to_string();
    let body = format!(
        "<!DOCTYPE HTML>\n<html lang=\"en\">\n    <head>\n        <meta charset=\"utf-8\">\n        \
         <title>Error response</title>\n    </head>\n    <body>\n        <h1>Error response</h1>\n        \
         <p>Error code: 501</p>\n        <p>Message: Unsupported method ('{method}').</p>\n        \
         <p>Error code explanation: 501 - Server does not support this operation.</p>\n    </body>\n</html>\n"
    );
    let resp = tiny_http::Response::from_data(if method == "HEAD" { vec![] } else { body.into_bytes() })
        .with_status_code(501)
        .with_header(tiny_http::Header::from_bytes("Content-Type", "text/html;charset=utf-8").unwrap())
        .with_header(tiny_http::Header::from_bytes("Connection", "close").unwrap());
    let _ = req.respond(resp);
}

fn ui_handle(mut req: tiny_http::Request, page: &str, token: &str) {
    let host = header(&req, "Host").unwrap_or_default();
    let ok_host = matches!(host.split(':').next().unwrap_or(""), "127.0.0.1" | "localhost" | UI_DOMAIN);
    let path = req.url().to_string();
    match req.method() {
        tiny_http::Method::Get => {
            if !ok_host {
                return send_json(req, 403, "{}");
            }
            if path == "/" {
                return send(req, 200, page.as_bytes().to_vec(), "text/html; charset=utf-8");
            }
            if path.starts_with("/api/trace?pid=") {
                let arg = path.split_once('=').map(|x| x.1).unwrap_or("");
                let Ok(pid) = arg.trim().replace('_', "").parse::<i64>() else {
                    return send_json(req, 404, r#"{"error":"no such process"}"#);
                };
                // trace_pid dies (SystemExit) on a missing process: check first, the same way
                let f = out(&[
                    "ps",
                    "-ww",
                    "-o",
                    "pid=,ppid=,pgid=,user=,etime=,tty=,%cpu=,rss=,args=",
                    "-p",
                    &pid.to_string(),
                ]);
                if f.split_whitespace().next().is_none() {
                    return send_json(req, 404, r#"{"error":"no such process"}"#);
                }
                let t = crate::procs::trace_pid(pid, &settings());
                return send_json(req, 200, dumps(&t));
            }
            if path == "/api/usage" {
                let rep_ = build_report(0, false);
                let mut usage = Map::new();
                for d in garr(&rep_, "resources") {
                    usage.insert(gstr(&d, "id"), json!({"mem": gv(&d, "mem_bytes"), "cpu": gv(&d, "cpu_pct")}));
                }
                let mut projects = Map::new();
                for p in garr(&rep_, "projects") {
                    projects.insert(gstr(&p, "name"), gv(&p, "mem_bytes"));
                }
                return send_json(
                    req,
                    200,
                    dumps(&json!({"summary": rep_["summary"], "docker": rep_["docker"], "usage": usage,
                                  "projects": projects, "drift": rep_["drift"]})),
                );
            }
            if path == "/api/state" {
                reset_docker();
                return send_json(req, 200, dumps(&ui_state(None)));
            }
            send_json(req, 404, "{}")
        }
        tiny_http::Method::Post => {
            if !ok_host || header(&req, "X-Devctl-Token").as_deref() != Some(token) {
                return send_json(req, 403, r#"{"error":"forbidden"}"#);
            }
            if path != "/api/action" {
                return send_json(req, 404, "{}");
            }
            let mut body = Vec::new();
            let _ = req.as_reader().read_to_end(&mut body);
            let argv = match serde_json::from_slice::<Value>(&body) {
                Err(_) => Err(ActErr::Bad),
                Ok(b) => match &b {
                    Value::Object(m) => match m.get("op") {
                        None => Err(ActErr::Bad),
                        Some(op) => match op {
                            Value::String(o) => ui_action(o, &b),
                            // unhashable op (list/dict) -> TypeError; other values aren't a key
                            _ => Err(ActErr::Bad),
                        },
                    },
                    _ => Err(ActErr::Bad),
                },
            };
            let argv = match argv {
                Ok(v) => v,
                Err(ActErr::Bad) => return send_json(req, 400, r#"{"error":"bad request"}"#),
                Err(ActErr::Crash) => return, // Python's handler raises: connection dropped
            };
            let mut cmd = vec![SELF.clone()];
            cmd.extend(argv);
            let r = run_with(
                &cmd,
                false,
                &RunOpts { env: vec![("DEVCTL_AUTHOR".into(), "user (dashboard)".into())], ..Default::default() },
            );
            let output = format!("{}{}", r.stdout, r.stderr).trim().to_string();
            send_json(req, 200, dumps(&json!({"ok": r.code == 0, "output": output})))
        }
        _ => send_unsupported(req),
    }
}

fn proxy_owner() -> Option<Vec<String>> {
    let r = run(
        &["docker", "inspect", "-f", "{{index .Config.Labels \"devctl.ui-pid\"}}|{{.State.Running}}", UI_PROXY],
        false,
    );
    if r.code == 0 {
        Some(r.stdout.trim().split('|').map(String::from).collect())
    } else {
        None
    }
}

fn start_proxy(port: i64, me: &str) -> bool {
    // an OrbStack container named by the domain label forwards http://devctl.local -> this server.
    // It carries our pid: an older dashboard shutting down must not remove a newer one's proxy.
    run(&["docker", "rm", "-f", UI_PROXY], false);
    let r = run(
        &[
            "docker".to_string(),
            "run".into(),
            "-d".into(),
            "--name".into(),
            UI_PROXY.into(),
            "--restart".into(),
            "no".into(),
            "--label".into(),
            "devctl.kind=ui".into(),
            "--label".into(),
            format!("dev.orbstack.domains={UI_DOMAIN}"),
            "--label".into(),
            format!("devctl.ports={port}"),
            "--label".into(),
            format!("devctl.ui-pid={me}"),
            "alpine/socat".into(),
            "TCP-LISTEN:80,fork,reuseaddr".into(),
            format!("TCP:host.docker.internal:{port}"),
        ],
        false,
    );
    r.code == 0
}

/// make sure http://devctl.local reaches this dashboard. Returns true when our
/// proxy is running. Re-checks Docker each time (the cached answer may be from
/// before OrbStack started) and takes over a proxy whose dashboard is gone.
fn ensure_proxy(port: i64, me: &str) -> bool {
    reset_docker();
    if !docker_ok() {
        return false;
    }
    let restart = match proxy_owner() {
        None => true,
        Some(o) => {
            let owner = o.first().map(String::as_str).unwrap_or("");
            let running = o.get(1).map(String::as_str) == Some("true");
            if owner == me {
                !running
            } else {
                ui_proxy_stale(Some(owner))
            }
        }
    };
    if restart {
        return start_proxy(port, me);
    }
    proxy_owner().is_some_and(|o| o.first().map(String::as_str) == Some(me))
}

fn ui_port(a: Option<&Args>) -> i64 {
    match a.and_then(|a| a.i("port")) {
        Some(p) if p != 0 => p,
        _ => gi(&settings(), "ui_port").unwrap_or(7777),
    }
}

fn port_answers(port: i64) -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port as u16));
    std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok()
}

/// serve the dashboard on 127.0.0.1:port and, with `domain`, at http://devctl.local.
/// `embedded`: run inside the daemon (no signal handlers, nothing printed but errors);
/// returns only if the port is taken. Otherwise it runs until Ctrl-C / SIGTERM.
pub fn serve_ui(port: i64, domain: bool, embedded: bool, open: bool) {
    let token = token_urlsafe(16);
    let page = Arc::new(UI_HTML.replace("__TOKEN__", &token));
    let token = Arc::new(token);

    let srv = match tiny_http::Server::http(("127.0.0.1", port as u16)) {
        Ok(s) => s,
        Err(e) if embedded => {
            eprintln!("devctl daemon: dashboard not served, port {port} is taken ({e})");
            return;
        }
        Err(e) => die(&format!("{e}")),
    };
    let url = format!("http://127.0.0.1:{port}/");
    let me = std::process::id().to_string();
    let proxied = Arc::new(AtomicBool::new(false));

    if domain {
        // at login OrbStack may still be starting: try now, then keep trying.
        // The same loop self-heals: it recreates the proxy if it disappears
        // (removed, docker restarted…) or if its owner dashboard is gone, but
        // leaves it alone while another live dashboard owns it.
        proxied.store(ensure_proxy(port, &me), Ordering::SeqCst);
        let (me2, proxied2) = (me.clone(), proxied.clone());
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(if proxied2.load(Ordering::SeqCst) { 15 } else { 5 }));
            let ok = ensure_proxy(port, &me2);
            if ok && !proxied2.swap(true, Ordering::SeqCst) && !embedded {
                say!("devctl ui now also on http://{UI_DOMAIN}/");
            }
            if !ok {
                proxied2.store(false, Ordering::SeqCst);
            }
        });
    }
    if !embedded {
        unsafe {
            libc::signal(libc::SIGTERM, ui_on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t);
            libc::signal(libc::SIGINT, ui_on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t);
        }
        let is_proxied = proxied.load(Ordering::SeqCst);
        let shown = if is_proxied { format!("http://{UI_DOMAIN}/") } else { url.clone() };
        say!(
            "devctl ui on {}{}  (Ctrl-C to stop)",
            shown,
            if is_proxied {
                format!("  (also {url})")
            } else if domain {
                format!("  (http://{UI_DOMAIN}/ once Docker is up)")
            } else {
                String::new()
            }
        );
        if open {
            open_browser(&shown);
        }
    } else {
        say!(
            "devctl daemon: dashboard on {url}{}",
            if domain { format!(" (and http://{UI_DOMAIN}/ while Docker runs)") } else { String::new() }
        );
        crate::rules::flush_out();
    }
    while !UI_STOP.load(Ordering::SeqCst) {
        match srv.recv_timeout(Duration::from_millis(200)) {
            Ok(Some(req)) => {
                let (page, token) = (page.clone(), token.clone());
                std::thread::spawn(move || ui_handle(req, &page, &token));
            }
            Ok(None) => {}
            Err(_) => {
                if UI_STOP.load(Ordering::SeqCst) {
                    break;
                }
            }
        }
    }
    let o = if domain { proxy_owner() } else { None };
    if let Some(o) = o {
        if o[0] == me {
            // only our own proxy
            run(&["docker", "rm", "-f", UI_PROXY], false);
        }
    }
}

/// the dashboard runs inside the background daemon; this starts it in the
/// daemon (thread) — called by `devctl daemon` unless --no-ui
pub fn spawn_ui_in_daemon() {
    let port = ui_port(None);
    std::thread::spawn(move || serve_ui(port, true, true, false));
}

pub fn cmd_ui(a: &Args) {
    let port = ui_port(Some(a));
    // the background daemon normally serves it already: just open it
    if port_answers(port) {
        let shown = match proxy_owner() {
            Some(o) if o.get(1).map(String::as_str) == Some("true") && !a.b("no_domain") => {
                format!("http://{UI_DOMAIN}/")
            }
            _ => format!("http://127.0.0.1:{port}/"),
        };
        say!("devctl ui is already running (the background daemon serves it): {shown}");
        if !a.b("no_open") {
            open_browser(&shown);
        }
        return;
    }
    serve_ui(port, !a.b("no_domain"), false, !a.b("no_open"));
}
