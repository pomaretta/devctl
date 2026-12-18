//! `devctl update`: replace this binary with a GitHub release, and refresh what the installer
//! put next to it (agent instructions, skills, the launchd watcher).
//! `devctl _install …`: the small file edits install.sh needs (JSON / TOML / markdown blocks),
//! so the installer has no Python or jq dependency.
use crate::util::*;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// owner/name of the GitHub repository releases come from
pub fn repo() -> String {
    env("DEVCTL_REPO").unwrap_or_else(|| "pomaretta/devctl".into())
}

/// the release asset built for this machine (see .github/workflows/release.yml)
pub fn target() -> &'static str {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "aarch64-apple-darwin"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "x86_64-apple-darwin"
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "aarch64-unknown-linux-musl"
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "x86_64-unknown-linux-musl"
    } else {
        "unknown"
    }
}

fn curl(args: &[&str]) -> Run {
    let mut c: Vec<String> = strs(&["curl", "-fsSL", "--retry", "2", "--connect-timeout", "10"]);
    if let Some(tok) = env("GITHUB_TOKEN").or_else(|| env("GH_TOKEN")) {
        if args.iter().any(|a| a.starts_with("https://api.github.com/")) {
            c.push("-H".into());
            c.push(format!("Authorization: Bearer {tok}"));
        }
    }
    c.extend(args.iter().map(|s| s.to_string()));
    run(&c, false)
}

/// tag of the latest release (vX.Y.Z)
pub fn latest_tag() -> Result<String, String> {
    let url = format!("https://api.github.com/repos/{}/releases/latest", repo());
    let r = curl(&["-H", "Accept: application/vnd.github+json", &url]);
    if r.code == 127 {
        return Err("curl is required".into());
    }
    if r.ok() {
        if let Some(t) = serde_json::from_str::<Value>(&r.stdout).ok().and_then(|v| gs(&v, "tag_name")) {
            return Ok(t);
        }
    }
    // API rate-limited or unavailable: follow the /releases/latest redirect instead
    let page = format!("https://github.com/{}/releases/latest", repo());
    let r = curl(&["-o", "/dev/null", "-w", "%{url_effective}", &page]);
    match r.stdout.trim().rsplit_once("/tag/") {
        Some((_, t)) if r.ok() && !t.is_empty() => Ok(t.to_string()),
        _ => Err(format!("no release found at https://github.com/{}/releases", repo())),
    }
}

fn bare(v: &str) -> &str {
    v.trim().trim_start_matches('v')
}

/// (major, minor, patch, is_release) for comparisons; pre-releases/dev builds sort before releases
fn semver(v: &str) -> (u64, u64, u64, bool) {
    let v = bare(v);
    let (core, pre) = match v.split_once('-') {
        Some((c, _)) => (c, true),
        None => (v, false),
    };
    let mut n = core.split('.').map(|x| x.parse::<u64>().unwrap_or(0));
    (n.next().unwrap_or(0), n.next().unwrap_or(0), n.next().unwrap_or(0), !pre)
}

