//! 评论 (docs/design/COMMENTS.md): the panel on the note's right, as 版本历史's
//! drawer, listing the open document's threads in the order of their text;
//! a new one from the selection (the editor's 评论, ⌘⌥M), replies, 解决 /
//! 重新打开, 删除 with 撤销. Writing @ and an agent's name (a picker lists the
//! agents found on this computer) asks it: a run, started here (`agent_runs`),
//! shown in its thread as the agent's face, its name and a turning ring until
//! it answers through `quiet comment reply`; what it did stays behind a faint
//! icon. Comments live beside the document (`store::comments`); the editor
//! carries their anchors as marks (`Marks::comments`), written back after each
//! save (`after_save`).

use crate::agent_runs::{self, Step};
use crate::app::{HEADER_H, Workspace};
use crate::design::{Button, ButtonSize, Popover, Segment, Segmented, color};
use crate::editor::comments::CommentLook;
use crate::input::{TextField, TextFieldEvent};
use crate::settings::tr;
use crate::theme::Theme;
use crate::ui::TipExt;
use fdl_core::model::{BlockKind, RichText};
use fdl_core::store::comments::{self, Agent, Author, Change, Comment, Comments, Obj, Run, RunState, Thread};
use gpui::{prelude::FluentBuilder, *};
use std::collections::HashSet;
use std::sync::Arc;

/// The panel's width, as 版本历史's.
pub const PANEL_W: f32 = 320.;

/// A comment being written: a new thread's first (`new`) or a reply.
pub(crate) struct Compose {
    thread: String,
    new: bool,
    field: Entity<TextField>,
    _subs: Vec<Subscription>,
}

/// The @ picker under a field: where the `@` is (bytes), what follows it, the row lit.
#[derive(Clone)]
struct Mention { at: usize, query: String, lit: usize }

/// The window's comments: the open document's, and the panel.
#[derive(Default)]
pub(crate) struct CommentsState {
    /// The document they are of.
    pub(crate) doc: Option<String>,
    pub(crate) all: Comments,
    /// 待办指派: each run's steps as last read from its log, and the log's length then.
    pub(crate) steps: std::collections::HashMap<String, (u64, Vec<Step>)>,
    /// The files read, as (name, size, modified): read again when they change.
    seen: Vec<(String, u64, std::time::SystemTime)>,
    pub open: bool,
    resolved_tab: bool,
    active: Option<String>,
    compose: Option<Compose>,
    mention: Option<Mention>,
    /// Runs whose 执行过程 is shown, and the tool calls opened in it.
    expanded: HashSet<String>,
    tools_open: HashSet<(String, usize)>,
    /// An agent asked for the first time: what that does, until 知道了.
    notice: Option<String>,
    /// The agents found here, looked for when the panel opens.
    agents: Vec<(Agent, std::path::PathBuf)>,
    scroll: ScrollHandle,
    tick: Option<Task<()>>,
}

fn agent_of(id: &str) -> Option<Agent> { comments::agent_named(id) }

fn name_of(a: &Author) -> String {
    match a {
        Author::Me => tr("我", "Me").to_string(),
        Author::Agent { agent } => agent_of(agent).map(|a| a.name).unwrap_or_else(|| agent.clone()),
        Author::Named { name } => name.clone(),
    }
}

pub(crate) fn hex(s: &str) -> Hsla {
    let v = u32::from_str_radix(s.trim_start_matches('#'), 16).unwrap_or(0x8a8f98);
    crate::theme::c(v)
}

/// A face: the agent's letter on its colour, the user's initial on grey.
fn avatar(a: &Author, size: f32) -> Div {
    let (letter, bg, fg) = match a {
        Author::Agent { agent } => match agent_of(agent) { Some(x) => (x.letter, hex(&x.color), gpui::white()), None => ("A".to_string(), color::muted(), color::foreground()) },
        Author::Me => (tr("我", "Me").chars().next().unwrap_or('M').to_string(), color::muted(), color::foreground()),
        Author::Named { name } => (name.chars().next().unwrap_or('?').to_uppercase().to_string(), color::muted(), color::foreground()),
    };
    div().flex_none().size(px(size)).rounded_full().bg(bg).flex().items_center().justify_center()
        .text_size(px(size * 0.5)).font_weight(FontWeight::SEMIBOLD).text_color(fg).child(letter)
}

fn when(secs: u64) -> String {
    let now = comments::now();
    if now.saturating_sub(secs) < 60 { return tr("刚刚", "Just now").to_string(); }
    crate::ui::format_time(secs)
}

fn elapsed(secs: u64) -> String {
    let d = comments::now().saturating_sub(secs);
    if d >= 3600 { format!("{}:{:02}:{:02}", d / 3600, d / 60 % 60, d % 60) } else { format!("{}:{:02}", d / 60, d % 60) }
}

impl Workspace {
    fn comment_dir_sig(&self, id: &str) -> Vec<(String, u64, std::time::SystemTime)> {
        let Ok(dir) = self.store.with(Some(id), |s| Ok(s.comments_dir(id))) else { return vec![] };
        let mut v: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten()
            .filter_map(|e| { let m = e.metadata().ok()?; Some((e.file_name().to_string_lossy().to_string(), m.len(), m.modified().ok()?)) }).collect();
        v.sort();
        v
    }

