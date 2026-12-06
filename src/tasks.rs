//! 待办指派 from the window's side (docs/design/AGENT_TASKS.md): a to-do
//! given to an agent is a thread of the document's comments with a `task`,
//! its anchor the to-do's text; its runs are the comments' runs, started
//! where the task says (the library, a folder, a worktree of a repository),
//! and what they do is handed to the editor (`TaskLook`) to draw under the
//! to-do. A run that succeeds ticks the to-do, once.

use crate::agent_runs::{self, Step};
use crate::app::Workspace;
use crate::editor::tasks::{TaskAct, TaskLook, TaskView};
use crate::settings::tr;
use fdl_core::model::{Block, BlockId, BlockKind, Document};
use fdl_core::store::comments::{self, Change, Obj, Run, RunState, Task, Thread};
use gpui::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The block thread `id` is on, a to-do, and its text and what is under it (Markdown).
fn todo_of(doc: &Document, id: &str) -> Option<(BlockId, String, String)> {
    fn find<'a>(bs: &'a [Block], id: &str) -> Option<&'a Block> {
        bs.iter().find_map(|b| {
            let here = matches!(b.kind, BlockKind::Todo { .. }) && b.text.runs.iter().any(|r| r.marks.comments.as_deref().is_some_and(|c| c.iter().any(|x| &**x == id)));
            if here { Some(b) } else { find(&b.children, id) }
        })
    }
    let b = find(&doc.blocks, id)?;
    let detail = if b.children.is_empty() { String::new() } else { fdl_core::markdown::export(&Document { blocks: b.children.clone(), ..Default::default() }, &Default::default()).text };
    Some((b.id, b.text.visible().text.trim().to_string(), detail))
}

/// A run's folder as an agent may write it: as given, and with links resolved.
fn roots(cwd: Option<&str>) -> Vec<String> {
    let Some(c) = cwd.filter(|c| !c.is_empty()) else { return vec![] };
    let mut v = vec![c.to_string()];
    #[cfg(unix)]
    if let Ok(real) = std::fs::canonicalize(c) && real.as_os_str() != c { v.insert(0, real.to_string_lossy().to_string()); }
    // Windows: agents write C:/… as often as C:\… (Node), and Git Bash's /c/… in commands.
    #[cfg(windows)]
    {
        let f = c.replace('\\', "/");
        if let [d, b':', b'/', ..] = f.as_bytes() && d.is_ascii_alphabetic() { v.push(format!("/{}{}", (*d as char).to_ascii_lowercase(), &f[2..])); }
        if f != c { v.push(f); }
    }
    v
}

