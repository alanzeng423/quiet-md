//! 评论's agents at work (docs/design/COMMENTS.md §3): an agent's command
//! found, started for a run with the task, and what it did read back for
//! the panel's hidden 执行过程. The process is the app's child only in
//! name: its own process group, its output straight into a file (no pipe), so
//! it carries on and still replies through `quiet comment reply` if the app
//! quits. A thread waits for it and writes `<run>.exit`; after a restart a run
//! without one is judged by whether its process is still there.

use fdl_core::store::comments::{Agent, Output};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// This computer's settings for the agents, `comment-agents.json` in the
/// application settings: limits (none by default, D5; no UI yet) and the
/// agents already introduced (D4).
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Local {
    /// Seconds a run may take before it is stopped; None: no limit.
    #[serde(default)]
    pub run_timeout: Option<u64>,
    /// Runs at once, the rest queued; None: no limit.
    #[serde(default)]
    pub max_runs: Option<usize>,
    /// Agents whose first @ was explained.
    #[serde(default)]
    pub told: Vec<String>,
    /// 待办指派: the folders given lately, newest first, and the agent last given one.
    #[serde(default)]
    pub recent_dirs: Vec<String>,
    #[serde(default)]
    pub last_agent: Option<String>,
}

impl Local {
    /// `dir` given a task: first among the recent ones, at most `RECENT`.
    pub fn used_dir(&mut self, dir: &str) {
        self.recent_dirs.retain(|d| d != dir);
        self.recent_dirs.insert(0, dir.to_string());
        self.recent_dirs.truncate(RECENT);
    }
}

/// How many folders 指派 offers again.
pub const RECENT: usize = 5;

fn local_path() -> PathBuf { fdl_core::store::Store::settings_dir().join("comment-agents.json") }

pub fn local() -> Local { std::fs::read(local_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }

pub fn save_local(l: &Local) {
    if let Ok(b) = serde_json::to_vec_pretty(l) { let _ = std::fs::write(local_path(), b); }
}

/// Where runs keep what they printed: this computer's, never synced.
pub fn runs_dir() -> PathBuf {
    let d = if std::env::var_os("QUIET_MD_HOME").is_some() { fdl_core::vfs::temp_dir().join("quiet-md-agent-runs") } else { dirs::data_local_dir().unwrap_or_else(fdl_core::vfs::temp_dir).join("quiet-md").join("agent-runs") };
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn log_path(run: &str) -> PathBuf { runs_dir().join(format!("{run}.jsonl")) }
fn exit_path(run: &str) -> PathBuf { runs_dir().join(format!("{run}.exit")) }

/// Folders an agent's command is often in that an app opened from the
/// Finder does not have on its PATH (npm, Homebrew, the agents' own installers).
#[cfg(not(windows))]
fn more_dirs() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"].iter().map(PathBuf::from).collect();
    if let Some(h) = dirs::home_dir() {
        for d in [".local/bin", ".claude/local", ".npm-global/bin", ".bun/bin", ".volta/bin", ".cargo/bin", ".local/share/mise/shims", ".asdf/shims", "Library/pnpm"] { v.push(h.join(d)); }
        // nvm's node versions, newest last
        if let Ok(rd) = std::fs::read_dir(h.join(".nvm/versions/node")) {
            let mut n: Vec<PathBuf> = rd.flatten().map(|e| e.path().join("bin")).collect();
            n.sort();
            v.extend(n);
        }
    }
    v
}

/// Windows: where the agents' installers and Node's package managers put
/// commands, for a PATH the app was started with before they were installed
/// (Explorer hands a program the PATH it had when the user signed in).
#[cfg(windows)]
fn more_dirs() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = vec![];
    let env = |k: &str| std::env::var_os(k).filter(|x| !x.is_empty()).map(PathBuf::from);
    if let Some(h) = dirs::home_dir() {
        // Claude Code's own installer, Bun, Cargo, Scoop's shims.
        for d in [".local\\bin", ".claude\\local", ".bun\\bin", ".cargo\\bin", "scoop\\shims"] { v.push(h.join(d)); }
    }
    // npm's global commands (%APPDATA%\npm), pnpm's, Volta's, Yarn's, mise's, WinGet's links.
    if let Some(d) = dirs::data_dir() { v.push(d.join("npm")); }
    if let Some(d) = dirs::data_local_dir() {
        for x in ["pnpm", "Volta\\bin", "Yarn\\bin", "mise\\shims", "Microsoft\\WinGet\\Links", "Programs\\nodejs"] { v.push(d.join(x)); }
    }
    // Node itself: nvm-windows' link, the installer's folder; Chocolatey's shims.
    v.extend(env("NVM_SYMLINK"));
    v.extend(env("ProgramFiles").map(|p| p.join("nodejs")));
    v.extend(env("ProgramData").map(|p| p.join("chocolatey\\bin")));
    v
}