    /// A document was opened in the editor: its comments read and their
    /// anchors put on its text; the panel follows the files from now on.
    pub(crate) fn comments_opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.current.clone();
        if self.comments.doc != id {
            self.comments.compose = None;
            self.comments.mention = None;
            self.comments.active = None;
            self.comments.expanded.clear();
        }
        self.comments.doc = id.clone();
        self.comments.all = id.as_ref().map(|i| self.store.with(Some(i), |s| Ok(s.comments(i))).unwrap_or_default()).unwrap_or_default();
        self.comments.seen = id.as_ref().map(|i| self.comment_dir_sig(i)).unwrap_or_default();
        self.attach_comments(cx);
        self.push_task_look(window, cx);
        if self.comments.tick.is_none() {
            self.comments.tick = Some(cx.spawn_in(window, async move |w, cx| loop {
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                if w.update_in(cx, |w, window, cx| w.comments_tick(window, cx)).is_err() { break }
            }));
        }
    }

    /// Every shown thread's marks on the editor's text, from what is written (none moved).
    fn attach_comments(&mut self, cx: &mut Context<Self>) {
        let Some(ed) = self.editor.clone() else { return };
        let threads: Vec<Thread> = self.comments.all.live().chain(self.comments.all.tasks()).filter(|t| !t.anchor.detached).cloned().collect();
        ed.update(cx, |e, _| {
            for t in &threads {
                if !comments::on(&e.core.doc, &t.id) { comments::attach(&mut e.core.doc, &t.id, &t.anchor); }
            }
            e.core.generation += 1;
        });
        self.comment_look(cx);
    }

    /// What the editor draws: the open threads (the draft's too), the active one stronger.
    fn comment_look(&mut self, cx: &mut Context<Self>) {
        let Some(ed) = self.editor.clone() else { return };
        let mut shown: HashSet<Arc<str>> = self.comments.all.live().filter(|t| !t.resolved).map(|t| Arc::from(t.id.as_str())).collect();
        if let Some(c) = self.comments.compose.as_ref().filter(|c| c.new) { shown.insert(c.thread.as_str().into()); }
        let active = self.comments.open.then(|| self.comments.active.as_deref().map(Arc::from)).flatten();
        ed.update(cx, |e, cx| e.set_comment_look(CommentLook { shown, active }, cx));
    }

    /// After a save: each thread's anchor as the text now has it, written where it changed.
    pub(crate) fn comments_after_save(&mut self, cx: &mut Context<Self>) {
        let (Some(id), Some(ed)) = (self.comments.doc.clone(), self.editor.clone()) else { return };
        if self.current.as_deref() != Some(id.as_str()) { return }
        let all = self.comments.all.clone();
        let changes = ed.update(cx, |e, _| comments::reconcile(&mut e.core.doc, &all));
        if changes.is_empty() { return }
        self.write_comments(&changes, cx);
    }

    pub(crate) fn write_comments(&mut self, changes: &[Change], cx: &mut Context<Self>) -> bool {
        let Some(id) = self.comments.doc.clone() else { return false };
        match self.store.with(Some(&id), |s| s.write_comments(&id, changes)) {
            Ok(all) => {
                self.comments.all = all;
                self.comments.seen = self.comment_dir_sig(&id);
                self.comment_look(cx);
                cx.notify();
                true
            }
            Err(e) => { self.show_toast_with(crate::design::Toast::new(crate::ui::ToastKind::Error, tr("评论没有保存", "The comment wasn't saved")).description(e.to_string()), cx); false }
        }
    }

    /// Each second: comments written elsewhere (an agent's reply, another
    /// device) read in; this computer's runs looked after.
    fn comments_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.comments.doc.clone() else { return };
        if self.current.as_deref() != Some(id.as_str()) { return }
        let sig = self.comment_dir_sig(&id);
        if sig != self.comments.seen {
            self.comments.all = self.store.with(Some(&id), |s| Ok(s.comments(&id))).unwrap_or_default();
            self.comments.seen = sig;
            self.attach_comments(cx);
            cx.notify();
        }
        let me = fdl_core::store::meta_device_id();
        let local = agent_runs::local();
        let mut changes = vec![];
        let mut running = 0;
        let mine: Vec<Run> = self.comments.all.runs.iter().filter(|r| r.device == me && r.state == RunState::Running).cloned().collect();
        for r in &mine {
            if let Some(code) = agent_runs::ended(&r.id, r.pid) {
                // A task's ends on its own (`tasks.rs`); a comment's without `quiet comment reply` (that marks it done).
                if self.comments.all.thread(&r.thread).is_some_and(|t| t.task.is_some()) { let ch = self.task_run_ended(r, code); changes.extend(ch); continue }
                let (state, note) = if code == 0 { (RunState::NoReply, None) } else { (RunState::Failed, agent_runs::last_line(&r.id)) };
                changes.extend(comments::run_state(&r.id, state, note.as_deref()));
            } else if local.run_timeout.is_some_and(|t| comments::now().saturating_sub(r.started) > t) {
                if let Some(p) = r.pid { agent_runs::stop(p); }
                changes.extend(comments::run_state(&r.id, RunState::Stopped, Some("timeout")));
            } else { running += 1; }
        }
        if !changes.is_empty() { self.write_comments(&changes, cx); }
        // Queued ones start as places free up.
        let queued: Vec<String> = self.comments.all.runs.iter().filter(|r| r.device == me && r.state == RunState::Queued).map(|r| r.id.clone()).collect();
        for q in queued {
            if local.max_runs.is_some_and(|m| running >= m) { break }
            self.start_run(&q, window, cx);
            running += 1;
        }
        // The clock beside a working agent, and its 执行过程 as it grows.
        if self.comments.open && self.comments.all.runs.iter().any(|r| r.state.active()) { cx.notify(); }
        // The run views under given to-dos.
        if self.comments.all.tasks().next().is_some() { self.push_task_look(window, cx); }
    }

    /// 评论 on the selection: a thread made at once on the text, its first comment written in the panel.
    pub(crate) fn new_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ed) = self.editor.clone() else { return };
        if self.current.is_none() || self.preview.is_some() { return }
        if let Some(c) = self.comments.compose.take() && c.new { ed.update(cx, |e, _| e.core.drop_comment(&c.thread)); }
        let t = comments::new_id("t");
        if !ed.update(cx, |e, _| e.core.add_comment(&t)) {
            return self.show_toast_kind(crate::ui::ToastKind::Info, tr("这里不能评论", "Can't comment here"), cx);
        }
        if self.history.is_some() { self.close_history(cx); }
        self.comments.open = true;
        self.comments.active = Some(t.clone());
        self.comments.resolved_tab = false;
        self.compose(t, true, window, cx);
    }

    /// A field for the active thread's next comment (or a new thread's first), focused.
    fn compose(&mut self, thread: String, new: bool, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| {
            let mut f = TextField::new(if new { tr("添加评论，输入 @ 让 Agent 处理", "Add a comment; type @ to ask an agent") } else { tr("回复", "Reply") }, cx);
            f.wrap = true;
            f.shift_newline = true;
            f
        });
        window.focus(&field.focus_handle(cx), cx);
        let subs = vec![cx.subscribe_in(&field, window, |w, field, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Changed => w.mention_follow(field, cx),
            TextFieldEvent::Up | TextFieldEvent::Down if w.comments.mention.is_some() => {
                let n = w.mention_hits().len().max(1);
                if let Some(m) = &mut w.comments.mention { m.lit = if *ev == TextFieldEvent::Up { (m.lit + n - 1) % n } else { (m.lit + 1) % n }; }
                cx.notify();
            }
            TextFieldEvent::Submit | TextFieldEvent::Tab if w.comments.mention.is_some() => w.mention_pick(None, field, cx),
            TextFieldEvent::Submit => w.send_compose(window, cx),
            TextFieldEvent::Cancel => if w.comments.mention.take().is_some() { cx.notify() } else { w.cancel_compose(window, cx) },
            _ => {}
        })];
        self.comments.compose = Some(Compose { thread, new, field, _subs: subs });
        self.comments.mention = None;
        if self.comments.agents.is_empty() { self.comments.agents = agent_runs::available(); }
        self.comment_look(cx);
        cx.notify();
    }

    fn cancel_compose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.comments.compose.take() else { return };
        if c.new && let Some(ed) = self.editor.clone() {
            ed.update(cx, |e, cx| { e.core.drop_comment(&c.thread); cx.notify(); });
            self.comments.active = None;
        }
        self.comments.mention = None;
        self.comment_look(cx);
        if let Some(ed) = &self.editor { let f = ed.read(cx).focus.clone(); window.focus(&f, cx); }
        cx.notify();
    }

    /// The agents the picker offers for what follows the `@`.
    fn mention_hits(&self) -> Vec<Agent> {
        let Some(m) = &self.comments.mention else { return vec![] };
        let q = m.query.to_lowercase();
        self.comments.agents.iter().map(|(a, _)| a.clone()).filter(|a| a.name.to_lowercase().starts_with(&q) || a.id.starts_with(&q)).collect()
    }

    /// The picker opens after an `@` at a word's start and follows what is typed after it.
    fn mention_follow(&mut self, field: &Entity<TextField>, cx: &mut Context<Self>) {
        let (text, caret) = { let f = field.read(cx); (f.text.clone(), f.caret()) };
        let before = &text[..caret.min(text.len())];
        let m = before.rfind('@').and_then(|at| {
            let query = &before[at + 1..];
            let starts = at == 0 || before[..at].ends_with(char::is_whitespace);
            (starts && query.chars().count() <= 24 && !query.contains('\n')).then(|| Mention { at, query: query.to_string(), lit: 0 })
        });
        let lit = self.comments.mention.as_ref().map_or(0, |m| m.lit);
        self.comments.mention = m.map(|m| Mention { lit, ..m });
        if self.comments.mention.is_some() && self.mention_hits().is_empty() { self.comments.mention = None; }
        let n = self.mention_hits().len();
        if let Some(m) = &mut self.comments.mention { m.lit = m.lit.min(n.saturating_sub(1)); }
        cx.notify();
    }

    /// The picker's lit row (or `pick`) written over the `@` and its query: `@Claude Code `.
    fn mention_pick(&mut self, pick: Option<usize>, field: &Entity<TextField>, cx: &mut Context<Self>) {
        let hits = self.mention_hits();
        let Some(m) = self.comments.mention.take() else { return };
        let Some(a) = hits.get(pick.unwrap_or(m.lit)) else { return cx.notify() };
        field.update(cx, |f, cx| {
            let end = (m.at + 1 + m.query.len()).min(f.text.len());
            let text = format!("{}@{} {}", &f.text[..m.at], a.name, &f.text[end..]);
            let caret = m.at + a.name.len() + 2;
            f.set_text(&text, cx);
            f.select_range(caret..caret, cx);
        });
        cx.notify();
    }

    /// The agents a comment asks: each found here whose `@Name` it holds.
    fn asked(&self, body: &str) -> Vec<Agent> {
        self.comments.agents.iter().map(|(a, _)| a.clone()).filter(|a| body.contains(&format!("@{}", a.name))).collect()
    }

    fn send_compose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = &self.comments.compose else { return };
        let body = c.field.read(cx).text.trim().to_string();
        if body.is_empty() { return }
        let (thread, new) = (c.thread.clone(), c.new);
        let mut changes = vec![];
        let comment = if new {
            let Some(ed) = self.editor.clone() else { return };
            let Some(anchor) = comments::anchors(&ed.read(cx).core.doc).remove(&thread) else { return self.cancel_compose(window, cx) };
            let (c, ch) = comments::start(&thread, &anchor, &Author::Me, &body);
            changes.extend(ch);
            c
        } else {
            let (c, ch) = comments::reply(&thread, &Author::Me, &body, None);
            changes.extend(ch);
            // Answering a resolved thread opens it again.
            if self.comments.all.thread(&thread).is_some_and(|t| t.resolved) { changes.push(Change::new(Obj::Thread, &thread, "resolved", false)); }
            c
        };
        let me = fdl_core::store::meta_device_id();
        let mut runs = vec![];
        for a in self.asked(&body) {
            let (r, ch) = comments::ask(&thread, &comment, &a.id, &me);
            changes.extend(ch);
            runs.push((r, a));
        }
        if !self.write_comments(&changes, cx) { return }
        self.comments.compose = None;
        self.comments.mention = None;
        let mut local = agent_runs::local();
        for (r, a) in runs {
            if !local.told.contains(&a.id) { local.told.push(a.id.clone()); self.comments.notice = Some(a.id.clone()); }
            if !agent_runs::local().max_runs.is_some_and(|m| self.comments.all.runs.iter().filter(|x| x.device == me && x.state == RunState::Running).count() >= m) { self.start_run(&r, window, cx); }
        }
        agent_runs::save_local(&local);
        // A reply box stays under the thread just written in.
        self.compose(thread, false, window, cx);
    }

    /// Start queued run `id`: the document saved and kept as a version first
    /// (what the agent changes can be undone), then its process.
    pub(crate) fn start_run(&mut self, id: &str, _window: &mut Window, cx: &mut Context<Self>) {
        let (Some(doc), Some(run)) = (self.comments.doc.clone(), self.comments.all.run(id).cloned()) else { return };
        let Some(agent) = agent_of(&run.agent) else { return };
        let fail = |w: &mut Self, note: String, cx: &mut Context<Self>| { w.write_comments(&comments::run_state(&run.id, RunState::Failed, Some(&note)), cx); };
        let Some(cmd) = agent_runs::find(&agent) else { return fail(self, tr("这台电脑上找不到它", "Not found on this computer").to_string(), cx) };
        let Some(thread) = self.comments.all.thread(&run.thread).cloned() else { return };
        self.flush(cx);
        let label = crate::localized_format!("{} 开始前", "Before {}", agent.name);
        if self.store.save_version_now(&doc).is_ok() && let Some(v) = self.store.with(Some(&doc), |s| Ok(s.versions(&doc))).ok().and_then(|v| v.into_iter().max_by_key(|v| v.ms)) {
            let _ = self.store.set_version_label(&doc, &v.name, Some(&label));
        }
        let library = self.store.with(Some(&doc), |s| Ok(s.top_dir().to_path_buf())).unwrap_or_else(|_| fdl_core::vfs::temp_dir());
        let zh = !crate::settings::english();
        // A comment's run works in the library; a to-do's where its task says (`tasks.rs`).
        let (cwd, branch, prompt) = match thread.task.clone() {
            Some(task) => match self.task_start(&doc, &thread, &task, &run, &library, &agent.name, zh, cx) { Ok(p) => p, Err(e) => return fail(self, e, cx) },
            None => (library.clone(), None, comments::prompt(&doc, &thread, &self.comments.all, &agent.name, zh)),
        };
        let Some(argv) = agent.argv(&prompt, run.resume.as_deref(), &library.to_string_lossy(), &cwd.to_string_lossy()) else { return fail(self, tr("它不能接着上次的会话", "It can't go on with a session").to_string(), cx) };
        match agent_runs::start(&run.id, &cmd, &argv, &cwd) {
            Ok(pid) => {
                let mut ch = comments::run_state(&run.id, RunState::Running, None);
                ch.push(Change::new(Obj::Run, &run.id, "pid", pid));
                ch.push(Change::new(Obj::Run, &run.id, "cwd", cwd.to_string_lossy().to_string()));
                if let Some(b) = branch { ch.push(Change::new(Obj::Run, &run.id, "branch", b)); }
                self.write_comments(&ch, cx);
            }
            Err(e) => fail(self, e.to_string(), cx),
        }
    }

    pub(crate) fn stop_run(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(r) = self.comments.all.run(id).cloned() else { return };
        if let Some(p) = r.pid { agent_runs::stop(p); }
        self.write_comments(&comments::run_state(id, RunState::Stopped, None), cx);
    }

    /// 重试: the same agent asked again by the same comment.
    fn retry_run(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.comments.all.run(id).cloned() else { return };
        let (n, ch) = comments::ask(&r.thread, &r.comment, &r.agent, &fdl_core::store::meta_device_id());
        if self.write_comments(&ch, cx) { self.start_run(&n, window, cx); }
    }

    fn set_resolved(&mut self, thread: &str, on: bool, cx: &mut Context<Self>) {
        if !self.write_comments(&[Change::new(Obj::Thread, thread, "resolved", on)], cx) { return }
        if on {
            if self.comments.compose.as_ref().is_some_and(|c| c.thread == thread) { self.comments.compose = None; }
            self.undo_toast(tr("已解决", "Resolved"), vec![Change::new(Obj::Thread, thread, "resolved", false)], cx);
        }
    }

    /// 删除 a thread (`comment` None) or one comment: nothing is lost, 撤销 brings it back.
    fn delete_comment(&mut self, thread: &str, comment: Option<&str>, cx: &mut Context<Self>) {
        let (obj, id) = match comment { Some(c) => (Obj::Comment, c), None => (Obj::Thread, thread) };
        if !self.write_comments(&[Change::new(obj, id, "deleted", true)], cx) { return }
        if self.comments.compose.as_ref().is_some_and(|c| c.thread == thread) && comment.is_none() { self.comments.compose = None; }
        self.undo_toast(tr("已删除评论", "Comment deleted"), vec![Change::new(obj, id, "deleted", false)], cx);
    }

    fn undo_toast(&mut self, title: &str, undo: Vec<Change>, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        self.show_toast_with(crate::design::Toast::new(crate::ui::ToastKind::Success, title.to_string()).action(tr("撤销", "Undo"), move |_, cx| {
            let undo = undo.clone();
            let _ = me.update(cx, |w, cx| { w.write_comments(&undo, cx); w.attach_comments(cx); });
        }), cx);
    }

    /// A thread opened from its text, or its card clicked: lit, its text scrolled to.
    pub(crate) fn open_comment(&mut self, thread: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.history.is_some() { self.close_history(cx); }
        self.comments.open = true;
        if let Some(t) = self.comments.all.thread(thread) { self.comments.resolved_tab = t.resolved; }
        let changed = self.comments.active.as_deref() != Some(thread);
        self.comments.active = Some(thread.to_string());
        if changed && !self.comments.compose.as_ref().is_some_and(|c| c.new) {
            let resolved = self.comments.all.thread(thread).is_some_and(|t| t.resolved);
            if !resolved { self.compose(thread.to_string(), false, window, cx); } else { self.comments.compose = None; }
        }
        self.comment_look(cx);
        cx.notify();
    }

    fn reveal_comment(&mut self, thread: &str, cx: &mut Context<Self>) {
        let Some(ed) = self.editor.clone() else { return };
        ed.update(cx, |e, cx| {
            let mut at = None;
            e.core.doc.for_each_block(|b| if at.is_none() && b.text.runs.iter().any(|r| r.marks.comments.as_deref().is_some_and(|c| c.iter().any(|x| &**x == thread))) { at = Some(b.id) });
            // A cell's or a container's block: the top-level block holding it is what the page lists.
            let Some(id) = at else { return };
            let listed = e.core.units().iter().any(|u| u.id == id);
            let top = if listed { Some(id) } else { e.core.doc.blocks.iter().find(|b| holds_block(b, id)).map(|b| b.id) };
            if let Some(t) = top { e.scroll_to_block(t, cx); }
        });
    }

    /// The open document's unresolved threads.
    pub(crate) fn comments_open_count(&self) -> usize { if self.comments.doc == self.current { self.comments.all.open_count() } else { 0 } }

    pub(crate) fn toggle_comments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.comments.open { return self.close_comments(window, cx) }
        if self.history.is_some() { self.close_history(cx); }
        self.comments.open = true;
        self.comments.agents = agent_runs::available();
        self.comment_look(cx);
        cx.notify();
    }

    pub(crate) fn close_comments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.comments.compose.as_ref().is_some_and(|c| c.new) { self.cancel_compose(window, cx); }
        self.comments.compose = None;
        self.comments.mention = None;
        self.comments.open = false;
        self.comment_look(cx);
        cx.notify();
    }

    /// The open threads (or the resolved ones) in the order of their text; detached ones last.
    fn listed_threads(&self) -> Vec<Thread> {
        let mut v: Vec<Thread> = self.comments.all.live().filter(|t| t.resolved == self.comments.resolved_tab).cloned().collect();
        let pos = |t: &Thread| (t.anchor.detached, fdl_core::block_ref::parse(&t.anchor.block).map(|(p, _)| p).unwrap_or_default(), t.anchor.nth, t.anchor.start);
        v.sort_by_key(pos);
        v
    }

    pub(crate) fn render_comments(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.comments.open || self.current.is_none() { return None }
        let threads = self.listed_threads();
        let (open_n, done_n) = { let live: Vec<&Thread> = self.comments.all.live().collect(); (live.iter().filter(|t| !t.resolved).count(), live.iter().filter(|t| t.resolved).count()) };
        let tab = |id: &'static str, text: String, on: bool| Segment::new(id, text).selected(on);
        let header = div().flex_none().pt(px(14.)).pb(px(8.)).px(px(14.)).flex().flex_col().gap(px(10.))
            .child(div().flex().items_center().gap(px(8.))
                .child(div().flex_1().text_size(px(15.)).line_height(px(22.)).font_weight(FontWeight::SEMIBOLD).child(tr("评论", "Comments")))
                .child(Button::ghost("comments-close").sized(ButtonSize::Xs).icon("x").on_click(cx.listener(|w, _, window, cx| w.close_comments(window, cx)))))
            .child(Segmented::new()
                .child(tab("comments-open", crate::localized_format!("未解决 {}", "Open {}", open_n), !self.comments.resolved_tab).on_click(cx.listener(|w, _, _, cx| { w.comments.resolved_tab = false; cx.notify(); })))
                .child(tab("comments-done", crate::localized_format!("已解决 {}", "Resolved {}", done_n), self.comments.resolved_tab).on_click(cx.listener(|w, _, _, cx| { w.comments.resolved_tab = true; cx.notify(); }))));
        let mut cards: Vec<AnyElement> = vec![];
        // A new thread being written: first.
        if let Some(c) = self.comments.compose.as_ref().filter(|c| c.new) {
            let quote = self.editor.as_ref().and_then(|ed| comments::anchors(&ed.read(cx).core.doc).remove(&c.thread)).map(|a| a.text()).unwrap_or_default();
            cards.push(self.card_shell("comment-draft", true)
                .child(quote_line(&quote, false))
                .child(self.compose_box(c, window, cx))
                .into_any_element());
        }
        for (i, t) in threads.iter().enumerate() { cards.push(self.thread_card(i, t, window, cx)); }
        let empty = cards.is_empty().then(|| div().flex_1().flex().flex_col().items_center().justify_center().gap(px(6.)).px(px(28.)).pb(px(40.))
            .child(crate::ui::icon("comment", 28., Theme::text_placeholder()))
            .child(div().mt(px(4.)).text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(Theme::text()).child(if self.comments.resolved_tab { tr("没有已解决的评论", "Nothing resolved") } else { tr("还没有评论", "No comments yet") }))
            .child(div().text_size(px(12.)).line_height(px(18.)).text_color(Theme::text_caption()).text_center().child(tr("选中正文里的文字，点工具栏上的「评论」（⌘⌥M）。", "Select some text and click Comment in the toolbar (⌘⌥M).")
                // Ctrl+Alt+M on Windows and Linux, or the user's own key.
                .replace("⌘⌥M", crate::shortcuts::hint("editor::AddComment", "⌘⌥M")))));
        let notice = self.comments.notice.as_ref().and_then(|a| agent_of(a)).map(|a| div().flex_none().mx(px(12.)).mb(px(8.)).p(px(10.)).rounded(px(8.)).bg(color::muted()).flex().flex_col().gap(px(6.))
            .child(div().text_size(px(12.)).line_height(px(18.)).text_color(color::foreground()).child(crate::localized_format!(
                "{} 会在这台电脑上运行，用你的账户额度，权限和你相同。它对文档的改动都会留下版本，可以在版本历史里撤销。",
                "{} runs on this computer, on your account, with the same permissions as you. Every change it makes to a document is kept as a version you can undo in Version history.", a.name)))
            .child(div().flex().child(Button::outline("comments-notice-ok").sized(ButtonSize::Xs).label(tr("知道了", "Got it")).on_click(cx.listener(|w, _, _, cx| { w.comments.notice = None; cx.notify(); })))));
        let list = div().id("comments-list").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.comments.scroll).flex().flex_col().gap(px(8.)).px(px(10.)).pb(px(10.)).children(cards);
        Some(Popover::new("comments-drawer").absolute().top(px(HEADER_H + 8.)).right(px(8.)).bottom(px(8.)).w(px(PANEL_W))
            .flex().flex_col().overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .children(notice)
            .map(|d| match empty { Some(e) => d.child(e), None => d.child(list) })
            .into_any_element())
    }

    fn card_shell(&self, id: impl Into<ElementId>, active: bool) -> Stateful<Div> {
        div().id(id).flex_none().w_full().p(px(12.)).rounded(px(10.)).border_1()
            .border_color(if active { Theme::comment_mark_active() } else { Theme::line_divider() })
            .bg(color::background()).flex().flex_col().gap(px(10.))
    }

    fn compose_box(&self, c: &Compose, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let field = c.field.clone();
        let focused = true;
        let picker = self.comments.mention.as_ref().map(|m| {
            let hits = self.mention_hits();
            let mut pop = Popover::new("comment-mention").menu().w_full();
            for (i, a) in hits.iter().enumerate() {
                let f = field.clone();
                pop = pop.child(crate::design::MenuItem::new(("mention", i)).leading(avatar(&Author::Agent { agent: a.id.clone() }, 18.)).label(a.name.clone())
                    .when(!a.tested, |r| r.description(tr("实验性：还没在这里实测过", "Experimental: not yet tried here")))
                    .selected(i == m.lit)
                    .on_click(cx.listener(move |w, _, _, cx| w.mention_pick(Some(i), &f, cx))));
            }
            pop
        });
        let send_on = !c.field.read(cx).text.trim().is_empty();
        div().flex().flex_col().gap(px(6.))
            .child(crate::design::Textarea::new("comment-field").focused(focused).min_h(px(56.)).child(field))
            .children(picker)
            .child(div().flex().items_center().gap(px(6.))
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(11.)).text_color(Theme::text_caption()).child(tr("↩ 发送 · ⇧↩ 换行 · @ 让 Agent 处理", "↩ send · ⇧↩ new line · @ to ask an agent")))
                .when(c.new, |d| d.child(Button::ghost("comment-cancel").sized(ButtonSize::Xs).label(tr("取消", "Cancel")).on_click(cx.listener(|w, _, window, cx| w.cancel_compose(window, cx)))))
                .child(Button::primary("comment-send").sized(ButtonSize::Xs).label(tr("发送", "Send")).disabled(!send_on).on_click(cx.listener(|w, _, window, cx| w.send_compose(window, cx)))))
            .into_any_element()
    }

    fn thread_card(&self, i: usize, t: &Thread, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let active = self.comments.active.as_deref() == Some(t.id.as_str());
        let list = self.comments.all.of(&t.id);
        let runs = self.comments.all.runs_of(&t.id);
        let tid = t.id.clone();
        let group = format!("comment-card-{i}");
        let (t1, t2, t3) = (tid.clone(), tid.clone(), tid.clone());
        let actions = div().flex().items_center().gap(px(2.)).invisible().group_hover(group.clone(), |s| s.visible()).when(active, |d| d.visible())
            .child(if t.resolved {
                Button::ghost(("comment-reopen", i)).sized(ButtonSize::Xs).icon("restore").tip(tr("重新打开", "Reopen"), None).on_click(cx.listener(move |w, _, _, cx| w.set_resolved(&t1, false, cx)))
            } else {
                Button::ghost(("comment-resolve", i)).sized(ButtonSize::Xs).icon("check").tip(tr("解决", "Resolve"), None).on_click(cx.listener(move |w, _, _, cx| w.set_resolved(&t1, true, cx)))
            })
            .child(Button::ghost(("comment-delete", i)).sized(ButtonSize::Xs).icon("bin").tip(tr("删除", "Delete"), None).on_click(cx.listener(move |w, _, _, cx| w.delete_comment(&t2, None, cx))));
        let mut card = self.card_shell(("comment-card", i), active).group(group).cursor_pointer()
            .on_click(cx.listener(move |w, _, window, cx| { w.open_comment(&t3, window, cx); w.reveal_comment(&t3, cx); }))
            .child(div().flex().items_start().gap(px(6.)).child(div().flex_1().min_w_0().child(quote_line(&t.anchor.text(), t.anchor.detached))).child(actions));
        // Each comment, and after the one that asked, its runs.
        for (j, m) in list.iter().enumerate() {
            card = card.child(self.comment_row(i, j, t, m, cx));
            for r in runs.iter().filter(|r| r.comment == m.id) {
                // A run that answered shows as its answer (below), unless that was deleted.
                if r.state == RunState::Done { continue }
                card = card.child(self.run_row(r, window, cx));
            }
        }
        if let Some(c) = self.comments.compose.as_ref().filter(|c| !c.new && c.thread == t.id) {
            card = card.child(self.compose_box(c, window, cx));
        } else if !t.resolved && active {
            let tid = t.id.clone();
            card = card.child(div().id(("comment-reply", i)).px(px(10.)).py(px(6.)).rounded(px(6.)).border_1().border_color(Theme::line_divider()).text_size(px(13.)).text_color(Theme::text_placeholder()).child(tr("回复", "Reply"))
                .on_click(cx.listener(move |w, _, window, cx| { cx.stop_propagation(); w.compose(tid.clone(), false, window, cx); })));
        }
        card.into_any_element()
    }

    fn comment_row(&self, i: usize, j: usize, t: &Thread, m: &Comment, cx: &mut Context<Self>) -> AnyElement {
        let group = format!("comment-row-{i}-{j}");
        let (tid, cid) = (t.id.clone(), m.id.clone());
        let run = m.run.clone();
        let shown = run.as_ref().is_some_and(|r| self.comments.expanded.contains(r));
        let run_toggle = run.clone();
        div().group(group.clone()).flex().flex_col().gap(px(4.))
            .child(div().flex().items_center().gap(px(8.))
                .child(avatar(&m.author, 22.))
                .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(color::foreground()).child(name_of(&m.author)))
                .child(div().flex_1().text_size(px(12.)).text_color(Theme::text_caption()).child(when(m.at)))
                // 执行过程 of the run that wrote it: faint until the pointer is there.
                .when_some(run_toggle, |d, r| d.child(Button::ghost(("comment-process", i * 1000 + j)).sized(ButtonSize::Xs).icon("list").tip(tr("执行过程", "What it did"), None)
                    .when(!shown, |b| b.opacity(0.35))
                    .on_click(cx.listener(move |w, _, _, cx| { cx.stop_propagation(); if !w.comments.expanded.remove(&r) { w.comments.expanded.insert(r.clone()); } cx.notify(); }))))
                .child(div().invisible().group_hover(group, |s| s.visible()).child(Button::ghost(("comment-del", i * 1000 + j)).sized(ButtonSize::Xs).icon("bin").tip(tr("删除", "Delete"), None)
                    .on_click(cx.listener(move |w, _, _, cx| { cx.stop_propagation(); w.delete_comment(&tid, Some(&cid), cx); })))))
            .child(div().pl(px(30.)).child(markdown_body(&m.body, &format!("cm-{}", m.id), cx)))
            .when_some(run.filter(|_| shown), |d, r| d.child(div().pl(px(30.)).child(self.process(&r, cx))))
            .into_any_element()
    }

    /// A run still working (face, name, turning ring, time; 停止 on hover), or how it ended without answering.
    fn run_row(&self, r: &Run, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let _ = window;
        let a = Author::Agent { agent: r.agent.clone() };
        let shown = self.comments.expanded.contains(&r.id);
        let rid = r.id.clone();
        let group = format!("run-{}", r.id);
        let toggle = { let rid = rid.clone(); cx.listener(move |w: &mut Workspace, _: &ClickEvent, _, cx| { cx.stop_propagation(); if !w.comments.expanded.remove(&rid) { w.comments.expanded.insert(rid.clone()); } cx.notify(); }) };
        let status: AnyElement = match r.state {
            RunState::Running | RunState::Queued => div().flex().items_center().gap(px(6.))
                .child(crate::design::status::Spinner::new(14.).id(SharedString::from(format!("spin-{}", r.id))))
                .child(div().text_size(px(12.)).text_color(Theme::text_caption()).child(if r.state == RunState::Queued { tr("排队中", "Queued").to_string() } else { crate::localized_format!("处理中 · {}", "Working · {}", elapsed(r.started)) }))
                .into_any_element(),
            st => {
                let why = match st {
                    RunState::NoReply => tr("已结束，没有回复", "Ended without replying").to_string(),
                    RunState::Stopped if r.note.as_deref() == Some("timeout") => tr("已超时", "Timed out").to_string(),
                    RunState::Stopped => tr("已停止", "Stopped").to_string(),
                    _ => crate::localized_format!("出错：{}", "Failed: {}", r.note.clone().unwrap_or_default()),
                };
                div().text_size(px(12.)).text_color(Theme::text_caption()).child(why).into_any_element()
            }
        };
        let active = r.state.active();
        let (stop_id, retry_id) = (rid.clone(), rid.clone());
        div().group(group.clone()).flex().flex_col().gap(px(4.))
            .child(div().flex().items_center().gap(px(8.))
                .child(avatar(&a, 22.))
                .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(color::foreground()).child(name_of(&a)))
                .child(div().flex_1().min_w_0().child(status))
                .when(active, |d| d.child(div().invisible().group_hover(group.clone(), |s| s.visible()).child(Button::ghost(SharedString::from(format!("run-stop-{}", r.id))).sized(ButtonSize::Xs).label(tr("停止", "Stop"))
                    .on_click(cx.listener(move |w, _, _, cx| { cx.stop_propagation(); w.stop_run(&stop_id, cx); })))))
                .when(!active, |d| d.child(Button::ghost(SharedString::from(format!("run-retry-{}", r.id))).sized(ButtonSize::Xs).label(tr("重试", "Retry"))
                    .on_click(cx.listener(move |w, _, window, cx| { cx.stop_propagation(); w.retry_run(&retry_id, window, cx); }))))
                .child(Button::ghost(SharedString::from(format!("run-process-{}", r.id))).sized(ButtonSize::Xs).icon("list").tip(tr("执行过程", "What it did"), None).when(!shown, |b| b.opacity(0.35)).on_click(toggle)))
            .when(shown, |d| d.child(div().pl(px(30.)).child(self.process(&r.id, cx))))
            .into_any_element()
    }

    /// 执行过程: what the run said and each tool it used (opened one by one), from its log here.
    fn process(&self, run: &str, cx: &mut Context<Self>) -> AnyElement {
        let Some(r) = self.comments.all.run(run) else { return div().into_any_element() };
        let me = fdl_core::store::meta_device_id();
        if r.device != me {
            return div().text_size(px(12.)).text_color(Theme::text_caption()).child(tr("过程记录在运行它的那台电脑上", "Kept on the computer it ran on")).into_any_element();
        }
        let output = agent_of(&r.agent).map(|a| a.output).unwrap_or(comments::Output::Text);
        let steps = agent_runs::steps(run, output);
        let mut col = div().id(SharedString::from(format!("process-{run}"))).max_h(px(320.)).overflow_y_scroll().p(px(8.)).rounded(px(6.)).bg(color::muted()).flex().flex_col().gap(px(6.))
            .text_size(px(12.)).line_height(px(17.)).text_color(color::foreground());
        if steps.is_empty() { col = col.child(div().text_color(Theme::text_caption()).child(tr("还没有输出", "Nothing yet"))); }
        for (k, s) in steps.into_iter().enumerate() {
            col = col.child(match s {
                Step::Said(t) | Step::Line(t) => div().whitespace_normal().child(t).into_any_element(),
                Step::Tool { name, input, output, failed } => {
                    let key = (run.to_string(), k);
                    let open = self.comments.tools_open.contains(&key);
                    let mark = match (&output, failed) { (None, _) => "…", (Some(_), true) => "✕", _ => "✓" };
                    div().flex().flex_col().gap(px(2.))
                        .child(div().id(SharedString::from(format!("tool-{run}-{k}"))).flex().gap(px(6.)).cursor_pointer()
                            .child(div().flex_none().text_color(Theme::text_caption()).child(if open { "▾" } else { "▸" }))
                            .child(div().flex_none().font_weight(FontWeight::MEDIUM).child(name))
                            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().font_family(crate::theme::MONO_FONT).text_color(Theme::text_caption()).child(input.lines().next().unwrap_or("").to_string()))
                            .child(div().flex_none().text_color(if failed { Theme::danger() } else { Theme::text_caption() }).child(mark))
                            .on_click(cx.listener(move |w, _, _, cx| { cx.stop_propagation(); if !w.comments.tools_open.remove(&key) { w.comments.tools_open.insert(key.clone()); } cx.notify(); })))
                        .when(open, |d| d.child(div().pl(px(14.)).font_family(crate::theme::MONO_FONT).text_color(Theme::text_caption()).whitespace_normal()
                            .child(format!("{input}\n{}", output.unwrap_or_default().chars().take(2000).collect::<String>()))))
                        .into_any_element()
                }
                Step::Done { text: _, secs, cost, failed } => {
                    let mut parts = vec![if failed { tr("出错结束", "Ended with an error").to_string() } else { tr("完成", "Done").to_string() }];
                    if let Some(s) = secs { parts.push(crate::localized_format!("{} 秒", "{}s", format!("{s:.1}"))); }
                    if let Some(c) = cost { parts.push(format!("${c:.2}")); }
                    div().text_color(Theme::text_caption()).child(parts.join(" · ")).into_any_element()
                }
            });
        }
        col.into_any_element()
    }
}

