//! 待办指派 in the editor (docs/design/AGENT_TASKS.md): a to-do row's 指派
//! button and its popover; under a to-do given to an agent, its run drawn the
//! way a terminal agent shows itself, from what the workspace hands over
//! (`TaskLook`), as `comments.rs` does for comments. The to-do itself is left
//! as it is: the task is a comment mark on its text, kept beside the document.

use super::render::R;
use super::view::{Editor, EditorEvent, Menu};
use crate::agent_runs::{self, Step};
use crate::design::{Button, ButtonSize, Field, FieldSize, Label, MenuItem, MenuSeparator, Popover, Segment, Segmented, Spinner, Switch, color};
use crate::input::{TextField, TextFieldEvent};
use crate::model::*;
use crate::settings::tr;
use crate::ui::TipExt;
use fdl_core::store::comments::{Agent, RunState, Task};
use gpui::{prelude::FluentBuilder, *};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Steps a closed run view shows, the newest last.
const SHOWN: usize = 5;

/// A given to-do as the workspace sees it: its latest run.
#[derive(Clone, PartialEq)]
pub struct TaskView {
    pub agent: String,
    pub letter: String,
    pub color: String,
    /// The folder's name, and the worktree's branch after it.
    pub place: String,
    pub cwd: Option<String>,
    /// The folder it works in as it may write it (as given, and with links
    /// resolved: /var is /private/var on macOS), for showing paths relative to it.
    pub roots: Vec<String>,
    pub state: RunState,
    pub started: u64,
    pub ended: Option<u64>,
    pub steps: Vec<Step>,
    pub result: Option<String>,
    /// Why it failed or stopped.
    pub note: Option<String>,
    /// What the user said for this round (继续).
    pub ask: Option<String>,
    /// 继续 goes on with its session.
    pub can_follow: bool,
}

/// What the editor draws of the tasks, by thread (`Editor::tasks.look`).
#[derive(Clone, Default, PartialEq)]
pub struct TaskLook {
    pub views: HashMap<Arc<str>, TaskView>,
}

/// 指派's popover and the run views, between frames.
#[derive(Default)]
pub struct TaskUi {
    pub look: TaskLook,
    /// Run views open to their whole process.
    pub expanded: HashSet<Arc<str>>,
    pub form: Option<AssignForm>,
    /// 继续's box, under the task it goes on with.
    pub follow: Option<(Arc<str>, Entity<TextField>, Subscription)>,
}

/// 指派's choices while its popover is open.
pub struct AssignForm {
    pub agents: Vec<Agent>,
    pub agent: usize,
    /// None: the library.
    pub dir: Option<String>,
    pub recent: Vec<String>,
    pub worktree: bool,
    /// The folder picked is in a git repository: a worktree can be made.
    pub git: bool,
    pub note: Entity<TextField>,
    _sub: Subscription,
}

/// What a run view asks of the workspace.
#[derive(Clone, Debug)]
pub enum TaskAct {
    Stop,
    Retry,
    /// 继续 with what the user wrote.
    Follow(String),
    /// 取消指派: the view goes, its runs stay recorded.
    Unassign,
}

fn hex(s: &str) -> Hsla { crate::comments::hex(s) }

/// A run view's control by the harness's name for it: `task-stop:<the to-do's first word>`.
fn probe(kind: &str, b: &Block) -> Option<AnyElement> {
    if !cfg!(feature = "devtools") { return None }
    crate::devtools::anchor_probe(format!("{kind}:{}", b.text.visible().text.split_whitespace().next().unwrap_or("")))
}

fn last_name(p: &str) -> String {
    std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.to_string())
}

/// One line of a value, cut to `n` characters.
fn line(s: &str, n: usize) -> String {
    let first = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if first.chars().count() > n { format!("{}…", first.chars().take(n).collect::<String>()) } else { first.to_string() }
}

impl Editor {
    pub fn set_task_look(&mut self, look: TaskLook, cx: &mut Context<Self>) {
        // Redrawn when something changed, and each second while one works (its clock).
        if look == self.tasks.look && !look.views.values().any(|v| v.state.active()) { return }
        self.tasks.look = look;
        cx.notify();
    }