impl Workspace {
    /// 指派 from the editor: to-do `block` given as `task`, its first run started.
    pub(crate) fn assign_todo(&mut self, block: BlockId, task: Task, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(ed), Some(doc)) = (self.editor.clone(), self.current.clone()) else { return };
        if self.comments.doc.as_deref() != Some(doc.as_str()) { self.comments_opened(window, cx); }
        let t = comments::new_id("t");
        let anchor = ed.update(cx, |e, _| if e.core.add_comment_on(block, &t) { comments::anchors(&e.core.doc).remove(&t) } else { None });
        let Some(anchor) = anchor else { return };
        let (r, ask) = comments::ask_task(&t, &task.agent, &fdl_core::store::meta_device_id(), None);
        let mut changes = comments::assign(&t, &anchor, &task);
        changes.extend(ask);
        if !self.write_comments(&changes, cx) { ed.update(cx, |e, _| e.core.drop_comment(&t)); return }
        let mut local = agent_runs::local();
        local.last_agent = Some(task.agent.clone());
        if !task.dir.is_empty() { local.used_dir(&task.dir); }
        agent_runs::save_local(&local);
        self.start_run(&r, window, cx);
        self.push_task_look(window, cx);
    }

    /// Where a task's run works and what it is told. 继续 goes on in the
    /// folder its session ran in; otherwise the task's folder, or a worktree of
    /// it: the one an earlier run made (重试), else a new one.
    pub(crate) fn task_start(&mut self, doc: &str, thread: &Thread, task: &Task, run: &Run, library: &Path, agent: &str, zh: bool, cx: &mut Context<Self>) -> Result<(PathBuf, Option<String>, String), String> {
        let earlier: Vec<Run> = self.comments.all.runs_of(&thread.id).into_iter().filter(|r| r.id != run.id).cloned().collect();
        if let Some(s) = &run.resume {
            let prev = earlier.iter().rev().find(|r| r.session.as_deref() == Some(s.as_str()));
            let cwd = prev.and_then(|r| r.cwd.clone()).map(PathBuf::from).filter(|p| p.is_dir()).ok_or_else(|| tr("上次运行的目录已经不在了", "The folder of the last run is gone").to_string())?;
            return Ok((cwd, prev.and_then(|r| r.branch.clone()), comments::follow_prompt(run.ask.as_deref().unwrap_or(""), zh)));
        }
        let (todo, detail) = self.editor.as_ref().and_then(|ed| todo_of(&ed.read(cx).core.doc, &thread.id)).map(|(_, t, d)| (t, d)).unwrap_or_else(|| (thread.anchor.text(), String::new()));
        let dir = if task.dir.is_empty() { library.to_path_buf() } else { PathBuf::from(&task.dir) };
        if !dir.is_dir() { return Err(crate::localized_format!("文件夹不存在：{}", "The folder isn't there: {}", dir.display())) }
        let (cwd, branch) = if task.worktree {
            match earlier.iter().rev().find(|r| r.branch.is_some() && r.cwd.as_ref().is_some_and(|c| Path::new(c).is_dir())) {
                Some(r) => (PathBuf::from(r.cwd.clone().unwrap_or_default()), r.branch.clone()),
                None => {
                    let short: String = run.id.chars().rev().take(5).collect::<Vec<_>>().into_iter().rev().collect();
                    let (p, b) = agent_runs::make_worktree(&dir, &todo, &short).map_err(|e| crate::localized_format!("建不了 worktree：{}", "Couldn't make the worktree: {}", e))?;
                    (p, Some(b))
                }
            }
        } else { (dir.clone(), None) };
        let (cwd_s, repo_s) = (cwd.to_string_lossy().to_string(), dir.to_string_lossy().to_string());
        let place = comments::Place { cwd: &cwd_s, library: cwd == library, worktree: branch.as_deref().map(|b| (b, repo_s.as_str())) };
        let prompt = comments::task_prompt(doc, thread, &todo, &detail, &place, agent, zh);
        Ok((cwd, branch, prompt))
    }

    /// A task's run ended: done when it exited cleanly (its last words its
    /// summary), asking when those words end on a question (`QUESTION:`),
    /// else failed with its last line; its session kept for 继续.
    pub(crate) fn task_run_ended(&mut self, r: &Run, code: i32) -> Vec<Change> {
        let output = comments::agent_named(&r.agent).map(|a| a.output).unwrap_or(comments::Output::Text);
        let steps = agent_runs::steps(&r.id, output);
        let mut ch = vec![];
        if let Some(s) = agent_runs::session(&r.id, output) { ch.push(Change::new(Obj::Run, &r.id, "session", s)); }
        let failed = steps.iter().any(|s| matches!(s, Step::Done { failed: true, .. }));
        if code == 0 && !failed {
            let said = agent_runs::result(&steps);
            let asked = said.as_deref().and_then(comments::question);
            if let Some(t) = asked.clone().or(said) { ch.push(Change::new(Obj::Run, &r.id, "result", t)); }
            ch.extend(comments::run_state(&r.id, if asked.is_some() { RunState::Asking } else { RunState::Done }, None));
        } else {
            ch.extend(comments::run_state(&r.id, RunState::Failed, agent_runs::last_line(&r.id).as_deref()));
        }
        self.comments.steps.remove(&r.id);
        ch
    }

    /// What a run view asked.
    pub(crate) fn task_act(&mut self, thread: &str, act: TaskAct, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.comments.all.thread(thread).cloned() else { return };
        let Some(task) = t.task.clone() else { return };
        let last = self.comments.all.last_run(thread).cloned();
        let me = fdl_core::store::meta_device_id();
        match act {
            TaskAct::Stop => if let Some(r) = last.filter(|r| r.state.active()) { self.stop_run(&r.id, cx); },
            TaskAct::Retry => {
                let (r, ch) = comments::ask_task(thread, &task.agent, &me, None);
                if self.write_comments(&ch, cx) { self.start_run(&r, window, cx); }
            }
            TaskAct::Follow(said) => {
                let Some(session) = last.and_then(|r| r.session) else { return };
                let (r, ch) = comments::ask_task(thread, &task.agent, &me, Some((&session, &said)));
                if self.write_comments(&ch, cx) { self.start_run(&r, window, cx); }
            }
            TaskAct::Unassign => {
                if let Some(r) = last.filter(|r| r.state.active()) { self.stop_run(&r.id, cx); }
                if self.write_comments(&[Change::new(Obj::Thread, thread, "deleted", true)], cx)
                    && let Some(ed) = self.editor.clone() { ed.update(cx, |e, _| e.core.drop_comment(thread)); }
            }
        }
        self.push_task_look(window, cx);
    }

    /// The run views' contents, handed to the editor; a task that succeeded
    /// since it was last looked at ticks its to-do (once: `checked`).
    pub(crate) fn push_task_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ed) = self.editor.clone() else { return };
        if self.comments.doc != self.current { return }
        let tasks: Vec<Thread> = self.comments.all.tasks().cloned().collect();
        let mut views = HashMap::new();
        let mut ticks: Vec<(String, String)> = vec![];
        for t in &tasks {
            let (Some(task), Some(r)) = (t.task.as_ref(), self.comments.all.last_run(&t.id).cloned()) else { continue };
            let agent = comments::agent_named(&task.agent);
            let output = agent.as_ref().map(|a| a.output).unwrap_or(comments::Output::Text);
            let steps = self.steps_of(&r.id, output);
            // A worktree goes by its repository's name.
            let dir = if r.branch.is_some() && !task.dir.is_empty() { Some(task.dir.clone()) } else { r.cwd.clone().or_else(|| (!task.dir.is_empty()).then(|| task.dir.clone())) };
            let name = dir.as_deref().filter(|d| !task.dir.is_empty() || Some(*d) != self.top_dir_str().as_deref())
                .map(|d| Path::new(d).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())
                .unwrap_or_else(|| tr("笔记库", "This library").to_string());
            let place = match &r.branch { Some(b) => format!("{name} ({b})"), None => name };
            let can_follow = r.session.is_some() && agent.as_ref().is_some_and(|a| !a.resume_args.is_empty());
            if r.state == RunState::Done && t.checked.as_deref() != Some(r.id.as_str()) && r.device == fdl_core::store::meta_device_id() { ticks.push((t.id.clone(), r.id.clone())); }
            views.insert(Arc::from(t.id.as_str()), TaskView {
                agent: agent.as_ref().map(|a| a.name.clone()).unwrap_or_else(|| task.agent.clone()),
                letter: agent.as_ref().map(|a| a.letter.clone()).unwrap_or_else(|| "A".into()),
                color: agent.as_ref().map(|a| a.color.clone()).unwrap_or_else(|| "#8a8f98".into()),
                roots: roots(r.cwd.as_deref()), place, cwd: r.cwd.clone(), state: r.state, started: r.started, ended: r.ended, steps,
                result: r.result.clone(), note: r.note.clone(), ask: r.ask.clone(), can_follow,
            });
        }
        // Done since last seen: the to-do ticked, and that run remembered so an untick stays.
        if !ticks.is_empty() {
            let done: Vec<(String, String)> = ed.update(cx, |e, cx| ticks.into_iter().filter(|(t, _)| todo_of(&e.core.doc, t).is_some_and(|(b, _, _)| e.tick_todo(b, window, cx))).collect());
            let ch: Vec<Change> = done.iter().map(|(t, r)| Change::new(Obj::Thread, t, "checked", r)).collect();
            if !ch.is_empty() { self.write_comments(&ch, cx); }
        }
        ed.update(cx, |e, cx| e.set_task_look(TaskLook { views }, cx));
    }

    /// A run's steps from its log, read again only when the log grew.
    fn steps_of(&mut self, run: &str, output: comments::Output) -> Vec<Step> {
        let len = std::fs::metadata(agent_runs::log_path(run)).map(|m| m.len()).unwrap_or(0);
        if let Some((l, s)) = self.comments.steps.get(run) && *l == len { return s.clone() }
        let s = agent_runs::steps(run, output);
        self.comments.steps.insert(run.to_string(), (len, s.clone()));
        s
    }

    fn top_dir_str(&self) -> Option<String> {
        let doc = self.comments.doc.clone()?;
        self.store.with(Some(&doc), |s| Ok(s.top_dir().to_string_lossy().to_string())).ok()
    }
}