fn holds_block(b: &fdl_core::model::Block, id: fdl_core::model::BlockId) -> bool {
    b.id == id || b.children.iter().any(|c| holds_block(c, id)) || matches!(&b.kind, BlockKind::Table(t) if t.rows.iter().flatten().any(|c| c.blocks.iter().any(|x| holds_block(x, id))))
}

/// 评论 in the document's menu, with how many are open.
pub(crate) fn menu_label(open: usize) -> String {
    if open == 0 { tr("评论", "Comments").to_string() } else { crate::localized_format!("评论 · {}", "Comments · {}", open) }
}

/// The text a thread is on, one line with the yellow bar before it; 原文已删除 when it is gone.
fn quote_line(q: &str, gone: bool) -> Div {
    div().flex().items_center().gap(px(6.))
        .child(div().flex_none().w(px(3.)).h(px(14.)).rounded(px(1.5)).bg(if gone { Theme::line_divider() } else { Theme::comment_mark_active() }))
        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.)).text_color(Theme::text_caption())
            .when(gone, |d| d.italic())
            .child(if gone { crate::localized_format!("原文已删除：{}", "Text deleted: {}", q) } else { q.to_string() }))
}

/// A comment's Markdown as the panel shows it: paragraphs, headings, lists,
/// quotes, code and dividers; bold, italic, strikethrough, code and links in
/// the text (a link opens in the browser); `@Agent` lit.
fn markdown_body(md: &str, key: &str, cx: &mut Context<Workspace>) -> AnyElement {
    let blocks = fdl_core::paste::markdown_to_blocks(md, fdl_core::paste::Off { file: true, ..Default::default() });
    let mut col = div().flex().flex_col().gap(px(4.)).text_size(px(13.)).line_height(px(20.)).text_color(color::foreground());
    let mut n = 0;
    for (b, k) in blocks.iter().zip(numbers(&blocks)) { col = col.child(block_el(b, k, key, &mut n, cx)); }
    col.into_any_element()
}

