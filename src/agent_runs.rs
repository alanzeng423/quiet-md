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
}

fn local_path() -> PathBuf { fdl_core::store::Store::settings_dir().join("comment-agents.json") }

pub fn local() -> Local { std::fs::read(local_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }

pub fn save_local(l: &Local) {
    if let Ok(b) = serde_json::to_vec_pretty(l) { let _ = std::fs::write(local_path(), b); }
}

/// Where runs keep what they printed: this computer's, never synced.
pub fn runs_dir() -> PathBuf {
    let d = if std::env::var_os("QUIET_MD_HOME").is_some() { std::env::temp_dir().join("quiet-md-agent-runs") } else { dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("quiet-md").join("agent-runs") };
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn log_path(run: &str) -> PathBuf { runs_dir().join(format!("{run}.jsonl")) }
fn exit_path(run: &str) -> PathBuf { runs_dir().join(format!("{run}.exit")) }

/// Folders an agent's command is often in that an app opened from the
/// Finder does not have on its PATH (npm, Homebrew, the agents' own installers).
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
    let names: Vec<String> = if cfg!(windows) { vec![format!("{}.exe", a.command), format!("{}.cmd", a.command)] } else { vec![a.command.clone()] };
    std::env::split_paths(&run_path()).flat_map(|d| names.iter().map(move |n| d.join(n)).collect::<Vec<_>>()).find(|p| p.is_file())
}

/// The agents that can be asked here: the registry's whose command is found.
pub fn available() -> Vec<(Agent, PathBuf)> { fdl_core::store::comments::registry().into_iter().filter_map(|a| find(&a).map(|p| (a, p))).collect() }

/// Start agent `a` (its command `cmd`) for `run` in folder `cwd` with the task `prompt`. Its pid.
pub fn start(run: &str, a: &Agent, cmd: &Path, prompt: &str, cwd: &Path) -> std::io::Result<u32> {
    let log = std::fs::File::create(log_path(run))?;
    let _ = std::fs::remove_file(exit_path(run));
    let mut c = std::process::Command::new(cmd);
    c.args(a.args.iter().map(|x| if x == "{prompt}" { prompt.to_string() } else { x.clone() }))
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
    if let Ok(s) = std::fs::read_to_string(exit_path(run)) { return Some(s.trim().parse().unwrap_or(-1)); }
    let pid = pid?;
    (!alive(pid)).then_some(-1)
}

fn alive(pid: u32) -> bool {
    #[cfg(unix)]
    { std::process::Command::new("kill").args(["-0", &pid.to_string()]).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success()) }
    #[cfg(windows)]
    { std::process::Command::new("tasklist").args(["/FI", &format!("PID eq {pid}"), "/NH"]).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&pid.to_string())) }
    #[cfg(not(any(unix, windows)))]
    { let _ = pid; false }
}

/// Stop `run`'s process and whatever it started.
pub fn stop(pid: u32) {
    #[cfg(unix)]
    { let _ = std::process::Command::new("kill").args(["-TERM", &format!("-{pid}")]).status(); }
    #[cfg(windows)]
    { let _ = std::process::Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).status(); }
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
    let Ok(text) = std::fs::read_to_string(log_path(run)) else { return vec![] };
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
                    _ => {}
                }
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

/// The run's last line of output, for a failure's note.
pub fn last_line(run: &str) -> Option<String> {
    let t = std::fs::read_to_string(log_path(run)).ok()?;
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
        let run = format!("r-test{}", std::process::id());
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
        let _ = std::fs::remove_file(log_path(&run));
    }
}
