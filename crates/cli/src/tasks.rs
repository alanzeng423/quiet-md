//! `quiet task`: 待办指派 (docs/design/AGENT_TASKS.md), to-dos given to an
//! agent. A task is a comment thread with a `task` (core's `store::comments`)
//! anchored on the to-do's text; its runs are started by the app on this
//! computer. `assign` writes the task with its first run queued, and the app
//! starts it once the document is open there; `unassign` takes it away (and
//! stops a run of this computer's still going).

use fdl_core::model::BlockKind;
use fdl_core::store::comments::{self, Change, Comments, Obj, Run, RunState, Task, Thread};
use serde_json::{Value, json};

use crate::Args;
use crate::blocks;
use crate::fail::{R, fail};
use crate::session::{Session, date};

/// Where a task is: its top-level folder, its document, the comments there.
struct Found { top: String, doc: String, all: Comments }

fn find(s: &mut Session, task: &str) -> R<Found> {
    let keys: Vec<String> = s.tops.folders.iter().filter(|r| r.error.is_none()).map(|r| r.key.clone()).collect();
    for top in keys {
        let store = s.lib(&top)?;
        for doc in store.commented() {
            let all = store.comments(&doc);
            if all.tasks().any(|t| t.id == task) { return Ok(Found { top, doc, all }); }
        }
    }
    Err(fail("not_found", format!("no task {task}")).hint("`quiet task list DOC` lists a document's tasks"))
}

fn state(r: Option<&Run>) -> &'static str {
    match r.map(|r| r.state) {
        None => "none",
        Some(RunState::Queued) => "queued",
        Some(RunState::Running) => "running",
        Some(RunState::Done) => "done",
        Some(RunState::NoReply) => "ended",
        Some(RunState::Failed) => "failed",
        Some(RunState::Stopped) => "stopped",
        Some(RunState::Asking) => "asking",
    }
}

fn agent_name(id: &str) -> String { comments::agent_named(id).map(|a| a.name).unwrap_or_else(|| id.to_string()) }

fn line(s: &str, n: usize) -> String {
    let one = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= n { one } else { format!("{}…", one.chars().take(n).collect::<String>()) }
}

fn run_json(r: &Run) -> Value {
    json!({ "id": r.id, "state": state(Some(r)), "started": date(r.started), "ended": r.ended.map(date), "cwd": r.cwd, "branch": r.branch,
            "session": r.session, "asked": r.ask, "result": r.result, "note": r.note })
}

fn task_json(t: &Thread, c: &Comments, full: bool) -> Value {
    let task = t.task.clone().unwrap_or_else(|| Task { agent: String::new(), dir: String::new(), worktree: false, note: String::new() });
    let last = c.last_run(&t.id);
    let mut v = json!({ "id": t.id, "ref": t.anchor.block, "todo": t.anchor.text(), "detached": t.anchor.detached, "agent": agent_name(&task.agent),
                        "dir": if task.dir.is_empty() { Value::Null } else { json!(task.dir) }, "worktree": task.worktree, "state": state(last) });
    if full {
        v["note"] = json!(task.note);
        v["runs"] = json!(c.runs_of(&t.id).iter().map(|r| run_json(r)).collect::<Vec<_>>());
    } else if let Some(r) = last {
        v["result"] = json!(r.result.as_deref().or(r.note.as_deref()).map(|s| line(s, 120)));
    }
    v
}