    /// A task done: its to-do ticked, as a click on the box does (one undo step).
    /// A task's to-do ticked for it: whether it is ticked now (not while the page is read-only).
    pub fn tick_todo(&mut self, block: BlockId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.core.block(block).map(|b| &b.kind) {
            Some(BlockKind::Todo { done: true }) => return true,
            Some(BlockKind::Todo { done: false }) if !self.read_only => {}
            _ => return false,
        }
        self.core.toggle_todo(block);
        self.changed_preserving_viewport(window, cx);
        true
    }

    /// The task drawn under `b`: the first thread on its text the workspace shows as a task.
    pub(super) fn task_of(&self, b: &Block) -> Option<Arc<str>> {
        if self.tasks.look.views.is_empty() || !b.text.has_comments() { return None }
        b.text.spans().find_map(|(_, m)| m.comments.as_deref().and_then(|ids| ids.iter().find(|i| self.tasks.look.views.contains_key(*i)).cloned()))
    }

    /// The to-dos with a task, and a key of what their views look like: a
    /// view that grows makes its row measured again (`sync_items`' nonces).
    pub(super) fn task_nonces(&self) -> Vec<(BlockId, u64)> {
        if self.tasks.look.views.is_empty() { return vec![] }
        let mut out = vec![];
        let mut stack: Vec<&[Block]> = vec![&self.core.doc.blocks];
        while let Some(bs) = stack.pop() {
            for b in bs {
                if matches!(b.kind, BlockKind::Todo { .. }) && let Some(t) = self.task_of(b) && let Some(v) = self.tasks.look.views.get(&t) {
                    let mut h = rustc_hash::FxHasher::default();
                    let shown: Vec<String> = v.steps.iter().rev().take(SHOWN).map(|s| format!("{s:?}").chars().take(200).collect()).collect();
                    std::hash::Hash::hash(&(v.state as u8, v.steps.len(), shown, &v.result, &v.note, &v.ask, self.tasks.expanded.contains(&t), self.tasks.follow.as_ref().map(|f| f.0 == t)), &mut h);
                    out.push((b.id, std::hash::Hasher::finish(&h) | 1));
                }
                if !b.children.is_empty() { stack.push(&b.children); }
            }
        }
        out
    }

    // ---- 指派

    /// 指派 on to-do `block`: the popover, hung below `pos` (window coordinates).
    pub(super) fn open_assign(&mut self, block: BlockId, pos: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only { return }
        let Some(b) = self.core.block(block) else { return };
        if !matches!(b.kind, BlockKind::Todo { .. }) || b.text.visible().text.trim().is_empty() { return }
        let local = agent_runs::local();
        let agents: Vec<Agent> = agent_runs::available().into_iter().map(|(a, _)| a).collect();
        let agent = local.last_agent.as_ref().and_then(|l| agents.iter().position(|a| &a.id == l)).unwrap_or(0);
        let recent: Vec<String> = local.recent_dirs.iter().filter(|d| std::path::Path::new(d).is_dir()).cloned().collect();
        let note = cx.new(|cx| {
            let mut f = TextField::new(tr("补充说明（可选）", "Anything to add (optional)"), cx);
            f.wrap = true;
            f.shift_newline = true;
            f
        });
        let sub = cx.subscribe_in(&note, window, |e, _, ev: &TextFieldEvent, window, cx| {
            if !matches!(e.menu, Some(Menu::Assign { .. })) { return }
            match ev {
                TextFieldEvent::Submit => e.submit_assign(window, cx),
                TextFieldEvent::Cancel => e.close_assign(window, cx),
                _ => cx.notify(),
            }
        });
        window.focus(&note.read(cx).focus_handle(cx), cx);
        self.tasks.form = Some(AssignForm { agents, agent, dir: None, recent, worktree: false, git: false, note, _sub: sub });
        self.toolbar_hidden = true;
        self.menu = Some(Menu::Assign { block, pos: self.rel(pos) });
        cx.notify();
    }

    pub(super) fn close_assign(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tasks.form = None;
        self.close_menu_focus(window, cx);
    }

    fn set_assign_dir(&mut self, dir: Option<String>, cx: &mut Context<Self>) {
        let Some(f) = self.tasks.form.as_mut() else { return };
        f.git = dir.as_ref().is_some_and(|d| agent_runs::is_git(std::path::Path::new(d)));
        if !f.git { f.worktree = false; }
        f.dir = dir;
        cx.notify();
    }

