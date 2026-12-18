//! Command line: HELP text, an argparse-compatible parser (Python 3.12 semantics: abbreviations,
//! `--opt=value`, clustered short flags, nargs ? * + REMAINDER, usage/error/help formatting) driven
//! by a declarative table of subcommands, and the dispatch to each command.
use crate::core::*;
use crate::util::*;
use serde_json::{Map, Value};
use std::collections::HashSet;

pub const HELP: &str = r#"devctl: isolate, share and observe local dev resources.

where am I / what's running
  context [--json]                 this worktree: domain, profile, services, endpoints
  ls [--all] [--orphans] [--project P] [--json]
                                   everything running on the machine, leftovers flagged
  ui [--port N] [--no-open] [--no-domain]
                                   open the dashboard, at http://devctl.local (served by the
                                   daemon; without it, this serves it until Ctrl-C)
                                   (and 127.0.0.1:PORT)
  watch [-n S]                     live ls in the terminal
  logs NAME [-f] [--tail N]        logs of a service or background run
  ps [--all] [--project P] [--sort project|mem|cpu|age] [-l] [--orphans] [--json]
                                   project processes running on the Mac itself
                                   (not in containers): owner, ports, entry, memory
  top [--sort cpu|mem] [-n S] [--limit N] [--once]
                                   live CPU/memory of every dev resource
  ports [PORT] [--all] [--json]    who listens on which port (Mac + containers)
  pgrep PATTERN [-l] [--project P] [--kind process|container]
                                   find resources by command, project, note, port…
  pkill PATTERN [--yes] [--force] [--project P] [--kind …]
                                   stop what pgrep matches (dry run without --yes)
  tree [PID|:PORT] [--project P]   process trees, like pstree
  trace PID|:PORT [--json]         who is this: command, entry file, folder, branch,
                                   ports, open project files, parents, children;
                                   a port held by a container resolves to it
  kill PID|:PORT... [--tree] [--force]
                                   SIGTERM (children first with --tree), SIGKILL
                                   after 5 s with --force
  domains [--json] [--prune]       every domain, its owner and when it is released
                                   (--prune: release unused ones now)
  report [--json] [--history N] [--no-history]
                                   snapshot for reporting agents: resources with
                                   memory/CPU, projects, domains, drift, disk,
                                   trends; appends to history.jsonl (read-only)

run things (current worktree)
  up [--profile P] [--domain D]    create/update the pod + active services
  exec [-d] [--name N] [--desc TEXT] [--image I] -- CMD...
                                   run CMD in the pod at <workspace>.<project>.<owner>.local, with
                                   DEVCTL_<SVC>=host:port and your env templates
  env [--json|--dotenv]            the same env, for the host shell: eval "$(devctl env)"
  down [--keep-domain]             remove the pod + worktree services (shared ones stay)
                                   and release the domain

setup (per repo)
  init [--central] [--no-global-ignore]
                                   create <repo>/.devctl/project.toml (untracked; .devctl/ is added
                                   to your global gitignore), shared by all worktrees
  daemon [--interval S] [--once] [--no-ui]
                                   background watcher (installed as a launchd agent): records who
                                   creates containers; writes rules for new project processes;
                                   releases unused domains; serves the dashboard
  review [--project P] [--json] | review --done PROJECT NAME
                                   auto-registered rules waiting for an agent (or you) to review
  register TARGET [NAME] [--localhost] [--desc T] [--match RE] [--launcher RE] [--project P] [--anywhere]
                                   remember something you start by hand (PID, :PORT, compose, container)
                                   as [processes.NAME]: recognised automatically every time it runs

projects
  project create NAME [--path DIR]... [--desc T] [--domains required|optional] [--owner O]
                                   a project; processes/folders under DIR belong to it
  project paths NAME --path DIR | --remove-path DIR
  project delete NAME --force      remove its config
  ignore [REGEX] [--remove]        hide host processes (e.g. desktop apps) from every view
  namespace [--project P] [--all] [--json] [--strict]
                                   which project resources answer on their domain and which
                                   only on localhost (a misconfiguration to fix); --strict exits 1
  accept TARGET [--project setup] [--clear]
                                   you run this on purpose (e.g. Ollama): file it under the
                                   "setup" project; never a leftover, localhost is fine
  assign TARGET PROJECT [--workspace W] [--create] | assign TARGET --clear
                                   attach a process/container (ID, PID, :PORT) to a project

shared services
  project ls|up|down|rm [SVC...] [--repo R] [--force] [--all]
  global  ls|up|down|rm [SVC...] [--force]

configure (writes ~/.config/devctl/…; --to project|worktree|global, --repo R)
  service add NAME --image I [--scope worktree|project|global] [--port N]...
              [--env K=V]... [--volume V]... [--command C] [--persistent] [--localhost]
  service add NAME --external HOST:PORT
  service rm NAME... | service ls [--json]
  profile add NAME --services a,b [--env K=V]... [--exec-image I] [--default]
  profile use NAME|none | profile rm NAME | profile ls
  set KEY VALUE | unset KEY        e.g. set exec_image node:22
                                        set env.DATABASE_URL 'postgres://u@${postgres}/app'
  config [show|path|projects] [--json] [--repo R]
                                   path: config (~/.config/devctl), data (~/.local/share/devctl:
                                   notes, assignments), state (~/.local/state/devctl). Follows
                                   XDG_CONFIG_HOME/XDG_DATA_HOME/XDG_STATE_HOME; overrides
                                   DEVCTL_HOME / DEVCTL_DATA / DEVCTL_STATE

domains
  domain [check NAME | set NAME | release]

describe things (shown in ls, ps, ports, top, ui, report)
  note TARGET "what it is for"     TARGET: ID from ls, PID, :PORT or container name
  note TARGET [--clear]            show / remove the note
  notes [--json] [--prune [--yes]] all notes; prune those whose target is gone
  (services: devctl service add NAME … --desc TEXT; background runs: exec -d --desc TEXT)

cleanup
  stop ID...                       IDs from `ls`
  reap [--idle] [--yes]            stop leftovers (dry run without --yes)

integration
  mcp                              MCP server over stdio: devctl as tools for any coding agent
  hook session-start|session-end   agent session hooks (Claude Code, or any agent with hooks)
  agent context                    what an agent should know here (for agents without hooks)
  notify                           notification when leftovers exist (launchd)
  update [--check] [--version TAG] [--force]
                                   update devctl to the latest release (--check: only tell)
"#;

// ===================================================================== argparse model
#[derive(Clone, Copy, PartialEq, Debug)]
enum Nargs {
    One,
    Opt,
    Star,
    Plus,
    Rem,
    Parser,
    N(usize),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Store,
    True,
    False,
    Append,
    Help,
    Version,
    Parsers,
}