/// `quiet task list|read|assign|unassign …`.
pub fn command(s: &mut Session, a: &Args, out: &mut String) -> R<()> {
    let json_out = a.has("json");
    let dry = a.has("dry-run");
    let sub = a.nth(0, "what to do: list, read, assign or unassign")?.to_string();
    match sub.as_str() {
        "list" | "ls" => {
            let spec = a.nth(1, "a document")?;
            let doc = s.find_entry(spec)?;
            let top = s.top_of(&doc)?;
            let path = s.entry_by_id(&doc).map(|e| s.label(e)).unwrap_or_default();
            let all = s.lib(&top)?.comments(&doc);
            let shown: Vec<&Thread> = all.tasks().collect();
            if json_out { *out += &format!("{}\n", json!({ "doc": path, "tasks": shown.iter().map(|t| task_json(t, &all, false)).collect::<Vec<_>>() })); return Ok(()); }
            if shown.is_empty() { *out += &format!("{path}: no to-do is given to an agent\n"); return Ok(()); }
            for t in shown {
                let task = t.task.as_ref().unwrap();
                let last = all.last_run(&t.id);
                let place = if task.dir.is_empty() { "library".to_string() } else { task.dir.clone() } + if task.worktree { " (worktree)" } else { "" };
                let said = last.and_then(|r| r.result.as_deref().or(r.note.as_deref())).map(|s| line(s, 60)).unwrap_or_default();
                *out += &format!("{}\t{}\t{}\t{place}\t「{}」\t{said}\n", t.id, state(last), agent_name(&task.agent), line(&t.anchor.text(), 30));
            }
            Ok(())
        }
        "read" | "show" => {
            let id = a.nth(1, "a task (t-…)")?.to_string();
            let f = find(s, &id)?;
            let path = s.entry_by_id(&f.doc).map(|e| s.label(e)).unwrap_or_default();
            let t = f.all.thread(&id).unwrap();
            if json_out { let mut v = task_json(t, &f.all, true); v["doc"] = json!(path); *out += &format!("{v}\n"); return Ok(()); }
            let task = t.task.as_ref().unwrap();
            *out += &format!("{id} in {path}{} — {}\n", if t.anchor.detached { String::new() } else { t.anchor.block.clone() }, agent_name(&task.agent));
            *out += &format!("to-do: 「{}」{}\n", t.anchor.text(), if t.anchor.detached { " (since deleted)" } else { "" });
            *out += &format!("runs in: {}{}\n", if task.dir.is_empty() { "the library" } else { &task.dir }, if task.worktree { ", a worktree of its own" } else { "" });
            if !task.note.trim().is_empty() { *out += &format!("note: {}\n", task.note.trim()); }
            for r in f.all.runs_of(&id) {
                *out += &format!("\n{} {} {}{}\n", r.id, state(Some(r)), date(r.started), r.ended.map(|e| format!(" – {}", date(e))).unwrap_or_default());
                if let Some(c) = &r.cwd { *out += &format!("  in {c}{}\n", r.branch.as_ref().map(|b| format!(" (branch {b})")).unwrap_or_default()); }
                if let Some(q) = &r.ask { *out += &format!("  asked: {}\n", q.trim()); }
                if let Some(x) = &r.result { *out += &format!("  {}\n", x.trim().replace('\n', "\n  ")); }
                if let Some(n) = &r.note { *out += &format!("  ({})\n", n.trim()); }
            }
            Ok(())
        }
        "assign" => {
            let spec = a.nth(1, "a to-do: DOC#REF")?.to_string();
            let split = s.split_doc(&json!({ "doc": spec }))?;
            let at = split.get("at").and_then(|v| v.as_str()).map(str::to_string)
                .ok_or_else(|| fail("usage", "assign needs a to-do: DOC#REF").hint("refs come from `quiet blocks DOC --kind todo`"))?;
            let doc = s.find_entry(split["doc"].as_str().unwrap_or_default())?;
            let top = s.top_of(&doc)?;
            let agent = a.get("agent").unwrap_or("claude").to_string();
            if comments::agent_named(&agent).is_none() {
                return Err(fail("bad_args", format!("no agent {agent:?}")).hint(format!("one of: {}", comments::registry().iter().map(|x| x.id.clone()).collect::<Vec<_>>().join(", "))));
            }
            let dir = match a.get("dir").filter(|d| !d.trim().is_empty()) {
                Some(d) => {
                    let p = std::path::absolute(d).map_err(|e| fail("bad_args", format!("{d}: {e}")))?;
                    if !p.is_dir() { return Err(fail("bad_args", format!("{} is not a folder", p.display()))); }
                    p.to_string_lossy().to_string()
                }
                None => String::new(),
            };
            let task = Task { agent: agent.clone(), dir, worktree: a.has("worktree"), note: a.get("note").unwrap_or("").trim().to_string() };
            let store = s.lib(&top)?;
            let mut d = store.load(&doc)?;
            let block = blocks::resolve(&d, &at)?;
            let b = blocks::find(&d, block).unwrap();
            if !matches!(b.kind, BlockKind::Todo { .. }) { return Err(fail("bad_args", format!("{at} is not a to-do"))); }
            if b.text.visible().text.trim().is_empty() { return Err(fail("bad_args", format!("the to-do at {at} has no text"))); }
            // The task's anchor: the to-do's whole text, as the app marks it.
            let t = comments::new_id("t");
            let mark: std::sync::Arc<str> = t.as_str().into();
            blocks::each_block(&mut d.blocks, &mut |x| if x.id == block { let n = x.text.len(); x.text.update_marks(0..n, |m| m.add_comment(&mark)); });
            let Some(anchor) = comments::anchors(&d).remove(&t) else { return Err(fail("bad_args", format!("{at} takes no task"))) };
            let all = store.comments(&doc);
            if let Some(old) = all.tasks().find(|x| !x.anchor.detached && x.anchor.block == anchor.block && x.anchor.text() == anchor.text()) {
                return Err(fail("bad_args", format!("this to-do is already given ({})", old.id)).hint(format!("`quiet task unassign {}` first", old.id)));
            }
            let (r, ask) = comments::ask_task(&t, &agent, &fdl_core::store::meta_device_id(), None);
            let mut ch = comments::assign(&t, &anchor, &task);
            ch.extend(ask);
            if !dry { store.write_comments(&doc, &ch)?; }
            *out += &if json_out { format!("{}\n", json!({ "task": t, "run": r, "agent": agent_name(&agent), "committed": !dry })) }
                else { format!("{} {t} to {} (run {r}); Quiet starts it once the document is open in the app\n", if dry { "would give" } else { "gave" }, agent_name(&agent)) };
            Ok(())
        }
        "unassign" | "rm" | "delete" => {
            let id = a.nth(1, "a task (t-…)")?.to_string();
            let f = find(s, &id)?;
            let mut ch = vec![Change::new(Obj::Thread, &id, "deleted", true)];
            // A run of this computer's still going is stopped, as 取消指派 in the app does.
            let me = fdl_core::store::meta_device_id();
            let going: Vec<&Run> = f.all.runs_of(&id).into_iter().filter(|r| r.state.active() && r.device == me).collect();
            for r in &going {
                if !dry && let Some(p) = r.pid { stop(p); }
                ch.extend(comments::run_state(&r.id, RunState::Stopped, None));
            }
            if !dry { s.lib(&f.top)?.write_comments(&f.doc, &ch)?; }
            *out += &if json_out { format!("{}\n", json!({ "task": id, "deleted": true, "stopped": going.iter().map(|r| r.id.clone()).collect::<Vec<_>>(), "committed": !dry })) }
                else { format!("{id} {}{}\n", if going.is_empty() { "unassigned" } else { "unassigned, its run stopped" }, if dry { " (dry run)" } else { "" }) };
            Ok(())
        }
        other => Err(fail("usage", format!("no task command {other:?}")).hint("`quiet help task`")),
    }
}

/// A run's process group ended, as the app's `agent_runs::stop` does,
/// quietly: what `kill` or `taskkill` says would end up in our output.
fn stop(pid: u32) {
    #[cfg(any(unix, windows))]
    use std::process::{Command, Stdio};
    #[cfg(unix)]
    { let _ = Command::new("kill").args(["-TERM", &format!("-{pid}")]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status(); }
    #[cfg(windows)]
    { let _ = Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status(); }
    #[cfg(not(any(unix, windows)))]
    let _ = pid;
}