    /// 选择文件夹…: the system's panel; the folder picked becomes the task's.
    fn pick_assign_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = crate::devtools::take_pick();
        let prompt = picked.is_none().then(|| cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(tr("选择", "Choose").into()), extensions: None }));
        cx.spawn_in(window, async move |e, cx| {
            let paths = match prompt { Some(p) => p.await.ok().and_then(Result::ok).flatten(), None => picked };
            let Some(dir) = paths.and_then(|p| p.into_iter().next()) else { return };
            let _ = e.update(cx, |e, cx| e.set_assign_dir(Some(dir.to_string_lossy().to_string()), cx));
        }).detach();
    }

    fn submit_assign(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(Menu::Assign { block, .. }), Some(f)) = (self.menu.clone(), self.tasks.form.as_ref()) else { return };
        let Some(agent) = f.agents.get(f.agent) else { return };
        let task = Task { agent: agent.id.clone(), dir: f.dir.clone().unwrap_or_default(), worktree: f.worktree && f.git, note: f.note.read(cx).text.trim().to_string() };
        self.close_assign(window, cx);
        cx.emit(EditorEvent::AssignTodo(block, task));
    }

    pub(super) fn assign_menu(&self, pos: Point<Pixels>, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.tasks.form.as_ref()?;
        let mut panel = Popover::new("assign-menu").padded().w(px(340.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().font_weight(FontWeight::SEMIBOLD).child(tr("指派给 Agent", "Give to an agent")));
        if f.agents.is_empty() {
            panel = panel.child(Label::new(tr("这台电脑上没有找到 Agent。安装 Claude Code 或 Codex 后再试。", "No agent found on this computer. Install Claude Code or Codex, then try again.")).muted());
            return Some(super::overlays::at(pos, Anchor::TopLeft, panel));
        }
        // Who.
        let mut seg = Segmented::new();
        for (i, a) in f.agents.iter().enumerate() {
            seg = seg.child(Segment::new(SharedString::from(format!("assign-agent-{i}")), SharedString::from(a.name.clone())).selected(i == f.agent)
                .on_click(cx.listener(move |e, _: &ClickEvent, _, cx| { if let Some(f) = e.tasks.form.as_mut() { f.agent = i; } cx.notify(); })));
        }
        panel = panel.child(seg);
        // Where.
        let mut rows = div().flex().flex_col().mx(px(-8.))
            .child(MenuItem::new("assign-dir-lib").icon("folder").label(tr("笔记库", "This library")).checked(f.dir.is_none())
                .on_click(cx.listener(|e, _: &ClickEvent, _, cx| e.set_assign_dir(None, cx))));
        let mut shown: Vec<String> = f.recent.clone();
        if let Some(d) = &f.dir && !shown.contains(d) { shown.insert(0, d.clone()); }
        for (i, d) in shown.into_iter().enumerate() {
            let on = f.dir.as_deref() == Some(d.as_str());
            let dd = d.clone();
            rows = rows.child(MenuItem::new(SharedString::from(format!("assign-dir-{i}"))).icon("folder").label(last_name(&d)).description(d.clone()).checked(on)
                .on_click(cx.listener(move |e, _: &ClickEvent, _, cx| e.set_assign_dir(Some(dd.clone()), cx))));
        }
        rows = rows.child(MenuSeparator::new()).child(MenuItem::new("assign-dir-pick").icon("folder-open").label(tr("选择文件夹…", "Choose Folder…")).checked(false)
            .on_click(cx.listener(|e, _: &ClickEvent, window, cx| e.pick_assign_dir(window, cx))));
        panel = panel.child(div().flex().flex_col().gap(px(4.)).child(Label::new(tr("在哪里运行", "Where it runs")).muted()).child(rows));
        // A worktree of its own, offered in a repository.
        if f.git {
            let on = f.worktree;
            panel = panel.child(div().id("assign-worktree").flex().items_center().justify_between().gap(px(12.)).cursor_default()
                .child(div().flex_1().min_w_0().flex().flex_col().child(tr("独立 worktree", "Separate worktree"))
                    // Label's caption, wrapping (a Label stays on one line).
                    .child(div().text_size(px(crate::design::geo().text)).line_height(px(crate::design::geo().text * 1.5)).text_color(color::muted_foreground())
                        .child(tr("在新分支上改，不动你手上的代码", "Works on a new branch, leaving your checkout alone"))))
                .child(div().flex_none().child(Switch::new(on))).relative().children(crate::devtools::anchor_probe("assign-worktree"))
                .on_click(cx.listener(|e, _: &ClickEvent, _, cx| { if let Some(f) = e.tasks.form.as_mut() { f.worktree = !f.worktree; } cx.notify(); })));
        }
        let focused = f.note.read(cx).is_focused(window);
        panel = panel
            .child(Field::new("assign-note").sized(FieldSize::Sm).focused(focused).h_auto().min_h(px(32.)).child(f.note.clone()))
            .child(div().flex().justify_end().gap(px(8.))
                .child(Button::ghost("assign-cancel").sized(ButtonSize::Sm).label(tr("取消", "Cancel")).on_click(cx.listener(|e, _: &ClickEvent, window, cx| e.close_assign(window, cx))))
                .child(Button::primary("assign-start").sized(ButtonSize::Sm).label(tr("开始", "Start")).relative().children(crate::devtools::anchor_probe("task-start")).on_click(cx.listener(|e, _: &ClickEvent, window, cx| e.submit_assign(window, cx)))));
        Some(super::overlays::at(pos, Anchor::TopLeft, panel))
    }

    // ---- the run view's controls

    fn task_act(&mut self, thread: &Arc<str>, act: TaskAct, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::TaskAct(thread.to_string(), act));
    }

    /// 继续's box, or 回答's when the agent asked (`answer`).
    fn open_follow(&mut self, thread: Arc<str>, answer: bool, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| {
            let hint = if answer { tr("回答…（回车发送）", "Your answer… (Return sends)") } else { tr("接着说…（回车发送）", "Go on… (Return sends)") };
            let mut f = TextField::new(hint, cx);
            f.wrap = true;
            f.shift_newline = true;
            f
        });
        let t = thread.clone();
        let sub = cx.subscribe_in(&field, window, move |e, field, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Submit => {
                let said = field.read(cx).text.trim().to_string();
                if said.is_empty() { return }
                e.tasks.follow = None;
                window.focus(&e.focus, cx);
                e.task_act(&t, TaskAct::Follow(said), cx);
            }
            TextFieldEvent::Cancel => { e.tasks.follow = None; window.focus(&e.focus, cx); cx.notify(); }
            _ => cx.notify(),
        });
        window.focus(&field.read(cx).focus_handle(cx), cx);
        self.tasks.follow = Some((thread, field, sub));
        cx.notify();
    }
}