#[derive(Clone, Debug)]
struct Act {
    opts: Vec<String>,
    dest: Option<String>, // None = SUPPRESS (help, version)
    kind: Kind,
    nargs: Nargs,
    choices: Option<Vec<String>>,
    int: bool,
    default: Value,
    help: Option<String>,
    metavar: Option<Vec<String>>,
    required: bool,
}

fn base(opts: &[&str], kind: Kind, nargs: Nargs, default: Value) -> Act {
    let opts: Vec<String> = opts.iter().map(|s| s.to_string()).collect();
    let dest = if opts.is_empty() {
        None
    } else {
        let long = opts.iter().find(|o| o.starts_with("--")).unwrap_or(&opts[0]);
        Some(long.trim_start_matches('-').replace('-', "_"))
    };
    Act { opts, dest, kind, nargs, choices: None, int: false, default, help: None, metavar: None, required: false }
}

/// a positional argument
fn pos(dest: &str) -> Act {
    let mut a = base(&[], Kind::Store, Nargs::One, Value::Null);
    a.dest = Some(dest.to_string());
    a
}

/// an option that takes a value
fn opt(opts: &[&str]) -> Act {
    base(opts, Kind::Store, Nargs::One, Value::Null)
}

/// action="store_true"
fn flag(opts: &[&str]) -> Act {
    base(opts, Kind::True, Nargs::N(0), Value::Bool(false))
}

impl Act {
    fn n(mut self, n: Nargs) -> Self {
        self.nargs = n;
        self
    }
    fn ch(mut self, c: &[&str]) -> Self {
        self.choices = Some(c.iter().map(|s| s.to_string()).collect());
        self
    }
    fn int(mut self) -> Self {
        self.int = true;
        self
    }
    fn def(mut self, v: Value) -> Self {
        self.default = v;
        self
    }
    fn help(mut self, h: &str) -> Self {
        self.help = Some(h.to_string());
        self
    }
    fn meta(mut self, m: &[&str]) -> Self {
        self.metavar = Some(m.iter().map(|s| s.to_string()).collect());
        self
    }
    fn append(mut self) -> Self {
        self.kind = Kind::Append;
        self
    }
    fn dest(mut self, d: &str) -> Self {
        self.dest = Some(d.to_string());
        self
    }
    /// action="store_false" (default True unless given)
    fn store_false(mut self) -> Self {
        self.kind = Kind::False;
        self.nargs = Nargs::N(0);
        self.default = Value::Bool(true);
        self
    }
    fn takes_none(&self) -> bool {
        self.nargs == Nargs::N(0)
    }
}

struct Parser {
    prog: String,
    acts: Vec<Act>,
    defaults: Vec<(String, Value)>,
}

type Tuple = (Option<usize>, String, Option<String>, Option<String>);

impl Parser {
    fn new(prog: &str, add_help: bool) -> Self {
        let mut p = Parser { prog: prog.to_string(), acts: vec![], defaults: vec![] };
        if add_help {
            let mut h = base(&["-h", "--help"], Kind::Help, Nargs::N(0), Value::Null);
            h.dest = None;
            h.help = Some("show this help message and exit".into());
            p.acts.push(h);
        }
        p
    }

    fn a(&mut self, mut act: Act) -> &mut Self {
        if act.opts.is_empty() && !matches!(act.nargs, Nargs::Opt | Nargs::Star | Nargs::Rem | Nargs::N(0)) {
            act.required = true;
        }
        self.acts.push(act);
        self
    }

    fn set_defaults(&mut self, pairs: &[(&str, Value)]) -> &mut Self {
        for (k, v) in pairs {
            for act in self.acts.iter_mut() {
                if act.dest.as_deref() == Some(*k) {
                    act.default = v.clone();
                }
            }
            self.defaults.retain(|(d, _)| d != k);
            self.defaults.push((k.to_string(), v.clone()));
        }
        self
    }

    /// `--to` / `--repo`, shared by the configure commands
    fn to_opts(&mut self) -> &mut Self {
        self.a(opt(&["--to"]).ch(&["project", "worktree", "global", "central"]).help(
            "project: the repo's .devctl/project.toml if `devctl init` was run, else the \
             central file; central: always ~/.config/devctl/projects/<repo>.toml",
        ));
        self.a(opt(&["--repo"]))
    }

    fn option_map(&self) -> Vec<(String, usize)> {
        let mut m = vec![];
        for (i, a) in self.acts.iter().enumerate() {
            for o in &a.opts {
                m.push((o.clone(), i));
            }
        }
        m
    }

    fn lookup(&self, s: &str) -> Option<usize> {
        self.option_map().into_iter().find(|(o, _)| o == s).map(|(_, i)| i)
    }

    // ------------------------------------------------------------- errors
    fn action_name(&self, i: usize) -> String {
        let a = &self.acts[i];
        if !a.opts.is_empty() {
            a.opts.join("/")
        } else if let Some(m) = &a.metavar {
            m.join(", ")
        } else if let Some(d) = &a.dest {
            d.clone()
        } else {
            format!("{{{}}}", a.choices.clone().unwrap_or_default().join(","))
        }
    }

    fn error(&self, act: Option<usize>, msg: &str) -> ! {
        let message = match act {
            Some(i) => format!("argument {}: {}", self.action_name(i), msg),
            None => msg.to_string(),
        };
        let _ = std::io::Write::flush(&mut std::io::stdout());
        eprint!("{}", self.format_usage());
        eprint!("{}: error: {}\n", self.prog, message);
        std::process::exit(2)
    }