/// The PATH a run gets: the app's own `quiet` first, then the app's PATH, then `more_dirs`.
fn run_path() -> std::ffi::OsString {
    let mut dirs: Vec<PathBuf> = vec![];
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) { dirs.push(d); }
    if let Some(p) = std::env::var_os("PATH") { dirs.extend(std::env::split_paths(&p)); }
    dirs.extend(more_dirs());
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|d| seen.insert(d.clone()));
    std::env::join_paths(dirs).unwrap_or_default()
}

/// Agent `a`'s command on this computer, if it is here. `QUIET_AGENT_<ID>`
/// (QUIET_AGENT_CLAUDE …) names another, for tests.
pub fn find(a: &Agent) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(format!("QUIET_AGENT_{}", a.id.to_uppercase())) { let p = PathBuf::from(p); return p.is_file().then_some(p); }
    if a.command.is_empty() || a.args.is_empty() { return None; }
    // Windows: a native install (.exe) before an npm shim (.cmd), unless agents.json names one.
    let named = Path::new(&a.command).extension().and_then(|e| e.to_str()).is_some_and(|e| ["exe", "cmd", "bat", "com"].iter().any(|x| e.eq_ignore_ascii_case(x)));
    let names: Vec<String> = if cfg!(windows) && !named { ["exe", "cmd", "bat"].iter().map(|e| format!("{}.{e}", a.command)).collect() } else { vec![a.command.clone()] };
    std::env::split_paths(&run_path()).flat_map(|d| names.iter().map(move |n| d.join(n)).collect::<Vec<_>>()).find(|p| p.is_file())
}

/// A command that opens no console window on Windows (the app has none of
/// its own, so each console program would flash one up).
pub fn hidden(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[allow(unused_mut)]
    let mut c = std::process::Command::new(program);
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }
    c
}