/// A step as the terminal agents print it: what it did, and under it, what came back.
/// A line of the summary as plain text: Markdown's emphasis and code marks
/// dropped, a list item's dash a bullet, a heading's hashes gone.
fn plain(l: &str) -> String {
    let lead = l.len() - l.trim_start().len();
    let (pad, rest) = l.split_at(lead);
    let rest = rest.trim_start_matches('#').trim_start_matches(' ');
    let rest = match rest.strip_prefix("- ").or_else(|| rest.strip_prefix("* ")).or_else(|| rest.strip_prefix("+ ")) { Some(r) => format!("• {r}"), None => rest.to_string() };
    format!("{pad}{}", rest.replace("**", "").replace("__", "").replace('`', ""))
}

/// `s` with paths under one of `roots` written relative to it, as Claude Code
/// shows them; a root counts only where a path starts (not inside a longer
/// one), followed by either separator, its letters' case ignored when `fold`
/// (Windows: `c:\Users` is `C:\Users`).
fn relative(s: &str, roots: &[String], fold: bool) -> String {
    let mut out = s.to_string();
    for r in roots {
        let base = r.trim_end_matches(['/', '\\']);
        if base.is_empty() { continue }
        for sep in ['/', '\\'] { out = strip_root(&out, &format!("{base}{sep}"), fold); }
    }
    out
}

fn strip_root(s: &str, root: &str, fold: bool) -> String {
    // ASCII case folding keeps every byte where it was: offsets in `hay` are offsets in `s`.
    let (hay, needle) = if fold { (s.to_ascii_lowercase(), root.to_ascii_lowercase()) } else { (s.to_string(), root.to_string()) };
    let (mut res, mut last, mut from) = (String::with_capacity(s.len()), 0, 0);
    while let Some(i) = hay[from..].find(&needle).map(|i| from + i) {
        if s[..i].chars().next_back().is_none_or(|c| c.is_whitespace() || "\"'(=:".contains(c)) {
            res.push_str(&s[last..i]);
            last = i + needle.len();
            from = last;
        } else { from = i + s[i..].chars().next().map_or(1, char::len_utf8); }
    }
    res.push_str(&s[last..]);
    res
}