pub fn cmd_update(a: &Args) {
    if target() == "unknown" {
        die("no release is built for this platform: build from source (cargo install --git https://github.com/pomaretta/devctl)");
    }
    let wanted = a.s("version").filter(|v| !v.is_empty());
    let tag = match &wanted {
        Some(v) => if v.starts_with('v') { v.clone() } else { format!("v{v}") },
        None => latest_tag().unwrap_or_else(|e| die(&e)),
    };
    let newer = semver(&tag) > semver(VERSION);
    let same = bare(&tag) == bare(VERSION);
    if a.b("check") {
        if same {
            say!("devctl {} is up to date", VERSION);
        } else if newer {
            say!("devctl {} is available (you have {}): run `devctl update`", bare(&tag), VERSION);
        } else {
            say!("devctl {} is installed; the latest release is {}", VERSION, bare(&tag));
        }
        return;
    }
    if same && !a.b("force") {
        say!("devctl {} is up to date", VERSION);
        return;
    }
    if !newer && wanted.is_none() && !a.b("force") {
        say!("devctl {} is newer than the latest release ({}): nothing to do (--force installs it anyway)", VERSION, bare(&tag));
        return;
    }
    let exe = PathBuf::from(&*SELF);
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let asset = format!("devctl-{}.tar.gz", target());
    let url = format!("https://github.com/{}/releases/download/{}/{}", repo(), tag, asset);
    let tmp = std::env::temp_dir().join(format!("devctl-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap_or_else(|e| die(&format!("{}: {e}", tmp.display())));
    let cleanup = Cleanup(tmp.clone());
    say!("downloading devctl {} ({})", bare(&tag), target());
    let tgz = tmp.join(&asset);
    let r = curl(&["-o", &ps(&tgz), &url]);
    if !r.ok() {
        die(&format!("download failed: {url}\n{}", r.stderr.trim()));
    }
    // checksum published next to the asset
    let r = curl(&[&format!("{url}.sha256")]);
    if r.ok() {
        let want = r.stdout.split_whitespace().next().unwrap_or("").to_lowercase();
        let got = sha256_file(&tgz).unwrap_or_default();
        if want.is_empty() || want != got {
            die(&format!("checksum mismatch for {asset}: expected {want}, got {got}"));
        }
    } else {
        say!("  (no checksum published for {asset}: skipped verification)");
    }
    let x = tmp.join("x");
    let _ = std::fs::create_dir_all(&x);
    run(&["tar", "-xzf", &ps(&tgz), "-C", &ps(&x)], true);
    let src = find_release_root(&x).unwrap_or_else(|| die(&format!("{asset} has no devctl binary")));
    let new_bin = src.join("devctl");
    // the new binary must run here before it replaces this one
    let v = run(&[ps(&new_bin).as_str(), "--version"], false);
    if !v.ok() {
        die(&format!("the downloaded devctl does not run on this machine: {}", v.stderr.trim()));
    }
    let staged = dir.join(".devctl.update");
    if let Err(e) = std::fs::copy(&new_bin, &staged) {
        die(&format!("can't write to {}: {e} (reinstall with the install script, or run with permission)", dir.display()));
    }
    set_mode(&staged, 0o755);
    if let Err(e) = std::fs::rename(&staged, &exe) {
        let _ = std::fs::remove_file(&staged);
        die(&format!("can't replace {}: {e}", exe.display()));
    }
    say!("devctl {} → {}", bare(&tag), exe.display());
    refresh_support_files(&src, &exe);
    drop(cleanup);
    say!("updated: {} → {}", VERSION, v.stdout.trim().rsplit(' ').next().unwrap_or(bare(&tag)));
}

struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn find_release_root(x: &Path) -> Option<PathBuf> {
    if x.join("devctl").is_file() {
        return Some(x.to_path_buf());
    }
    std::fs::read_dir(x).ok()?.filter_map(|e| e.ok()).map(|e| e.path()).find(|p| p.join("devctl").is_file())
}

fn set_mode(p: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode));
}

fn sha256_file(p: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let data = std::fs::read(p).ok()?;
    Some(Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect())
}

fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let to = dst.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &to)?;
        } else {
            std::fs::copy(e.path(), &to)?;
        }
    }
    Ok(())
}