fn is_batch(p: &Path) -> bool { p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat")) }

/// What to start for `cmd` with `argv`. Windows starts a `.cmd` / `.bat`
/// through cmd.exe, which cannot carry a line break in an argument (std
/// refuses: "batch file arguments are invalid") and reads `^ & ! %` its own
/// way, and a prompt has all of them: an npm, pnpm or Yarn shim (how `npm i
/// -g` installs Claude Code and Codex) is started as what it runs, its Node
/// script or program; any other batch file gets its arguments on one line.
fn launch(cmd: &Path, argv: &[String]) -> (PathBuf, Vec<String>) {
    if !is_batch(cmd) { return (cmd.to_path_buf(), argv.to_vec()) }
    match unshim(cmd) {
        Some(Shim::Program(p)) => return (p, argv.to_vec()),
        Some(Shim::Script(script)) => if let Some(node) = node_for(cmd) {
            return (node, std::iter::once(script.to_string_lossy().to_string()).chain(argv.iter().cloned()).collect());
        },
        None => {}
    }
    (cmd.to_path_buf(), argv.iter().map(|a| a.replace("\r\n", " ").replace(['\r', '\n'], " ")).collect())
}

/// What a shim runs.
#[derive(Debug, PartialEq)]
pub(crate) enum Shim { Script(PathBuf), Program(PathBuf) }

/// What the shim at `cmd` runs, if it is there; through a Yarn shim, which
/// only calls another.
fn unshim(cmd: &Path) -> Option<Shim> {
    let mut at = cmd.to_path_buf();
    for _ in 0..3 {
        let text = String::from_utf8_lossy(&std::fs::read(&at).ok()?).to_string();
        let target = shim_target(&at, &text)?;
        if is_batch(&target) { at = target; continue }
        if !target.is_file() { return None }
        let script = target.extension().and_then(|e| e.to_str()).is_some_and(|e| ["js", "cjs", "mjs"].iter().any(|x| e.eq_ignore_ascii_case(x)));
        return Some(if script { Shim::Script(target) } else { Shim::Program(target) });
    }
    None
}

/// The file a `.cmd` shim hands its arguments to, relative to the shim's
/// folder: the last quoted `%dp0%\…` (npm's cmd-shim; `%~dp0` in pnpm's and
/// Yarn's) that is a script, else a program or batch file other than the
/// `node.exe` the shim looks for first.
pub(crate) fn shim_target(shim: &Path, text: &str) -> Option<PathBuf> {
    let dir = shim.parent()?;
    let found: Vec<&str> = text.split('"').skip(1).step_by(2).filter(|q| { let l = q.to_ascii_lowercase(); l.starts_with("%dp0%") || l.starts_with("%~dp0") }).collect();
    let ends = |q: &str, ext: &[&str]| { let l = q.to_ascii_lowercase(); ext.iter().any(|e| l.ends_with(e)) };
    let named = |q: &str, n: &str| q.rsplit(['\\', '/']).next().is_some_and(|f| f.eq_ignore_ascii_case(n));
    let pick = found.iter().rev().find(|q| ends(q, &[".js", ".cjs", ".mjs"]))
        .or_else(|| found.iter().rev().find(|q| ends(q, &[".exe", ".cmd", ".bat"]) && !named(q, "node.exe")))?;
    let rest = pick.trim_start_matches("%dp0%").trim_start_matches("%~dp0").trim_start_matches(['\\', '/']);
    Some(dir.join(rest.replace(['\\', '/'], std::path::MAIN_SEPARATOR_STR)))
}

/// The Node a shim would run: its own folder's, as the shim looks first, else the PATH's.
fn node_for(shim: &Path) -> Option<PathBuf> {
    let name = if cfg!(windows) { "node.exe" } else { "node" };
    shim.parent().map(|d| d.join(name)).filter(|p| p.is_file())
        .or_else(|| std::env::split_paths(&run_path()).map(|d| d.join(name)).find(|p| p.is_file()))
}

/// The agents that can be asked here: the registry's whose command is found.
pub fn available() -> Vec<(Agent, PathBuf)> { fdl_core::store::comments::registry().into_iter().filter_map(|a| find(&a).map(|p| (a, p))).collect() }

/// Start an agent's command `cmd` with `argv` (`Agent::argv`) for `run` in folder `cwd`. Its pid.
pub fn start(run: &str, cmd: &Path, argv: &[String], cwd: &Path) -> std::io::Result<u32> {
    let log = std::fs::File::create(log_path(run))?;
    let _ = std::fs::remove_file(exit_path(run));
    let (program, argv) = launch(cmd, argv);
    let mut c = std::process::Command::new(&program);
    c.args(&argv)
        .current_dir(cwd)
        .env("PATH", run_path())
        .env("QUIET_COMMENT_RUN", run)
        .env("QUIET_NO_TELEMETRY", "1")
        .stdin(std::process::Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    #[cfg(unix)]
    { use std::os::unix::process::CommandExt; c.process_group(0); }
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; c.creation_flags(0x0000_0200 | 0x0800_0000); } // a new group, no console window
    let mut child = c.spawn()?;
    let pid = child.id();
    let run = run.to_string();
    std::thread::spawn(move || {
        let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
        let _ = std::fs::write(exit_path(&run), code.to_string());
    });
    Ok(pid)
}

/// How `run` ended, if it has: its exit code. A run started before the app
/// last quit has no `.exit` file: ended when its process is gone (-1).
pub fn ended(run: &str, pid: Option<u32>) -> Option<i32> {
    if let Ok(s) = std::fs::read(exit_path(run)) { return Some(String::from_utf8_lossy(&s).trim().parse().unwrap_or(-1)); }
    let pid = pid?;
    (!alive(pid)).then_some(-1)
}

fn alive(pid: u32) -> bool {
    #[cfg(unix)]
    { std::process::Command::new("kill").args(["-0", &pid.to_string()]).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success()) }
    // `"node.exe","1234",…`: the pid as its own field, whatever the system's language.
    #[cfg(windows)]
    { hidden("tasklist").args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"]).stdin(std::process::Stdio::null()).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\""))) }
    #[cfg(not(any(unix, windows)))]
    { let _ = pid; false }
}