    // ------------------------------------------------------------- parsing
    fn parse_optional(&self, arg: &str) -> Option<Vec<Tuple>> {
        if arg.is_empty() || !arg.starts_with('-') {
            return None;
        }
        if let Some(i) = self.lookup(arg) {
            return Some(vec![(Some(i), arg.to_string(), None, None)]);
        }
        if arg.chars().count() == 1 {
            return None;
        }
        if let Some((os, ex)) = arg.split_once('=') {
            if let Some(i) = self.lookup(os) {
                return Some(vec![(Some(i), os.to_string(), Some("=".into()), Some(ex.to_string()))]);
            }
        }
        let t = self.option_tuples(arg);
        if !t.is_empty() {
            return Some(t);
        }
        static NEG: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| regex::Regex::new(r"^-\d+$|^-\d*\.\d+$").unwrap());
        if NEG.is_match(arg) {
            return None; // no option here looks like a negative number
        }
        if arg.contains(' ') {
            return None;
        }
        Some(vec![(None, arg.to_string(), None, None)])
    }

    fn option_tuples(&self, s: &str) -> Vec<Tuple> {
        let mut res = vec![];
        let (prefix, sep, explicit) = match s.split_once('=') {
            Some((p, e)) => (p.to_string(), Some("=".to_string()), Some(e.to_string())),
            None => (s.to_string(), None, None),
        };
        if s.starts_with("--") {
            for (o, i) in self.option_map() {
                if o.starts_with(&prefix) {
                    res.push((Some(i), o, sep.clone(), explicit.clone()));
                }
            }
        } else {
            let short: String = s.chars().take(2).collect();
            let short_explicit: String = s.chars().skip(2).collect();
            for (o, i) in self.option_map() {
                if o == short {
                    res.push((Some(i), o, Some(String::new()), Some(short_explicit.clone())));
                } else if o.starts_with(&prefix) {
                    res.push((Some(i), o, sep.clone(), explicit.clone()));
                }
            }
        }
        res
    }

    fn nargs_pattern(&self, i: usize) -> String {
        let a = &self.acts[i];
        let option = !a.opts.is_empty();
        match a.nargs {
            Nargs::One => if option { "([A])" } else { "(-*A-*)" }.into(),
            Nargs::Opt => if option { "(A?)" } else { "(-*A?-*)" }.into(),
            Nargs::Star => if option { "(A*)" } else { "(-*[A-]*)" }.into(),
            Nargs::Plus => if option { "(A+)" } else { "(-*A[A-]*)" }.into(),
            Nargs::Rem => if option { "([AO]*)" } else { "(.*)" }.into(),
            Nargs::Parser => if option { "(A[AO]*)" } else { "(-*A[-AO]*)" }.into(),
            Nargs::N(n) => {
                if option {
                    format!("([AO]{{{n}}})")
                } else {
                    format!("((?:-*A){{{n}}}-*)")
                }
            }
        }
    }

    fn match_argument(&self, i: usize, pattern: &str) -> usize {
        let re = regex::Regex::new(&format!("^{}", self.nargs_pattern(i))).unwrap();
        match re.captures(pattern) {
            Some(c) => c.get(1).map(|m| m.len()).unwrap_or(0),
            None => {
                let msg = match self.acts[i].nargs {
                    Nargs::One => "expected one argument".to_string(),
                    Nargs::Opt => "expected at most one argument".to_string(),
                    Nargs::Plus => "expected at least one argument".to_string(),
                    Nargs::N(1) => "expected 1 argument".to_string(),
                    Nargs::N(n) => format!("expected {n} arguments"),
                    _ => "expected one argument".to_string(),
                };
                self.error(Some(i), &msg)
            }
        }
    }

    fn match_partial(&self, positionals: &[usize], pattern: &str) -> Vec<usize> {
        for n in (1..=positionals.len()).rev() {
            let pat: String = positionals[..n].iter().map(|&i| self.nargs_pattern(i)).collect();
            let re = regex::Regex::new(&format!("^{pat}")).unwrap();
            if let Some(c) = re.captures(pattern) {
                let mut result: Vec<usize> =
                    (1..c.len()).map(|g| c.get(g).map(|m| m.len()).unwrap_or(0)).collect();
                let end = c.get(0).unwrap().end();
                if end < pattern.len() && pattern.as_bytes()[end] == b'O' {
                    while result.last() == Some(&0) {
                        result.pop();
                    }
                }
                return result;
            }
        }
        vec![]
    }

    fn get_value(&self, i: usize, s: &str) -> Value {
        if self.acts[i].int {
            match py_int(s) {
                Some(n) => json!(n),
                None => self.error(Some(i), &format!("invalid int value: {}", py_repr(s))),
            }
        } else {
            Value::String(s.to_string())
        }
    }

    fn check_value(&self, i: usize, v: &Value, subs: Option<&[(&'static str, Parser)]>) {
        let a = &self.acts[i];
        let Some(choices) = &a.choices else { return };
        let sv = match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let ok = match subs {
            Some(subs) if a.kind == Kind::Parsers => subs.iter().any(|(n, _)| *n == sv),
            _ => choices.contains(&sv),
        };
        if !ok {
            self.error(
                Some(i),
                &format!("invalid choice: {} (choose from {})", py_repr(&sv), choices.join(", ")),
            );
        }
    }

    fn get_values(&self, i: usize, args: &[String], subs: Option<&[(&'static str, Parser)]>) -> Value {
        let a = &self.acts[i];
        let positional = a.opts.is_empty();
        if args.is_empty() && a.nargs == Nargs::Opt {
            let mut v = if positional { a.default.clone() } else { Value::Null };
            if let Value::String(s) = &v {
                v = self.get_value(i, &s.clone());
                self.check_value(i, &v, subs);
            }
            v
        } else if args.is_empty() && a.nargs == Nargs::Star && positional {
            if !a.default.is_null() {
                self.check_value(i, &a.default, subs);
                a.default.clone()
            } else {
                Value::Array(vec![])
            }
        } else if args.len() == 1 && matches!(a.nargs, Nargs::One | Nargs::Opt) {
            let v = self.get_value(i, &args[0]);
            self.check_value(i, &v, subs);
            v
        } else if a.nargs == Nargs::Rem {
            Value::Array(args.iter().map(|s| self.get_value(i, s)).collect())
        } else if a.nargs == Nargs::Parser {
            let vals: Vec<Value> = args.iter().map(|s| self.get_value(i, s)).collect();
            self.check_value(i, &vals[0], subs);
            Value::Array(vals)
        } else {
            let vals: Vec<Value> = args.iter().map(|s| self.get_value(i, s)).collect();
            for v in &vals {
                self.check_value(i, v, subs);
            }
            Value::Array(vals)
        }
    }

    /// argparse's parse_known_args on `ns`; returns the unrecognized arguments.
    /// `subs` are the subcommand parsers (top-level parser only); `chosen` gets the subcommand name.
    fn parse_known(
        &self,
        args: &[String],
        ns: &mut Map<String, Value>,
        subs: Option<&[(&'static str, Parser)]>,
        chosen: &mut Option<String>,
    ) -> Vec<String> {
        for a in &self.acts {
            if let Some(d) = &a.dest {
                if !ns.contains_key(d) {
                    ns.insert(d.clone(), a.default.clone());
                }
            }
        }
        for (k, v) in &self.defaults {
            if !ns.contains_key(k) {
                ns.insert(k.clone(), v.clone());
            }
        }

        // classify: O option, A argument, - the first `--`
        let mut indices: Vec<(usize, Vec<Tuple>)> = vec![];
        let mut pattern = String::new();
        let mut it = args.iter().enumerate();
        while let Some((i, s)) = it.next() {
            if s == "--" {
                pattern.push('-');
                for _ in it.by_ref() {
                    pattern.push('A');
                }
                break;
            }
            match self.parse_optional(s) {
                None => pattern.push('A'),
                Some(t) => {
                    indices.push((i, t));
                    pattern.push('O');
                }
            }
        }
        let opt_at = |i: usize| indices.iter().find(|(j, _)| *j == i).map(|(_, t)| t.clone());

        let mut seen: HashSet<usize> = HashSet::new();
        let mut extras: Vec<String> = vec![];
        let mut unrec: Vec<String> = vec![];
        let mut positionals: Vec<usize> =
            (0..self.acts.len()).filter(|&i| self.acts[i].opts.is_empty()).collect();

        let mut take_action = |me: &Parser,
                               i: usize,
                               argv: Vec<String>,
                               ns: &mut Map<String, Value>,
                               seen: &mut HashSet<usize>,
                               unrec: &mut Vec<String>,
                               chosen: &mut Option<String>| {
            seen.insert(i);
            let values = me.get_values(i, &argv, subs);
            let a = &me.acts[i];
            match a.kind {
                Kind::Store => {
                    ns.insert(a.dest.clone().unwrap(), values);
                }
                Kind::True => {
                    ns.insert(a.dest.clone().unwrap(), Value::Bool(true));
                }
                Kind::False => {
                    ns.insert(a.dest.clone().unwrap(), Value::Bool(false));
                }
                Kind::Append => {
                    let d = a.dest.clone().unwrap();
                    let mut items = match ns.get(&d) {
                        Some(Value::Array(v)) => v.clone(),
                        _ => vec![],
                    };
                    items.push(values);
                    ns.insert(d, Value::Array(items));
                }
                Kind::Help => {
                    say_str(&me.format_help());
                    exit(0);
                }
                Kind::Version => {
                    say!("devctl {}", VERSION);
                    exit(0);
                }
                Kind::Parsers => {
                    let vals = values.as_array().cloned().unwrap_or_default();
                    let name = vstr(&vals[0]);
                    let rest: Vec<String> = vals[1..].iter().map(vstr).collect();
                    if let Some(d) = &a.dest {
                        ns.insert(d.clone(), Value::String(name.clone()));
                    }
                    *chosen = Some(name.clone());
                    let sub = &subs.unwrap().iter().find(|(n, _)| *n == name).unwrap().1;
                    let mut subns = Map::new();
                    let mut none = None;
                    let left = sub.parse_known(&rest, &mut subns, None, &mut none);
                    for (k, v) in subns {
                        ns.insert(k, v);
                    }
                    unrec.extend(left);
                }
            }
        };

        let consume_positionals = |start: usize,
                                   positionals: &mut Vec<usize>,
                                   ns: &mut Map<String, Value>,
                                   seen: &mut HashSet<usize>,
                                   unrec: &mut Vec<String>,
                                   chosen: &mut Option<String>,
                                   take: &mut dyn FnMut(
            &Parser,
            usize,
            Vec<String>,
            &mut Map<String, Value>,
            &mut HashSet<usize>,
            &mut Vec<String>,
            &mut Option<String>,
        )|
         -> usize {
            let counts = self.match_partial(positionals, &pattern[start..]);
            let mut start = start;
            for (k, &count) in counts.iter().enumerate() {
                let i = positionals[k];
                let mut argv: Vec<String> = args[start..start + count].to_vec();
                match self.acts[i].nargs {
                    Nargs::Parser => {
                        if pattern.as_bytes()[start] == b'-' {
                            argv.remove(0);
                        }
                    }
                    Nargs::Rem => {}
                    _ => {
                        if pattern[start..start + count].contains('-') {
                            if let Some(p) = argv.iter().position(|s| s == "--") {
                                argv.remove(p);
                            }
                        }
                    }
                }
                start += count;
                take(self, i, argv, ns, seen, unrec, chosen);
            }
            positionals.drain(..counts.len());
            start
        };

        let mut start = 0usize;
        let max_opt = indices.iter().map(|(i, _)| *i as i64).max().unwrap_or(-1);
        while (start as i64) <= max_opt {
            let next = indices.iter().map(|(i, _)| *i).filter(|&i| i >= start).min().unwrap();
            if start != next {
                let end = consume_positionals(
                    start,
                    &mut positionals,
                    ns,
                    &mut seen,
                    &mut unrec,
                    chosen,
                    &mut take_action,
                );
                if end > start {
                    start = end;
                    continue;
                }
                start = end;
            }
            if opt_at(start).is_none() {
                extras.extend(args[start..next].iter().cloned());
                start = next;
            }
            // consume_optional
            let tuples = opt_at(start).unwrap();
            if tuples.len() > 1 {
                let opts: Vec<String> = tuples.iter().map(|t| t.1.clone()).collect();
                self.error(None, &format!("ambiguous option: {} could match {}", args[start], opts.join(", ")));
            }
            let (mut act, mut os, mut sep, mut explicit) = tuples[0].clone();
            let mut action_tuples: Vec<(usize, Vec<String>)> = vec![];
            let stop;
            loop {
                let Some(ai) = act else {
                    extras.push(args[start].clone());
                    stop = start + 1;
                    break;
                };
                if let Some(exp) = explicit.clone() {
                    let count = self.match_argument(ai, "A");
                    let second = os.chars().nth(1).unwrap_or(' ');
                    if count == 0 && second != '-' && !exp.is_empty() {
                        if sep.as_deref().map(|s| !s.is_empty()).unwrap_or(false) || exp.starts_with('-') {
                            self.error(Some(ai), &format!("ignored explicit argument {}", py_repr(&exp)));
                        }
                        action_tuples.push((ai, vec![]));
                        let ch = os.chars().next().unwrap();
                        let first = exp.chars().next().unwrap();
                        os = format!("{ch}{first}");
                        if let Some(n) = self.lookup(&os) {
                            act = Some(n);
                            let rest: String = exp.chars().skip(1).collect();
                            if rest.is_empty() {
                                sep = None;
                                explicit = None;
                            } else if let Some(r) = rest.strip_prefix('=') {
                                sep = Some("=".into());
                                explicit = Some(r.to_string());
                            } else {
                                sep = Some(String::new());
                                explicit = Some(rest);
                            }
                        } else {
                            extras.push(format!("{ch}{exp}"));
                            stop = start + 1;
                            break;
                        }
                    } else if count == 1 {
                        stop = start + 1;
                        action_tuples.push((ai, vec![exp]));
                        break;
                    } else {
                        self.error(Some(ai), &format!("ignored explicit argument {}", py_repr(&exp)));
                    }
                } else {
                    let s = start + 1;
                    let count = self.match_argument(ai, &pattern[s..]);
                    stop = s + count;
                    action_tuples.push((ai, args[s..stop].to_vec()));
                    break;
                }
            }
            for (ai, argv) in action_tuples {
                take_action(self, ai, argv, ns, &mut seen, &mut unrec, chosen);
            }
            start = stop;
        }
        let stop = consume_positionals(start, &mut positionals, ns, &mut seen, &mut unrec, chosen, &mut take_action);
        extras.extend(args[stop..].iter().cloned());

        let mut required = vec![];
        for (i, a) in self.acts.iter().enumerate() {
            if seen.contains(&i) {
                continue;
            }
            if a.required {
                required.push(self.action_name(i));
            } else if let (Some(d), Value::String(s)) = (&a.dest, &a.default) {
                if ns.get(d) == Some(&a.default) {
                    let v = self.get_value(i, &s.clone());
                    ns.insert(d.clone(), v);
                }
            }
        }
        if !required.is_empty() {
            self.error(None, &format!("the following arguments are required: {}", required.join(", ")));
        }
        extras.extend(unrec);
        extras
    }

    // ------------------------------------------------------------- formatting
    fn metavar(&self, a: &Act, default: &str, n: usize) -> Vec<String> {
        if let Some(m) = &a.metavar {
            if m.len() == 1 {
                return vec![m[0].clone(); n];
            }
            return m.clone();
        }
        let r = match &a.choices {
            Some(c) => format!("{{{}}}", c.join(",")),
            None => default.to_string(),
        };
        vec![r; n]
    }

    fn format_args(&self, a: &Act, default: &str) -> String {
        match a.nargs {
            Nargs::One => self.metavar(a, default, 1)[0].clone(),
            Nargs::Opt => format!("[{}]", self.metavar(a, default, 1)[0]),
            Nargs::Star => {
                let m = self.metavar(a, default, 1);
                if m.len() == 2 {
                    format!("[{} [{} ...]]", m[0], m[1])
                } else {
                    format!("[{} ...]", m[0])
                }
            }
            Nargs::Plus => {
                let m = self.metavar(a, default, 2);
                format!("{} [{} ...]", m[0], m[1])
            }
            Nargs::Rem => "...".into(),
            Nargs::Parser => format!("{} ...", self.metavar(a, default, 1)[0]),
            Nargs::N(n) => self.metavar(a, default, n).join(" "),
        }
    }

    fn default_metavar(a: &Act) -> String {
        let d = a.dest.clone().unwrap_or_default();
        if a.opts.is_empty() {
            d
        } else {
            d.to_uppercase()
        }
    }

    fn usage_part(&self, a: &Act) -> String {
        if a.opts.is_empty() {
            return self.format_args(a, &Self::default_metavar(a));
        }
        let part = if a.takes_none() {
            a.opts[0].clone()
        } else {
            format!("{} {}", a.opts[0], self.format_args(a, &Self::default_metavar(a)))
        };
        if a.required {
            part
        } else {
            format!("[{part}]")
        }
    }

    fn format_usage(&self) -> String {
        let prefix = "usage: ";
        let opt_parts: Vec<String> =
            self.acts.iter().filter(|a| !a.opts.is_empty()).map(|a| self.usage_part(a)).collect();
        let pos_usage: Vec<String> =
            self.acts.iter().filter(|a| a.opts.is_empty()).map(|a| self.usage_part(a)).collect();
        let opt_usage = opt_parts.join(" ");
        let pos_usage = pos_usage.join(" ");
        let action_usage = [opt_usage.clone(), pos_usage.clone()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let prog = self.prog.clone();
        let mut usage = [prog.clone(), action_usage].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        let text_width = term_width() as usize;
        if clen(prefix) + clen(&usage) > text_width {
            let opt_parts = usage_parts(&opt_usage);
            let pos_parts = usage_parts(&pos_usage);
            let get_lines = |parts: &[String], indent: &str, prefix: Option<&str>| -> Vec<String> {
                let mut lines: Vec<String> = vec![];
                let mut line: Vec<String> = vec![];
                let ilen = clen(indent);
                let mut line_len = match prefix {
                    Some(p) => clen(p) as i64 - 1,
                    None => ilen as i64 - 1,
                };
                for part in parts {
                    if line_len + 1 + clen(part) as i64 > text_width as i64 && !line.is_empty() {
                        lines.push(format!("{indent}{}", line.join(" ")));
                        line.clear();
                        line_len = ilen as i64 - 1;
                    }
                    line.push(part.clone());
                    line_len += clen(part) as i64 + 1;
                }
                if !line.is_empty() {
                    lines.push(format!("{indent}{}", line.join(" ")));
                }
                if prefix.is_some() && !lines.is_empty() {
                    lines[0] = lines[0].chars().skip(ilen).collect();
                }
                lines
            };
            let lines: Vec<String>;
            if (clen(prefix) + clen(&prog)) as f64 <= 0.75 * text_width as f64 {
                let indent = " ".repeat(clen(prefix) + clen(&prog) + 1);
                if !opt_parts.is_empty() {
                    let mut first = vec![prog.clone()];
                    first.extend(opt_parts.clone());
                    let mut l = get_lines(&first, &indent, Some(prefix));
                    l.extend(get_lines(&pos_parts, &indent, None));
                    lines = l;
                } else if !pos_parts.is_empty() {
                    let mut first = vec![prog.clone()];
                    first.extend(pos_parts.clone());
                    lines = get_lines(&first, &indent, Some(prefix));
                } else {
                    lines = vec![prog.clone()];
                }
            } else {
                let indent = " ".repeat(clen(prefix));
                let mut parts = opt_parts.clone();
                parts.extend(pos_parts.clone());
                let mut l = get_lines(&parts, &indent, None);
                if l.len() > 1 {
                    l = get_lines(&opt_parts, &indent, None);
                    l.extend(get_lines(&pos_parts, &indent, None));
                }
                let mut all = vec![prog.clone()];
                all.extend(l);
                lines = all;
            }
            usage = lines.join("\n");
        }
        format!("{prefix}{usage}\n")
    }

    fn invocation(&self, a: &Act) -> String {
        if a.opts.is_empty() {
            return self.metavar(a, &Self::default_metavar(a), 1).join(" ");
        }
        if a.takes_none() {
            return a.opts.join(", ");
        }
        let args = self.format_args(a, &Self::default_metavar(a));
        a.opts.iter().map(|o| format!("{o} {args}")).collect::<Vec<_>>().join(", ")
    }

    fn format_help(&self) -> String {
        let width = term_width();
        let max_help_position = 24.min((width - 20).max(4)) as usize;
        let indent = 2usize;
        let max_len = self.acts.iter().map(|a| clen(&self.invocation(a)) + indent).max().unwrap_or(0);
        let help_position = (max_len + 2).min(max_help_position);
        let help_width = (width - help_position as i64).max(11) as usize;
        let action_width = help_position as i64 - indent as i64 - 2;
        let fmt = |a: &Act| -> String {
            let header = self.invocation(a);
            let mut out = String::new();
            let mut indent_first = 0usize;
            let has_help = a.help.as_deref().map(|h| !h.is_empty()).unwrap_or(false);
            if !has_help {
                out.push_str(&format!("{}{}\n", " ".repeat(indent), header));
            } else if clen(&header) as i64 <= action_width {
                let pad = action_width as usize - clen(&header);
                out.push_str(&format!("{}{}{}  ", " ".repeat(indent), header, " ".repeat(pad)));
            } else {
                out.push_str(&format!("{}{}\n", " ".repeat(indent), header));
                indent_first = help_position;
            }
            if has_help && !a.help.as_deref().unwrap().trim().is_empty() {
                let text = a.help.clone().unwrap();
                let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
                let lines = textwrap(&collapsed, help_width);
                if let Some(first) = lines.first() {
                    out.push_str(&format!("{}{}\n", " ".repeat(indent_first), first));
                    for l in &lines[1..] {
                        out.push_str(&format!("{}{}\n", " ".repeat(help_position), l));
                    }
                }
            } else if !out.ends_with('\n') {
                out.push('\n');
            }
            out
        };
        let mut help = self.format_usage() + "\n";
        for (title, positional) in [("positional arguments", true), ("options", false)] {
            let items: String =
                self.acts.iter().filter(|a| a.opts.is_empty() == positional).map(|a| fmt(a)).collect();
            if !items.is_empty() {
                help.push_str(&format!("\n{title}:\n{items}\n"));
            }
        }
        static BREAKS: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| regex::Regex::new(r"\n\n\n+").unwrap());
        let help = BREAKS.replace_all(&help, "\n\n").to_string();
        help.trim_matches('\n').to_string() + "\n"
    }
}

fn clen(s: &str) -> usize {
    s.chars().count()
}

/// shutil.get_terminal_size().columns - 2 (COLUMNS, else the size of stdout, else 80)
fn term_width() -> i64 {
    let mut cols: i64 = std::env::var("COLUMNS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    if cols <= 0 {
        let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
        let r = unsafe { libc::ioctl(1, libc::TIOCGWINSZ, &mut ws) };
        cols = if r == 0 && ws.ws_col > 0 { ws.ws_col as i64 } else { 80 };
    }
    cols - 2
}

/// argparse's usage part splitter
fn usage_parts(s: &str) -> Vec<String> {
    static RX: std::sync::LazyLock<fancy_regex::Regex> = std::sync::LazyLock::new(|| {
        fancy_regex::Regex::new(r"\(.*?\)+(?=\s|$)|\[.*?\]+(?=\s|$)|\S+").unwrap()
    });
    RX.find_iter(s).filter_map(|m| m.ok()).map(|m| m.as_str().to_string()).collect()
}

/// textwrap.wrap(text, width) with Python's defaults (break_on_hyphens, break_long_words)
fn textwrap(text: &str, width: usize) -> Vec<String> {
    static RX: std::sync::LazyLock<fancy_regex::Regex> = std::sync::LazyLock::new(|| {
        let ws = r"[\t\n\x0b\x0c\r ]";
        let wp = r#"[\w!"'&.,?]"#;
        let lt = r"[^\d\W]";
        let nws = r"[^\t\n\x0b\x0c\r ]";
        let p = format!(
            r"({ws}+|(?<={wp})-{{2,}}(?=\w)|{nws}+?(?:-(?:(?<={lt}{{2}}-)|(?<={lt}-{lt}-))(?={lt}-?{lt})|(?={ws}|\z)|(?<={wp})(?=-{{2,}}\w)))"
        );
        fancy_regex::Regex::new(&p).unwrap()
    });
    // re.split with a capturing group: the matches and whatever lies between them
    let mut chunks: Vec<String> = vec![];
    let mut last = 0;
    for m in RX.find_iter(text).filter_map(|m| m.ok()) {
        if m.start() > last {
            chunks.push(text[last..m.start()].to_string());
        }
        if !m.as_str().is_empty() {
            chunks.push(m.as_str().to_string());
        }
        last = m.end();
    }
    if last < text.len() {
        chunks.push(text[last..].to_string());
    }
    chunks.reverse();
    let mut lines: Vec<String> = vec![];
    while !chunks.is_empty() {
        let mut cur: Vec<String> = vec![];
        let mut cur_len = 0usize;
        if chunks.last().unwrap().trim().is_empty() && !lines.is_empty() {
            chunks.pop();
        }
        while let Some(c) = chunks.last() {
            let l = clen(c);
            if cur_len + l <= width {
                cur_len += l;
                cur.push(chunks.pop().unwrap());
            } else {
                break;
            }
        }
        if let Some(c) = chunks.last().cloned() {
            if clen(&c) > width {
                let space_left = if width < 1 { 1 } else { width - cur_len };
                let chars: Vec<char> = c.chars().collect();
                let mut end = space_left;
                if chars.len() > space_left {
                    if let Some(h) = chars[..space_left].iter().rposition(|&x| x == '-') {
                        if h > 0 && chars[..h].iter().any(|&x| x != '-') {
                            end = h + 1;
                        }
                    }
                }
                cur.push(chars[..end].iter().collect());
                let n = chunks.len();
                chunks[n - 1] = chars[end..].iter().collect();
            }
        }
        if cur.last().map(|c| c.trim().is_empty()).unwrap_or(false) {
            cur.pop();
        }
        if !cur.is_empty() {
            lines.push(cur.concat());
        }
    }
    lines
}

/// int(s) for an argparse type=int argument
fn py_int(s: &str) -> Option<i64> {
    let t = s.trim();
    let (neg, digits) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    if digits.is_empty() || digits.starts_with('_') || digits.ends_with('_') || digits.contains("__") {
        return None;
    }
    if !digits.chars().all(|c| c.is_ascii_digit() || c == '_') {
        return None;
    }
    let n: i64 = digits.replace('_', "").parse().ok()?;
    Some(if neg { -n } else { n })
}

/// repr() of a Python str
fn py_repr(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::new();
    out.push(q);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == q => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push(q);
    out
}

// ===================================================================== the parser table
fn subparsers() -> Vec<(&'static str, Parser)> {
    let mut v: Vec<(&'static str, Parser)> = vec![];
    let mut p = |name: &'static str, f: &mut dyn FnMut(&mut Parser)| {
        let mut x = Parser::new(&format!("devctl {name}"), true);
        f(&mut x);
        v.push((name, x));
    };
    p("context", &mut |x| {
        x.a(flag(&["--json"]));
    });
    p("ls", &mut |x| {
        for f in ["--all", "--orphans", "--json"] {
            x.a(flag(&[f]));
        }
        x.a(opt(&["--project"]));
    });
    p("orphans", &mut |x| {
        x.a(flag(&["--json"]));
        x.set_defaults(&[("all", json!(false)), ("project", Value::Null)]);
    });
    p("ui", &mut |x| {
        x.a(opt(&["--port"]).int());
        x.a(flag(&["--no-open"]));
        x.a(flag(&["--no-domain"]).help(&format!("don't publish the dashboard at {UI_DOMAIN}")));
    });
    p("watch", &mut |x| {
        x.a(opt(&["-n"]).int().def(json!(3)));
    });
    p("logs", &mut |x| {
        x.a(pos("target"));
        x.a(flag(&["-f", "--follow"]));
        x.a(opt(&["--tail"]).int().def(json!(200)));
    });
    p("up", &mut |x| {
        x.a(opt(&["--profile"]));
        x.a(opt(&["--domain"]));
    });
    p("exec", &mut |x| {
        x.a(flag(&["-d", "--detach"]));
        x.a(opt(&["--name"]));
        x.a(opt(&["--image"]));
        x.a(opt(&["--desc"]));
        x.a(pos("cmd").n(Nargs::Rem));
    });
    p("env", &mut |x| {
        x.a(flag(&["--json"]));
        x.a(flag(&["--dotenv"]));
    });
    p("down", &mut |x| {
        x.a(flag(&["--keep-domain"]));
    });
    for scope in ["project", "global"] {
        p(scope, &mut |x| {
            let mut ch = vec!["ls", "up", "down", "rm"];
            if scope == "project" {
                ch.extend(["create", "paths", "delete"]);
            }
            x.a(pos("action").ch(&ch));
            x.a(pos("services").n(Nargs::Star));
            x.a(flag(&["--force"]));
            x.a(flag(&["--json"]));
            x.a(flag(&["--all"]));
            x.a(opt(&["--repo"]));
            x.a(opt(&["--path"]).append());
            x.a(opt(&["--remove-path"]).append());
            x.a(opt(&["--desc"]));
            x.a(opt(&["--owner"]).help(
                "owner (org/user) used in domains: <x>.<project>.<owner>.local; \
                 empty string = detect from the folder or git remote",
            ));
            x.a(opt(&["--domains"]).ch(&["required", "optional"]).help(
                "required: project processes must run on a domain (flagged on localhost); \
                 optional: Mac processes may use localhost",
            ));
        });
    }
    p("service", &mut |x| {
        x.a(pos("action").ch(&["add", "rm", "ls"]));
        x.a(pos("names").n(Nargs::Star));
        x.to_opts();
        x.a(opt(&["--image"]));
        x.a(opt(&["--scope"]).ch(&SCOPES));
        x.a(opt(&["--port"]).int().append());
        x.a(opt(&["--env"]).append());
        x.a(opt(&["--volume"]).append());
        x.a(opt(&["--command"]));
        x.a(opt(&["--external"]));
        x.a(flag(&["--json"]));
        x.a(opt(&["--desc"]).help("what this service is for (shown everywhere)"));
        for k in ["persistent", "localhost"] {
            x.a(flag(&[&format!("--{k}")]).dest(k).def(Value::Null));
            x.a(flag(&[&format!("--no-{k}")]).dest(k).store_false());
        }
    });
    p("profile", &mut |x| {
        x.a(pos("action").ch(&["add", "rm", "use", "ls"]));
        x.a(pos("name").n(Nargs::Opt));
        x.to_opts();
        x.a(opt(&["--services"]));
        x.a(opt(&["--env"]).append());
        x.a(opt(&["--exec-image"]));
        x.a(flag(&["--default"]));
    });
    p("set", &mut |x| {
        x.a(pos("key"));
        x.a(pos("value"));
        x.to_opts();
        x.set_defaults(&[("action", json!("set"))]);
    });
    p("unset", &mut |x| {
        x.a(pos("key"));
        x.to_opts();
        x.set_defaults(&[("action", json!("unset"))]);
    });
    p("config", &mut |x| {
        x.a(pos("action").ch(&["show", "path", "projects"]).n(Nargs::Opt).def(json!("show")));
        x.a(flag(&["--json"]));
        x.a(opt(&["--repo"]));
    });
    p("domain", &mut |x| {
        x.a(pos("action").n(Nargs::Opt).ch(&["check", "set", "release"]));
        x.a(pos("name").n(Nargs::Opt));
    });
    p("domains", &mut |x| {
        x.a(flag(&["--prune"]));
        x.a(flag(&["--json"]));
    });
    p("stop", &mut |x| {
        x.a(pos("ids").n(Nargs::Plus));
    });
    p("reap", &mut |x| {
        x.a(flag(&["--yes"]));
        x.a(flag(&["--idle"]));
    });
    p("hook", &mut |x| {
        x.a(pos("event").ch(&["session-start", "session-end"]));
    });
    p("mcp", &mut |_| {});
    p("agent", &mut |x| {
        x.a(pos("what").ch(&["context"]).help("print what a coding agent should know in this folder"));
    });
    p("notify", &mut |_| {});
    p("ps", &mut |x| {
        x.a(flag(&["--all"]));
        x.a(opt(&["--project"]));
        x.a(flag(&["--json"]));
        x.a(opt(&["--sort"]).ch(&["mem", "cpu", "age", "project"]).def(json!("project")));
        x.a(flag(&["-l", "--long"]));
        x.a(flag(&["--orphans"]));
    });
    for name in ["pgrep", "pkill"] {
        p(name, &mut |x| {
            x.a(pos("pattern"));
            x.a(opt(&["--project"]));
            x.a(opt(&["--kind"]).ch(&["process", "container"]));
            x.a(flag(&["-l", "--long"]));
            x.a(flag(&["--json"]));
            x.a(flag(&["--yes"]));
            x.a(flag(&["--force"]));
        });
    }
    p("ports", &mut |x| {
        x.a(pos("port").n(Nargs::Opt).int());
        x.a(flag(&["--all"]));
        x.a(flag(&["--json"]));
    });
    p("top", &mut |x| {
        x.a(opt(&["--sort"]).ch(&["cpu", "mem"]).def(json!("cpu")));
        x.a(opt(&["-n"]).int().def(json!(3)));
        x.a(opt(&["--limit"]).int().def(json!(25)));
        x.a(flag(&["--once"]));
    });
    p("tree", &mut |x| {
        x.a(pos("target").n(Nargs::Opt));
        x.a(opt(&["--project"]));
    });
    p("note", &mut |x| {
        x.a(pos("target"));
        x.a(pos("text").n(Nargs::Star));
        x.a(flag(&["--clear"]));
    });
    p("ignore", &mut |x| {
        x.a(pos("pattern").n(Nargs::Opt));
        x.a(flag(&["--remove"]));
    });
    p("namespace", &mut |x| {
        x.a(opt(&["--project"]));
        x.a(flag(&["--json"]));
        x.a(flag(&["--all"]));
        x.a(flag(&["--strict"]));
    });
    p("daemon", &mut |x| {
        x.a(opt(&["--interval"]).int().def(json!(60)));
        x.a(flag(&["--once"]));
        x.a(flag(&["--quiet"]));
        x.a(flag(&["--no-ui"]).help("don't serve the dashboard (devctl ui) from the daemon"));
    });
    p("review", &mut |x| {
        x.a(opt(&["--project"]));
        x.a(flag(&["--json"]));
        x.a(opt(&["--done"]).n(Nargs::N(2)).meta(&["PROJECT", "NAME"]));
    });
    p("init", &mut |x| {
        x.a(flag(&["--central"]));
        x.a(flag(&["--no-global-ignore"]));
    });
    p("register", &mut |x| {
        x.a(pos("target"));
        x.a(pos("name").n(Nargs::Opt));
        x.a(opt(&["--project"]));
        x.a(opt(&["--match"]));
        x.a(opt(&["--desc"]));
        x.a(opt(&["--launcher"]).help("regex on what started it, e.g. 'make run-cli': everything under it matches"));
        x.a(flag(&["--localhost"]));
        x.a(flag(&["--anywhere"]));
    });
    p("accept", &mut |x| {
        x.a(pos("target"));
        x.a(opt(&["--project"]).def(json!(SETUP_PROJECT)));
        x.a(flag(&["--clear"]));
    });
    p("assign", &mut |x| {
        x.a(pos("target"));
        x.a(pos("project").n(Nargs::Opt));
        x.a(opt(&["--workspace"]));
        x.a(flag(&["--clear"]));
        x.a(flag(&["--create"]));
    });
    p("notes", &mut |x| {
        x.a(flag(&["--json"]));
        x.a(flag(&["--prune"]));
        x.a(flag(&["--yes"]));
    });
    p("trace", &mut |x| {
        x.a(pos("target"));
        x.a(flag(&["--json"]));
    });
    p("kill", &mut |x| {
        x.a(pos("targets").n(Nargs::Plus));
        x.a(flag(&["--tree"]));
        x.a(flag(&["--force"]));
    });
    p("report", &mut |x| {
        x.a(flag(&["--json"]));
        x.a(flag(&["--no-history"]));
        x.a(opt(&["--history"]).int().def(json!(0)));
    });
    // not in the Python version
    p("update", &mut |x| {
        x.a(opt(&["--version"]).meta(&["TAG"]));
        x.a(flag(&["--check"]));
        x.a(flag(&["--force"]));
    });
    p("_install", &mut |x| {
        x.a(pos("args").n(Nargs::Rem));
    });
    v
}

/// subcommands not listed in usage or error messages
const HIDDEN: [&str; 1] = ["_install"];

fn build_parser(subs: &[(&'static str, Parser)]) -> Parser {
    let mut ap = Parser::new("devctl", false);
    let mut v = base(&["--version"], Kind::Version, Nargs::N(0), Value::Null);
    v.dest = None;
    ap.a(v);
    let names: Vec<&str> = subs.iter().map(|(n, _)| *n).filter(|n| !HIDDEN.contains(n)).collect();
    let mut sp = pos("cmd").n(Nargs::Parser).ch(&names);
    sp.kind = Kind::Parsers;
    ap.a(sp);
    ap.acts.last_mut().unwrap().required = false;
    ap
}

/// argv (without the program name) -> (subcommand, parsed args); exits like argparse on errors
fn parse_args(argv: &[String]) -> (Option<String>, Args) {
    let subs = subparsers();
    let ap = build_parser(&subs);
    let mut ns = Map::new();
    let mut chosen = None;
    let extras = ap.parse_known(argv, &mut ns, Some(&subs), &mut chosen);
    if !extras.is_empty() {
        ap.error(None, &format!("unrecognized arguments: {}", extras.join(" ")));
    }
    (chosen, Args(ns))
}

// ===================================================================== main
pub fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.is_empty() || ["help", "-h", "--help"].contains(&argv[0].as_str()) {
        say!("{}", HELP);
        return;
    }
    let (cmd, a) = parse_args(&argv);
    let Some(cmd) = cmd else {
        say!("{}", HELP);
        exit(2);
    };
    dispatch(&cmd, &a);
}

fn dispatch(cmd: &str, a: &Args) {
    use crate::{cmds, mcp, procs, report, rules, update};
    match cmd {
        "context" => cmds::cmd_context(a),
        "ls" => rules::cmd_ls(a),
        "orphans" => rules::cmd_ls(&a.with("orphans", json!(true))),
        "ui" => report::cmd_ui(a),
        "watch" => rules::cmd_watch(a),
        "logs" => cmds::cmd_logs(a),
        "up" => cmds::cmd_up(a),
        "exec" => cmds::cmd_exec(a),
        "env" => cmds::cmd_env(a),
        "down" => cmds::cmd_down(a),
        "project" | "global" => cmds::cmd_shared(a, cmd),
        "service" => cmds::cmd_service(a),
        "profile" => cmds::cmd_profile(a),
        "set" | "unset" => cmds::cmd_set(a),
        "config" => cmds::cmd_config(a),
        "domain" => rules::cmd_domain(a),
        "domains" => rules::cmd_domains(a),
        "stop" => rules::cmd_stop(a),
        "reap" => rules::cmd_reap(a),
        "hook" => rules::cmd_hook(a),
        "mcp" => mcp::cmd_mcp(a),
        "agent" => rules::cmd_hook(&Args::from_pairs(&[("event", json!("session-start")), ("no_stdin", json!(true))])),
        "notify" => rules::cmd_notify(a),
        "ps" => procs::cmd_ps(a),
        "pgrep" => procs::cmd_pgrep(a),
        "pkill" => procs::cmd_pkill(a),
        "ports" => procs::cmd_ports(a),
        "top" => procs::cmd_top(a),
        "tree" => procs::cmd_tree(a),
        "note" => rules::cmd_note(a),
        "ignore" => procs::cmd_ignore(a),
        "namespace" => procs::cmd_namespace(a),
        "daemon" => rules::cmd_daemon(a),
        "review" => {
            let done = a.list("done");
            if a.b("done") {
                rules::cmd_review_done(&Args::from_pairs(&[
                    ("project", json!(done[0])),
                    ("name", json!(done[1])),
                ]))
            } else {
                rules::cmd_review(a)
            }
        }
        "init" => rules::cmd_init(a),
        "register" => rules::cmd_register(a),
        "accept" => rules::cmd_accept(a),
        "assign" => rules::cmd_assign(a),
        "notes" => rules::cmd_notes(a),
        "trace" => procs::cmd_trace(a),
        "kill" => procs::cmd_kill(a),
        "report" => report::cmd_report(a),
        "update" => update::cmd_update(a),
        "_install" => update::cmd_install_helper(a),
        _ => {
            say!("{}", HELP);
            exit(2);
        }
    }
}