/// what the installer copied besides the binary: refreshed only where it is installed already
fn refresh_support_files(src: &Path, exe: &Path) {
    let share = DATA_DIR.clone();
    let agents = src.join("agents");
    if agents.is_dir() {
        let dst = share.join("agents");
        let _ = std::fs::remove_dir_all(&dst);
        if copy_dir(&agents, &dst).is_ok() {
            say!("  agent instructions → {}", dst.display());
        }
        let skills = HOME.join(".claude/skills");
        for s in ["devctl", "devctl-setup"] {
            if skills.join(s).is_dir() && agents.join("skills").join(s).is_dir() {
                let _ = std::fs::remove_dir_all(skills.join(s));
                let _ = copy_dir(&agents.join("skills").join(s), &skills.join(s));
            }
        }
        if let Ok(md) = std::fs::read_to_string(agents.join("AGENTS.md")) {
            for f in [HOME.join(".codex/AGENTS.md"), HOME.join(".gemini/GEMINI.md")] {
                if std::fs::read_to_string(&f).map(|s| s.contains(BLOCK_START)).unwrap_or(false) {
                    add_block(&f, &md);
                }
            }
            let kiro = HOME.join(".kiro/steering/devctl.md");
            if kiro.exists() {
                let _ = std::fs::write(&kiro, format!("---\ninclusion: always\n---\n\n{md}"));
            }
        }
    }
    if let Some(v) = run(&[ps(exe).as_str(), "--version"], false).stdout.split_whitespace().last() {
        let _ = std::fs::create_dir_all(&share);
        let _ = std::fs::write(share.join("version"), format!("{v}\n"));
    }
    // the background agents keep the old binary loaded: restart them
    if cfg!(target_os = "macos") {
        let uid = unsafe { libc::getuid() };
        for (l, what) in [("local.devctl.daemon", "background watcher and dashboard"), ("local.devctl.ui", "dashboard")] {
            if HOME.join(format!("Library/LaunchAgents/{l}.plist")).exists() {
                if run(&["launchctl", "kickstart", "-k", &format!("gui/{uid}/{l}")], false).ok() {
                    say!("  restarted the {what} ({l})");
                }
            }
        }
    }
}

// ======================================================= installer helpers
const BLOCK_START: &str = "<!-- devctl:start -->";
const BLOCK_END: &str = "<!-- devctl:end -->";

/// text without the devctl block (and the newline around it)
fn strip_block_text(s: &str) -> String {
    let re = regex::Regex::new(r"(?s)\n?<!-- devctl:start -->.*?<!-- devctl:end -->\n?").unwrap();
    re.replace_all(s, "\n").into_owned()
}

fn strip_block(f: &Path) {
    let Ok(s) = std::fs::read_to_string(f) else { return };
    let s2 = strip_block_text(&s);
    if s2 != s {
        let t = s2.trim();
        let _ = std::fs::write(f, if t.is_empty() { String::new() } else { format!("{t}\n") });
    }
}

/// add or refresh the devctl block in an agent's global instructions file
fn add_block(f: &Path, md: &str) {
    if let Some(p) = f.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    strip_block(f);
    let cur = std::fs::read_to_string(f).unwrap_or_default();
    let sep = if cur.is_empty() { "" } else { "\n" };
    let _ = std::fs::write(f, format!("{cur}{sep}{BLOCK_START}\n{md}\n{BLOCK_END}\n"));
}

fn load_json_file(p: &Path) -> Option<Value> {
    match std::fs::read_to_string(p) {
        Err(_) => Some(obj()),
        Ok(s) if s.trim().is_empty() => Some(obj()),
        Ok(s) => serde_json::from_str(&s).ok(),
    }
}

fn save_json_file(p: &Path, v: &Value) {
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, py_dumps(v, false, Some(2), true));
}

/// SessionStart / SessionEnd hooks in Claude Code's settings.json
fn claude_hooks(p: &Path, op: &str, exe: &str) {
    if op == "remove" && !p.exists() {
        return;
    }
    let Some(mut d) = load_json_file(p) else {
        eprintln!("  ! {} is not valid JSON: left alone", p.display());
        return;
    };
    let hooks = entry(&mut d, "hooks");
    let mine = |h: &Value| gstr(h, "command").contains("devctl hook");
    let events: Vec<String> = hooks.as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
    for ev in events {
        let groups: Vec<Value> = garr(hooks, &ev)
            .into_iter()
            .filter_map(|mut g| {
                let hs: Vec<Value> = garr(&g, "hooks").into_iter().filter(|h| !mine(h)).collect();
                set(&mut g, "hooks", Value::Array(hs.clone()));
                (!hs.is_empty()).then_some(g)
            })
            .collect();
        if groups.is_empty() && op == "remove" {
            hooks.as_object_mut().unwrap().remove(&ev);
        } else {
            set(hooks, &ev, Value::Array(groups));
        }
    }
    if op == "add" {
        for (event, arg) in [("SessionStart", "session-start"), ("SessionEnd", "session-end")] {
            let groups = entry(hooks, event);
            if !groups.is_array() {
                *groups = Value::Array(vec![]);
            }
            groups.as_array_mut().unwrap().push(json!({
                "hooks": [{"type": "command", "command": format!("{exe} hook {arg}"), "timeout": 20}]
            }));
        }
    }
    if hooks.as_object().map(|m| m.is_empty()).unwrap_or(false) {
        d.as_object_mut().unwrap().remove("hooks");
    }
    save_json_file(p, &d);
}