/// Stop `run`'s process and whatever it started.
pub fn stop(pid: u32) {
    #[cfg(unix)]
    { let _ = std::process::Command::new("kill").args(["-TERM", &format!("-{pid}")]).stderr(std::process::Stdio::null()).status(); }
    // The whole tree: an npm shim's Node, the shells the agent started.
    #[cfg(windows)]
    { let _ = hidden("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status(); }
    #[cfg(not(any(unix, windows)))]
    let _ = pid;
}

/// One thing a run did, for 执行过程.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// What it said.
    Said(String),
    /// A tool it used: its name, what it was given, what came back (None:
    /// still running), whether that was an error.
    Tool { name: String, input: String, output: Option<String>, failed: bool },
    /// Its last word: the result's text, time and cost when it gives them.
    Done { text: String, secs: Option<f64>, cost: Option<f64>, failed: bool },
    /// A line not understood.
    Line(String),
}

fn short(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Object(o) => {
            // The field that says most: a shell command, a path, a pattern.
            for k in ["command", "cmd", "file_path", "path", "pattern", "query", "url", "description"] { if let Some(s) = o.get(k).and_then(|x| x.as_str()) { return s.to_string(); } }
            v.to_string()
        }
        _ => v.to_string(),
    }
}

fn content_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(a) => a.iter().filter_map(|x| x.get("text").and_then(|t| t.as_str())).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// What `run`'s log says it did, as its agent's `output` writes it.
pub fn steps(run: &str, output: Output) -> Vec<Step> {
    // Lossily: a Windows console program may write its errors in the system's code page.
    let Ok(text) = std::fs::read(log_path(run)) else { return vec![] };
    let text = String::from_utf8_lossy(&text);
    let mut out: Vec<Step> = vec![];
    let mut tools: std::collections::HashMap<String, usize> = Default::default();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { out.push(Step::Line(line.to_string())); continue };
        let ty = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
        match (output, ty) {
            (Output::ClaudeStream, "assistant") => {
                for c in v.pointer("/message/content").and_then(|c| c.as_array()).into_iter().flatten() {
                    match c.get("type").and_then(|t| t.as_str()) {
                        Some("text") => if let Some(t) = c.get("text").and_then(|t| t.as_str()).filter(|t| !t.trim().is_empty()) { out.push(Step::Said(t.trim().to_string())) },
                        Some("tool_use") => {
                            let name = c.get("name").and_then(|t| t.as_str()).unwrap_or("tool").to_string();
                            let input = c.get("input").map(short).unwrap_or_default();
                            if let Some(id) = c.get("id").and_then(|t| t.as_str()) { tools.insert(id.to_string(), out.len()); }
                            out.push(Step::Tool { name, input, output: None, failed: false });
                        }
                        _ => {}
                    }
                }
            }
            (Output::ClaudeStream, "user") => {
                for c in v.pointer("/message/content").and_then(|c| c.as_array()).into_iter().flatten() {
                    if c.get("type").and_then(|t| t.as_str()) != Some("tool_result") { continue }
                    let Some(&i) = c.get("tool_use_id").and_then(|t| t.as_str()).and_then(|id| tools.get(id)) else { continue };
                    if let Step::Tool { output, failed, .. } = &mut out[i] {
                        *output = Some(c.get("content").map(content_text).unwrap_or_default());
                        *failed = c.get("is_error").and_then(|e| e.as_bool()).unwrap_or(false);
                    }
                }
            }
            (Output::ClaudeStream, "result") => out.push(Step::Done {
                text: v.get("result").and_then(|t| t.as_str()).unwrap_or("").to_string(),
                secs: v.get("duration_ms").and_then(|t| t.as_f64()).map(|ms| ms / 1000.),
                cost: v.get("total_cost_usd").and_then(|t| t.as_f64()),
                failed: v.get("is_error").and_then(|e| e.as_bool()).unwrap_or(false),
            }),
            (Output::ClaudeStream, _) => {}
            // Codex: `item.*` events carry messages and commands.
            (Output::CodexJson, t) if t.starts_with("item.") => {
                let Some(item) = v.get("item") else { continue };
                let id = item.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
                match item.get("type").and_then(|x| x.as_str()) {
                    Some("agent_message") if t == "item.completed" => out.push(Step::Said(item.get("text").and_then(|x| x.as_str()).unwrap_or("").to_string())),
                    Some("command_execution") => {
                        let done = t == "item.completed";
                        let step = Step::Tool { name: "shell".into(), input: item.get("command").map(short).unwrap_or_default(), output: done.then(|| item.get("aggregated_output").and_then(|x| x.as_str()).unwrap_or("").to_string()), failed: item.get("exit_code").and_then(|x| x.as_i64()).is_some_and(|c| c != 0) };
                        match tools.get(&id) { Some(&i) => out[i] = step, None => { tools.insert(id, out.len()); out.push(step); } }
                    }
                    Some("file_change") if t == "item.completed" => {
                        let paths: Vec<String> = item.get("changes").and_then(|c| c.as_array()).into_iter().flatten().filter_map(|c| c.get("path").and_then(|p| p.as_str()).map(str::to_string)).collect();
                        out.push(Step::Tool { name: "edit".into(), input: paths.join(", "), output: Some(String::new()), failed: item.get("status").and_then(|x| x.as_str()) == Some("failed") });
                    }
                    Some("mcp_tool_call") => {
                        let done = t == "item.completed";
                        let name = item.get("tool").and_then(|x| x.as_str()).unwrap_or("tool").to_string();
                        let step = Step::Tool { name, input: item.get("arguments").map(short).unwrap_or_default(), output: done.then(String::new), failed: item.get("status").and_then(|x| x.as_str()) == Some("failed") };
                        match tools.get(&id) { Some(&i) => out[i] = step, None => { tools.insert(id, out.len()); out.push(step); } }
                    }
                    _ => {}
                }
            }
            // A turn that failed, or an error the run could not get past.
            (Output::CodexJson, "turn.failed" | "error") => {
                let text = v.pointer("/error/message").or(v.get("message")).and_then(|x| x.as_str()).unwrap_or("").to_string();
                out.push(Step::Done { text, secs: None, cost: None, failed: true });
            }
            (Output::CodexJson, _) => {}
            // Pi and anything else: what it says, as text.
            (_, _) => {
                let t = v.get("text").or(v.get("content")).or(v.get("message")).map(content_text).unwrap_or_default();
                if !t.trim().is_empty() { out.push(Step::Said(t)) }
            }
        }
    }
    out
}