fn step_lines(s: &Step, roots: &[String]) -> Vec<(&'static str, String, Option<Hsla>)> {
    match s {
        Step::Said(t) => vec![("⏺", line(t, 200), None)],
        Step::Tool { name, input, output, failed } => {
            let input = relative(input, roots, cfg!(windows));
            let head = if input.trim().is_empty() { name.clone() } else { format!("{name}({})", line(&input, 120)) };
            let mut v = vec![("⏺", head, Some(color::foreground()))];
            match output {
                Some(o) if !o.trim().is_empty() => v.push(("⎿", line(o, 160), Some(if *failed { color::destructive() } else { color::muted_foreground() }))),
                Some(_) if *failed => v.push(("⎿", tr("失败", "Failed").to_string(), Some(color::destructive()))),
                _ => {}
            }
            v
        }
        Step::Done { failed: true, text, .. } => vec![("⏺", line(text, 200), Some(color::destructive()))],
        Step::Done { .. } => vec![],
        Step::Line(l) => vec![("", line(l, 200), Some(color::muted_foreground()))],
    }
}

fn clock(v: &TaskView) -> String {
    let end = if v.state.active() { fdl_core::store::comments::now() } else { v.ended.unwrap_or(v.started) };
    let d = end.saturating_sub(v.started);
    if d >= 3600 { format!("{}:{:02}:{:02}", d / 3600, d / 60 % 60, d % 60) } else { format!("{}:{:02}", d / 60, d % 60) }
}