/// the devctl entry under "mcpServers" of a JSON config
fn mcp_json(p: &Path, op: &str, cmd: &str) {
    if op == "remove" && !p.exists() {
        return;
    }
    let Some(mut d) = load_json_file(p) else {
        eprintln!("  ! {} is not valid JSON: left alone", p.display());
        return;
    };
    let srv = entry(&mut d, "mcpServers");
    if op == "add" {
        set(srv, "devctl", json!({"command": cmd, "args": ["mcp"]}));
    } else {
        srv.as_object_mut().unwrap().remove("devctl");
        if srv.as_object().unwrap().is_empty() {
            d.as_object_mut().unwrap().remove("mcpServers");
        }
    }
    save_json_file(p, &d);
}

/// a marked block in ~/.codex/config.toml
fn mcp_codex(p: &Path, op: &str, cmd: &str) {
    if op != "add" && !p.exists() {
        return;
    }
    let s = std::fs::read_to_string(p).unwrap_or_default();
    let re = regex::Regex::new(r"(?s)\n?# devctl:start\n.*?# devctl:end\n?").unwrap();
    let mut s = re.replace_all(&s, "\n").trim().to_string();
    if op == "add" {
        if !s.is_empty() {
            s += "\n\n";
        }
        s += &format!(
            "# devctl:start\n[mcp_servers.devctl]\ncommand = {}\nargs = [\"mcp\"]\n# devctl:end",
            py_dumps(&strv(cmd), false, None, false)
        );
    }
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, if s.is_empty() { s } else { s + "\n" });
}

/// `devctl _install <op> …` (used by install.sh)
///   claude-hooks add|remove SETTINGS [EXE]
///   mcp-json add|remove FILE [EXE]
///   mcp-codex add|remove FILE [EXE]
///   add-block FILE AGENTS_MD
///   strip-block FILE
pub fn cmd_install_helper(a: &Args) {
    let args = a.list("args");
    let arg = |i: usize| args.get(i).cloned().unwrap_or_default();
    let usage = || -> ! { die_code("usage: devctl _install claude-hooks|mcp-json|mcp-codex|add-block|strip-block …", 2) };
    let op = arg(1);
    match arg(0).as_str() {
        "claude-hooks" if op == "add" || op == "remove" => claude_hooks(Path::new(&arg(2)), &op, &arg(3)),
        "mcp-json" if op == "add" || op == "remove" => mcp_json(Path::new(&arg(2)), &op, &arg(3)),
        "mcp-codex" if op == "add" || op == "remove" => mcp_codex(Path::new(&arg(2)), &op, &arg(3)),
        "add-block" if args.len() == 3 => {
            let md = std::fs::read_to_string(arg(2)).unwrap_or_else(|e| die(&format!("{}: {e}", arg(2))));
            add_block(Path::new(&arg(1)), &md)
        }
        "strip-block" if args.len() == 2 => strip_block(Path::new(&arg(1))),
        _ => usage(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare() {
        assert!(semver("v0.2.0") > semver("0.1.0-dev"));
        assert!(semver("v0.1.0") > semver("0.1.0-dev"));
        assert!(semver("v0.1.0") < semver("0.1.1"));
        assert!(semver("v1.0.0") > semver("0.9.9"));
    }

    #[test]
    fn blocks() {
        let s = "intro\n<!-- devctl:start -->\nold\n<!-- devctl:end -->\nafter\n";
        assert_eq!(strip_block_text(s), "intro\nafter\n");
    }
}