/// The agent's own session for `run`, as its log reports it near the start
/// (Claude Code's `session_id`, Codex's `thread.started`): what 继续 resumes.
pub fn session(run: &str, output: Output) -> Option<String> {
    use std::io::BufRead;
    let f = std::fs::File::open(log_path(run)).ok()?;
    for line in std::io::BufReader::new(f).split(b'\n').take(200).map_while(Result::ok) {
        let line = String::from_utf8_lossy(&line);
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
        let id = match output {
            Output::ClaudeStream => v.get("session_id"),
            Output::CodexJson if v.get("type").and_then(|t| t.as_str()) == Some("thread.started") => v.get("thread_id"),
            _ => None,
        };
        if let Some(id) = id.and_then(|x| x.as_str()).filter(|x| !x.is_empty()) { return Some(id.to_string()) }
    }
    None
}

/// What a run ended by saying: its result's text, else the last thing it said.
pub fn result(steps: &[Step]) -> Option<String> {
    let done = steps.iter().rev().find_map(|s| match s { Step::Done { text, failed: false, .. } if !text.trim().is_empty() => Some(text.trim().to_string()), _ => None });
    done.or_else(|| steps.iter().rev().find_map(|s| match s { Step::Said(t) if !t.trim().is_empty() => Some(t.trim().to_string()), _ => None }))
}

/// Whether `dir` is in a git repository (a worktree can be made from it).
pub fn is_git(dir: &Path) -> bool {
    hidden("git").arg("-C").arg(dir).args(["rev-parse", "--is-inside-work-tree"]).stdin(std::process::Stdio::null()).output().is_ok_and(|o| o.status.success() && o.stdout.starts_with(b"true"))
}