/// Each block's number in its run of numbered items (1, 2, 3 …; 0 for others).
fn numbers(v: &[fdl_core::model::Block]) -> Vec<usize> {
    let mut k = 0;
    v.iter().map(|b| if matches!(b.kind, BlockKind::Ordered { .. }) { k += 1; k } else { k = 0; 0 }).collect()
}

fn block_el(b: &fdl_core::model::Block, num: usize, key: &str, n: &mut usize, cx: &mut Context<Workspace>) -> AnyElement {
    *n += 1;
    let id = SharedString::from(format!("{key}-{n}"));
    let kids: Vec<AnyElement> = b.children.iter().zip(numbers(&b.children)).map(|(c, k)| block_el(c, k, key, n, cx)).collect();
    let body = |t: &RichText, cx: &mut Context<Workspace>| rich(t, id.clone(), cx);
    let el = match &b.kind {
        BlockKind::Heading { .. } => div().font_weight(FontWeight::SEMIBOLD).child(body(&b.text, cx)).into_any_element(),
        BlockKind::Bullet | BlockKind::Ordered { .. } | BlockKind::Todo { .. } => {
            let marker = match &b.kind { BlockKind::Bullet => "•".to_string(), BlockKind::Ordered { .. } => format!("{num}."), BlockKind::Todo { done, .. } => if *done { "☑".into() } else { "☐".into() }, _ => String::new() };
            div().flex().gap(px(6.)).child(div().flex_none().w(px(14.)).text_color(Theme::text_caption()).child(marker)).child(div().flex_1().min_w_0().child(body(&b.text, cx))).into_any_element()
        }
        // A quote's lines are its children: inside its bar.
        BlockKind::Quote | BlockKind::Callout { .. } => return div().pl(px(8.)).border_l_2().border_color(Theme::line_divider()).text_color(Theme::text_caption()).flex().flex_col().gap(px(2.))
            .when(!b.text.text.is_empty(), |d| d.child(body(&b.text, cx))).children(kids).into_any_element(),
        BlockKind::Code { .. } => div().px(px(8.)).py(px(6.)).rounded(px(6.)).bg(color::muted()).font_family(crate::theme::MONO_FONT).text_size(px(12.)).whitespace_normal().child(b.text.text.clone()).into_any_element(),
        BlockKind::Divider => div().h(px(1.)).my(px(4.)).bg(Theme::line_divider()).into_any_element(),
        BlockKind::Image { src, .. } => div().text_color(Theme::text_caption()).child(format!("[{}] {}", tr("图片", "Image"), src.rsplit(['/', '\\']).next().unwrap_or(src))).into_any_element(),
        BlockKind::Table(_) => div().text_color(Theme::text_caption()).whitespace_normal().child(fdl_core::block_ref::text_of(b)).into_any_element(),
        _ => body(&b.text, cx),
    };
    if kids.is_empty() { return el }
    div().flex().flex_col().gap(px(2.)).child(el).child(div().pl(px(16.)).flex().flex_col().gap(px(2.)).children(kids)).into_any_element()
}