impl R<'_> {
    /// A to-do's row with its 指派 button at the right end, shown while the row is hovered.
    pub(super) fn todo_row(&self, b: &Block, row: Stateful<Div>, lh: f32, cx: &mut Context<Editor>) -> Stateful<Div> {
        if self.ghost || self.ed.read_only || self.ed.task_of(b).is_some() || b.text.is_empty() { return row }
        let id = b.id;
        let g = SharedString::from(format!("todo-row-{}", id.0));
        row.group(g.clone()).relative().child(
            div().id(("todo-assign", id.0)).absolute().right(px(2.)).top(px(((lh - 22.) / 2.).max(0.))).size(px(22.))
                .flex().items_center().justify_center().rounded(px(6.)).cursor_default()
                .opacity(0.).group_hover(g, |s| s.opacity(1.))
                .hover(|s| s.bg(color::muted()))
                .child(crate::design::icon("ft-person", 14., color::muted_foreground()))
                .children(probe("task-assign", b))
                .tip(tr("指派给 Agent", "Give to an agent"), None)
                .on_mouse_down(MouseButton::Left, cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    e.open_assign(id, ev.position + point(px(-300.), px(14.)), window, cx);
                })),
        )
    }

    /// The run view under a to-do given to an agent: who, where and how long
    /// on one line, then its last steps (all of them when opened), its summary
    /// when it is done, and 继续's box.
    pub(super) fn task_panel(&self, b: &Block, indent: f32, cx: &mut Context<Editor>) -> Option<AnyElement> {
        if self.ghost { return None }
        let t = self.ed.task_of(b)?;
        let v = self.ed.tasks.look.views.get(&t)?.clone();
        let open = self.ed.tasks.expanded.contains(&t);
        let id = b.id;
        let mono = crate::theme::MONO_FONT;
        let muted = color::muted_foreground();
        let face = div().flex_none().size(px(16.)).rounded_full().bg(hex(&v.color)).flex().items_center().justify_center()
            .text_size(px(9.)).font_weight(FontWeight::SEMIBOLD).text_color(gpui::white()).child(v.letter.clone());
        let status: AnyElement = match v.state {
            RunState::Queued => div().text_color(muted).child(tr("排队中", "Queued")).into_any_element(),
            RunState::Running => div().flex().items_center().gap(px(6.)).child(Spinner::new(12.).id(SharedString::from(format!("task-spin-{}", id.0)))).child(div().text_color(muted).child(clock(&v))).into_any_element(),
            RunState::Done => {
                let cost = v.steps.iter().rev().find_map(|s| match s { Step::Done { cost: Some(c), .. } if *c > 0. => Some(if *c < 0.01 { " · <$0.01".to_string() } else { format!(" · ${c:.2}") }), _ => None }).unwrap_or_default();
                div().text_color(muted).child(format!("{}{cost}", crate::localized_format!("完成 · {}", "Done · {}", clock(&v)))).into_any_element()
            }
            RunState::NoReply => div().text_color(muted).child(crate::localized_format!("已结束 · {}", "Ended · {}", clock(&v))).into_any_element(),
            RunState::Stopped => div().text_color(muted).child(tr("已停止", "Stopped")).into_any_element(),
            RunState::Failed => div().text_color(color::destructive()).child(tr("出错", "Failed")).into_any_element(),
            RunState::Asking => div().text_color(color::warning_foreground()).child(tr("等你回答", "Waiting for you")).into_any_element(),
        };
        let asking = v.state == RunState::Asking && v.can_follow;
        let tt = t.clone();
        let act = move |a: TaskAct| { let t = tt.clone(); move |e: &mut Editor, _: &ClickEvent, _: &mut Window, cx: &mut Context<Editor>| { cx.stop_propagation(); e.task_act(&t, a.clone(), cx); } };
        let mut actions = div().flex().items_center().gap(px(2.));
        if v.state.active() {
            actions = actions.child(Button::ghost(SharedString::from(format!("task-stop-{}", id.0))).sized(ButtonSize::Xs).label(tr("停止", "Stop")).relative().children(probe("task-stop", b)).on_click(cx.listener(act(TaskAct::Stop))));
        } else {
            // Its question answered in its session, or 继续 with something new.
            if v.can_follow {
                let t2 = t.clone();
                let button = if asking { Button::outline(SharedString::from(format!("task-follow-{}", id.0))).label(tr("回答", "Answer")) }
                    else { Button::ghost(SharedString::from(format!("task-follow-{}", id.0))).label(tr("继续", "Continue")) };
                actions = actions.child(button.sized(ButtonSize::Xs).relative().children(probe("task-follow", b))
                    .on_click(cx.listener(move |e, _: &ClickEvent, window, cx| { cx.stop_propagation(); e.open_follow(t2.clone(), asking, window, cx); })));
            }
            if v.state != RunState::Done && !asking {
                actions = actions.child(Button::ghost(SharedString::from(format!("task-retry-{}", id.0))).sized(ButtonSize::Xs).label(tr("重试", "Retry")).relative().children(probe("task-retry", b)).on_click(cx.listener(act(TaskAct::Retry))));
            }
            actions = actions.child(Button::ghost(SharedString::from(format!("task-unassign-{}", id.0))).sized(ButtonSize::Xs).icon("x").relative().children(probe("task-unassign", b))
                .tip(tr("取消指派", "Unassign"), None).on_click(cx.listener(act(TaskAct::Unassign))));
        }
        let head = div().flex().items_center().gap(px(8.)).font_family(crate::theme::ui_family()).text_size(px(12.))
            .child(face)
            .child(div().font_weight(FontWeight::MEDIUM).text_color(color::foreground()).child(v.agent.clone()))
            .child(div().min_w_0().truncate().text_color(muted).child(v.place.clone()))
            .child(status)
            .child(div().flex_1())
            .child(actions);
        // The steps, newest last: the last few, or all when opened.
        let mut body = div().flex().flex_col().gap(px(2.)).font_family(mono).text_size(px(12.)).line_height(px(18.));
        if let Some(a) = &v.ask { body = body.child(div().flex().gap(px(6.)).child(div().flex_none().text_color(muted).child("›")).child(div().min_w_0().text_color(color::foreground()).child(line(a, 200)))); }
        let roots = &v.roots;
        let entries: Vec<&Step> = v.steps.iter().filter(|s| !step_lines(s, roots).is_empty()).collect();
        let skip = if open { 0 } else { entries.len().saturating_sub(SHOWN) };
        if skip > 0 { body = body.child(div().text_color(muted).child(crate::localized_format!("… 前面还有 {} 步", "… {} earlier steps", skip))); }
        for s in &entries[skip..] {
            for (mark, text, c) in step_lines(s, roots) {
                let indent = if mark == "⎿" { 14. } else { 0. };
                body = body.child(div().flex().gap(px(6.)).pl(px(indent))
                    .child(div().flex_none().w(px(10.)).text_color(if mark == "⏺" { c.unwrap_or(color::foreground()) } else { muted }).child(mark))
                    .child(div().min_w_0().when(!open, |d| d.truncate()).text_color(c.unwrap_or(color::foreground())).child(text)));
            }
        }
        if v.state == RunState::Running && entries.is_empty() { body = body.child(div().text_color(muted).child(tr("✻ 正在启动…", "✻ Starting…"))); }
        else if v.state == RunState::Running { body = body.child(div().text_color(muted).child(tr("✻ 正在处理…", "✻ Working…"))); }
        // How it ended: its summary, or its question in full.
        if let Some(r) = v.result.as_ref().filter(|_| matches!(v.state, RunState::Done | RunState::Asking)) {
            let lines: Vec<&str> = r.lines().collect();
            let cut = !open && v.state == RunState::Done && lines.len() > 4;
            let text = if cut { format!("{}\n…", lines[..4].join("\n")) } else { r.clone() };
            body = body.child(div().mt(px(6.)).pt(px(6.)).border_t_1().border_color(color::border()).font_family(crate::theme::ui_family()).text_size(px(13.)).line_height(px(20.))
                .text_color(color::foreground()).whitespace_normal().children(text.lines().map(|l| div().min_h(px(20.)).child(plain(l))).collect::<Vec<_>>()));
        }
        let last_line = entries.last().and_then(|s| match s { Step::Line(l) => Some(l.trim()), _ => None });
        if let Some(n) = v.note.as_ref().filter(|n| matches!(v.state, RunState::Failed | RunState::Stopped | RunState::NoReply) && last_line != Some(n.trim())) {
            body = body.child(div().mt(px(4.)).text_color(color::destructive()).child(line(n, 300)));
        }
        let follow = self.ed.tasks.follow.as_ref().filter(|f| f.0 == t).map(|(_, field, _)| {
            div().mt(px(6.)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(Field::new(SharedString::from(format!("task-follow-field-{}", id.0))).sized(FieldSize::Sm).focused(true).h_auto().min_h(px(32.)).child(field.clone()))
        });
        let t3 = t.clone();
        Some(div().id(("task-view", id.0)).mt(px(4.)).mb(px(4.)).ml(px(indent)).p(px(10.)).flex().flex_col().gap(px(6.))
            .rounded(px(crate::design::R)).bg(color::muted_half()).cursor_default()
            // A press here is the view's: the caret stays where it was.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |e, _: &ClickEvent, _, cx| { if !e.tasks.expanded.remove(&t3) { e.tasks.expanded.insert(t3.clone()); } cx.notify(); }))
            .child(head)
            .child(body)
            .children(follow)
            .into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{plain, relative};

    #[test]
    fn a_run_view_writes_paths_in_its_folder_relative_and_its_summary_plain() {
        let roots = vec!["/private/var/w".to_string(), "/var/w".to_string()];
        assert_eq!(relative("/private/var/w/a.txt", &roots, false), "a.txt");
        assert_eq!(relative("cat /var/w/b.rs /var/wx/c \"/var/w/d e\"", &roots, false), "cat b.rs /var/wx/c \"d e\"");
        assert_eq!(relative("/other/var/w/a", &roots, false), "/other/var/w/a");
        // Windows: either separator, the drive's letter in either case.
        let win = vec!["C:\\Users\\me\\repo".to_string(), "C:/Users/me/repo".to_string()];
        assert_eq!(relative("c:\\users\\me\\repo\\src\\main.rs", &win, true), "src\\main.rs");
        assert_eq!(relative("type \"C:/Users/me/repo/a b.txt\"", &win, true), "type \"a b.txt\"");
        assert_eq!(relative("rg todo --glob=C:\\Users\\me\\repo\\src\\*.rs", &win, true), "rg todo --glob=src\\*.rs");
        assert_eq!(relative("C:\\Users\\me\\repo\\a.rs", &win, false), "a.rs");
        assert_eq!(relative("c:\\users\\me\\repo\\a.rs", &win, false), "c:\\users\\me\\repo\\a.rs", "case kept apart where it matters");
        assert_eq!(relative("C:\\Users\\me\\repo2\\x", &win, true), "C:\\Users\\me\\repo2\\x");
        assert_eq!(plain("- **改了** `src/a.rs`"), "• 改了 src/a.rs");
        assert_eq!(plain("  * 子项"), "  • 子项");
        assert_eq!(plain("## 结果"), "结果");
    }
}