/// A worktree of the repository at `repo` for a task, on a new branch named
/// after `title` and `short` (a few characters of the run's id), in this
/// computer's application data: its folder and branch, or git's complaint.
pub fn make_worktree(repo: &Path, title: &str, short: &str) -> Result<(PathBuf, String), String> {
    let slug: String = title.chars().filter_map(|c| if c.is_ascii_alphanumeric() { Some(c.to_ascii_lowercase()) } else if c.is_whitespace() || c == '-' || c == '_' { Some('-') } else { None })
        .collect::<String>().split('-').filter(|p| !p.is_empty()).take(5).collect::<Vec<_>>().join("-");
    let branch = if slug.is_empty() { format!("quiet/task-{short}") } else { format!("quiet/{slug}-{short}") };
    let top = hidden("git").arg("-C").arg(repo).args(["rev-parse", "--show-toplevel"]).stdin(std::process::Stdio::null()).output().map_err(|e| e.to_string())?;
    if !top.status.success() { return Err(String::from_utf8_lossy(&top.stderr).trim().to_string()) }
    let top = PathBuf::from(String::from_utf8_lossy(&top.stdout).trim());
    let name = top.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "repo".into());
    let base = if std::env::var_os("QUIET_MD_HOME").is_some() { fdl_core::vfs::temp_dir().join("quiet-md-worktrees") } else { dirs::data_local_dir().unwrap_or_else(fdl_core::vfs::temp_dir).join("quiet-md").join("worktrees") };
    let path = base.join(format!("{name}-{short}"));
    let _ = std::fs::create_dir_all(&base);
    let out = hidden("git").arg("-C").arg(&top).args(["worktree", "add", "-b", &branch]).arg(&path).stdin(std::process::Stdio::null()).output().map_err(|e| e.to_string())?;
    if !out.status.success() { return Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
    // The folder inside the repository the task was given, in the worktree.
    let inner = repo.canonicalize().ok().and_then(|r| top.canonicalize().ok().and_then(|t| r.strip_prefix(&t).ok().map(Path::to_path_buf))).unwrap_or_default();
    Ok((path.join(inner), branch))
}