/// A line of rich text: its marks as highlights, links clickable, `@Agent` lit.
fn rich(t: &RichText, id: SharedString, _cx: &mut Context<Workspace>) -> AnyElement {
    let text = t.plain_text();
    if text.len() != t.text.len() || text.is_empty() {
        return div().whitespace_normal().child(text).into_any_element();
    }
    let mut hl: Vec<(std::ops::Range<usize>, HighlightStyle)> = vec![];
    let mut links: Vec<(std::ops::Range<usize>, String)> = vec![];
    for (r, m) in t.spans() {
        let mut s = HighlightStyle::default();
        if m.bold { s.font_weight = Some(FontWeight::SEMIBOLD); }
        if m.italic { s.font_style = Some(FontStyle::Italic); }
        if m.strike { s.strikethrough = Some(StrikethroughStyle { thickness: px(1.), color: None }); }
        if m.code { s.background_color = Some(color::muted()); }
        if let Some(l) = &m.link { s.color = Some(crate::design::color::primary()); s.underline = Some(UnderlineStyle { thickness: px(1.), color: None, wavy: false }); links.push((r.clone(), l.clone())); }
        if s != HighlightStyle::default() { hl.push((r, s)); }
    }
    for a in comments::registry() {
        let tag = format!("@{}", a.name);
        for (i, _) in text.match_indices(&tag) { hl.push((i..i + tag.len(), HighlightStyle { color: Some(crate::design::color::primary()), font_weight: Some(FontWeight::MEDIUM), ..Default::default() })); }
    }
    hl.sort_by_key(|(r, _)| r.start);
    // Overlapping highlights (a mention in bold) keep the first.
    let mut last = 0;
    hl.retain(|(r, _)| { let keep = r.start >= last; if keep { last = r.end; } keep });
    let styled = StyledText::new(text).with_highlights(hl);
    if links.is_empty() { return div().whitespace_normal().child(styled).into_any_element(); }
    let ranges: Vec<std::ops::Range<usize>> = links.iter().map(|(r, _)| r.clone()).collect();
    let urls: Vec<String> = links.into_iter().map(|(_, u)| u).collect();
    div().whitespace_normal().child(InteractiveText::new(id, styled).on_click(ranges, move |i, _, cx| {
        let u = &urls[i];
        if u.starts_with("http://") || u.starts_with("https://") || u.starts_with("mailto:") { cx.open_url(u); }
    })).into_any_element()
}