/// The run's last line of output, for a failure's note.
pub fn last_line(run: &str) -> Option<String> {
    let t = String::from_utf8_lossy(&std::fs::read(log_path(run)).ok()?).to_string();
    let l = t.lines().rev().find(|l| !l.trim().is_empty())?;
    // stream-json's result: its text, not the JSON.
    let s = serde_json::from_str::<serde_json::Value>(l).ok().and_then(|v| v.get("result").and_then(|r| r.as_str()).map(str::to_string)).unwrap_or_else(|| l.to_string());
    Some(s.chars().take(200).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_claude_log_reads_as_steps() {
        let run = format!("r-test{}", fdl_core::vfs::process_id());
        std::fs::write(log_path(&run), [
            r#"{"type":"system","subtype":"init"}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Reading it."},{"type":"tool_use","id":"tu1","name":"Bash","input":{"command":"quiet read Plan"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tu1","content":"Revenue 12"}]}}"#,
            r#"{"type":"result","result":"Replied.","duration_ms":4200,"total_cost_usd":0.012,"is_error":false}"#,
        ].join("\n")).unwrap();
        let s = steps(&run, Output::ClaudeStream);
        assert_eq!(s.len(), 3, "{s:?}");
        assert_eq!(s[0], Step::Said("Reading it.".into()));
        assert_eq!(s[1], Step::Tool { name: "Bash".into(), input: "quiet read Plan".into(), output: Some("Revenue 12".into()), failed: false });
        assert!(matches!(&s[2], Step::Done { secs: Some(x), .. } if (*x - 4.2).abs() < 1e-9));
        assert_eq!(last_line(&run).as_deref(), Some("Replied."));
        assert_eq!(result(&s).as_deref(), Some("Replied."));
        let _ = std::fs::remove_file(log_path(&run));
    }

    #[test]
    fn a_run_reports_its_session_and_last_words() {
        let run = format!("r-test-s{}", fdl_core::vfs::process_id());
        std::fs::write(log_path(&run), [
            r#"{"type":"system","subtype":"init","session_id":"abc-123","cwd":"/repo"}"#,
            r#"{"type":"result","result":"","is_error":false}"#,
        ].join("\n")).unwrap();
        assert_eq!(session(&run, Output::ClaudeStream).as_deref(), Some("abc-123"));
        std::fs::write(log_path(&run), [
            r#"{"type":"thread.started","thread_id":"t-77"}"#,
            r#"{"type":"item.started","item":{"id":"i1","type":"command_execution","command":"cargo test","status":"in_progress"}}"#,
            r#"{"type":"item.completed","item":{"id":"i1","type":"command_execution","command":"cargo test","aggregated_output":"ok","exit_code":0}}"#,
            r#"{"type":"item.completed","item":{"id":"i2","type":"file_change","changes":[{"path":"src/a.rs","kind":"update"}],"status":"completed"}}"#,
            r#"{"type":"item.completed","item":{"id":"i3","type":"agent_message","text":"改好了：src/a.rs"}}"#,
        ].join("\n")).unwrap();
        assert_eq!(session(&run, Output::CodexJson).as_deref(), Some("t-77"));
        let s = steps(&run, Output::CodexJson);
        assert_eq!(s.len(), 3, "{s:?}");
        assert_eq!(s[1], Step::Tool { name: "edit".into(), input: "src/a.rs".into(), output: Some(String::new()), failed: false });
        assert_eq!(result(&s).as_deref(), Some("改好了：src/a.rs"));
        let _ = std::fs::remove_file(log_path(&run));
    }

    #[test]
    fn a_windows_shim_is_started_as_what_it_runs() {
        let at = Path::new(if cfg!(windows) { r"C:\Users\me\AppData\Roaming\npm\claude.cmd" } else { "/home/me/npm/claude.cmd" });
        let sep = |p: &str| p.replace(['\\', '/'], std::path::MAIN_SEPARATOR_STR);
        // npm's cmd-shim: its own folder's node.exe first, then the script.
        let npm = "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\nSETLOCAL\r\nCALL :find_dp0\r\n\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n) ELSE (\r\n  SET \"_prog=node\"\r\n  SET PATHEXT=%PATHEXT:;.JS;=;%\r\n)\r\n\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\@anthropic-ai\\claude-code\\cli.js\" %*\r\n";
        assert_eq!(shim_target(at, npm), Some(at.parent().unwrap().join(sep(r"node_modules\@anthropic-ai\claude-code\cli.js"))));
        // A package whose command is a program of its own.
        let native = "@ECHO off\r\nSETLOCAL\r\nCALL :find_dp0\r\n\"%dp0%\\node_modules\\@openai\\codex\\bin\\codex.exe\"   %*\r\n";
        assert_eq!(shim_target(at, native), Some(at.parent().unwrap().join(sep(r"node_modules\@openai\codex\bin\codex.exe"))));
        // pnpm's, and Yarn's that only calls another shim.
        let pnpm = "@SETLOCAL\r\n@IF EXIST \"%~dp0\\node.exe\" (\r\n  \"%~dp0\\node.exe\"  \"%~dp0\\..\\@anthropic-ai\\claude-code\\cli.js\" %*\r\n) ELSE (\r\n  @SET PATHEXT=%PATHEXT:;.JS;=;%\r\n  node  \"%~dp0\\..\\@anthropic-ai\\claude-code\\cli.js\" %*\r\n)\r\n";
        assert_eq!(shim_target(at, pnpm), Some(at.parent().unwrap().join(sep(r"..\@anthropic-ai\claude-code\cli.js"))));
        assert_eq!(shim_target(at, "@\"%~dp0\\..\\Data\\global\\node_modules\\.bin\\claude.cmd\" %*\r\n"), Some(at.parent().unwrap().join(sep(r"..\Data\global\node_modules\.bin\claude.cmd"))));
        assert_eq!(shim_target(at, "@echo off\r\npython \"%~dp0\\run.py\" %*\r\n"), None);

        // Started: the script with the shim's Node, a prompt's lines kept; any other batch file gets them on one line.
        let dir = fdl_core::vfs::temp_dir().join(format!("quiet-shim-test-{}", fdl_core::vfs::process_id()));
        let _ = std::fs::remove_dir_all(&dir);
        let js = dir.join("node_modules").join("@anthropic-ai").join("claude-code").join("cli.js");
        std::fs::create_dir_all(js.parent().unwrap()).unwrap();
        std::fs::write(&js, "").unwrap();
        let node = dir.join(if cfg!(windows) { "node.exe" } else { "node" });
        std::fs::write(&node, "").unwrap();
        std::fs::write(dir.join("claude.cmd"), npm).unwrap();
        let argv = vec!["-p".to_string(), "第一行\n第二行 \"引号\" & ^ %PATH%".to_string()];
        assert_eq!(launch(&dir.join("claude.cmd"), &argv), (node.clone(), vec![js.to_string_lossy().to_string(), argv[0].clone(), argv[1].clone()]));
        std::fs::write(dir.join("other.bat"), "@echo off\r\necho %*\r\n").unwrap();
        assert_eq!(launch(&dir.join("other.bat"), &argv).1, vec!["-p".to_string(), "第一行 第二行 \"引号\" & ^ %PATH%".to_string()]);
        assert_eq!(launch(&node, &argv), (node.clone(), argv.clone()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
