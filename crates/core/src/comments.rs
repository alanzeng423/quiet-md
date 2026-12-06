//! 评论 (docs/design/COMMENTS.md): threads on a document's text, kept beside
//! it, never in it: `.quiet/comments/<document id>/<device id>.json`, each
//! device writing only its own file, as `meta/` does. A file holds three kinds
//! of objects by id: threads (`t-…`), comments (`c-…`) and the agents' runs
//! (`r-…`); every field is `[value, stamp]` and reading takes, per object and
//! field, the latest stamp across the devices' files (ties: the larger device
//! id). Comments are only ever added; what changes (a thread's anchor and
//! state, a comment deleted, a run's state) is a field written again, so two
//! devices replying at once both keep their reply. A Markdown file has its
//! comments the same way: by its id, the file itself untouched. Older builds
//! do not read the folder, so `FORMAT` is unchanged.
//!
//! In memory a thread's anchor is a mark on the text it covers
//! (`Marks::comments`), carried by every edit like bold is; on disk it is
//! `Anchor`, where the text was and what it said, found again on opening
//! (`attach`) and written again from the marks after an edit (`anchors`).

use super::*;
use crate::block_ref;
use crate::model::{Block, BlockKind, Document, RichText};
use serde_json::Value;
use std::sync::Arc;

/// The folder in `.quiet/` holding the comments, a folder per document.
pub const COMMENTS: &str = "comments";

type Fields = BTreeMap<String, (Value, u64)>;

#[derive(Serialize, Deserialize, Default)]
struct DeviceFile {
    v: u32,
    #[serde(default)]
    threads: BTreeMap<String, Fields>,
    #[serde(default)]
    comments: BTreeMap<String, Fields>,
    #[serde(default)]
    runs: BTreeMap<String, Fields>,
}

/// Which kind of object a change is to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Obj { Thread, Comment, Run }

/// One field of one object set to `value`.
#[derive(Clone, Debug)]
pub struct Change { pub obj: Obj, pub id: String, pub field: &'static str, pub value: Value }

impl Change {
    pub fn new(obj: Obj, id: &str, field: &'static str, value: impl Serialize) -> Change { Change { obj, id: id.to_string(), field, value: serde_json::to_value(value).unwrap_or(Value::Null) } }
}

/// Where a thread is in the document's text, as written beside it: the
/// block holding its start by its self-checking ref (`#3.1~k7f2`, the
/// table for a cell) and which of that block's texts (`nth`: 0 the block's
/// own, else its cells' in order), the start in characters, the text it
/// covers (one part per block it runs through) and a little of what is
/// before and after, for finding it again once the block changed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Anchor {
    #[serde(default)]
    pub block: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub nth: usize,
    #[serde(default)]
    pub start: usize,
    #[serde(default)]
    pub quote: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prefix: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub suffix: String,
    /// The text is gone (`attach` found it nowhere): the thread stays, shown
    /// with 原文已删除 and its last quote.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub detached: bool,
}

fn is_zero(n: &usize) -> bool { *n == 0 }

impl Anchor {
    /// The text it covers, as one line.
    pub fn text(&self) -> String { self.quote.join(" ") }
}

/// Who wrote a comment: the user (`me`), an agent of the registry (by its
/// id) or a name given on the command line (`quiet comment reply --as`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Author {
    Me,
    Agent { agent: String },
    Named { name: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Thread {
    pub id: String,
    pub anchor: Anchor,
    pub resolved: bool,
    pub deleted: bool,
    /// Seconds.
    pub created: u64,
    /// 待办指派 (docs/design/AGENT_TASKS.md): this thread is a to-do given to
    /// an agent, shown under the to-do rather than in the comment panel.
    pub task: Option<Task>,
    /// The run whose success ticked the to-do, so it is ticked once: unticked
    /// by the user, it stays so.
    pub checked: Option<String>,
}

/// A to-do given to an agent: who, where, and what the user added.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub agent: String,
    /// The folder it works in, absolute; empty: the library (the top folder's).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub dir: String,
    /// In a git worktree of its own, on a new branch (`dir` a repository).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub worktree: bool,
    /// What the user added to the to-do's text when giving it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Comment {
    pub id: String,
    pub thread: String,
    pub author: Author,
    /// Markdown.
    pub body: String,
    /// Seconds.
    pub at: u64,
    pub deleted: bool,
    /// The run that wrote it (an agent's reply).
    pub run: Option<String>,
    /// When it was written, in the stamps' clock: orders comments of the same second.
    pub stamp: u64,
}

/// Where an agent's run is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// Waiting for a place (`max_runs`).
    Queued,
    Running,
    /// It replied (`quiet comment reply`).
    Done,
    /// It ended without replying.
    NoReply,
    /// It could not start, or ended with an error.
    Failed,
    /// Stopped by the user, or past `run_timeout`.
    Stopped,
    /// A task's run ended on a question for the user (`QUESTION:`, its
    /// `result`): the answer goes on in its session (继续).
    Asking,
}

impl RunState {
    pub fn active(self) -> bool { matches!(self, RunState::Queued | RunState::Running) }
}

/// An agent asked in a comment (@Claude Code): one run per mention, started
/// by the app on the device it names, its record of what it did kept there
/// (`quiet-md/agent-runs/`), its result a reply.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub id: String,
    pub agent: String,
    pub thread: String,
    /// The comment that asked.
    pub comment: String,
    pub device: String,
    /// Seconds.
    pub started: u64,
    pub state: RunState,
    pub ended: Option<u64>,
    /// Why it failed or was stopped, its last words.
    pub note: Option<String>,
    pub pid: Option<u32>,
    /// The folder it ran in (a task's worktree when it has one).
    pub cwd: Option<String>,
    /// A task's worktree branch.
    pub branch: Option<String>,
    /// The agent's own session, read from its output: what 继续 resumes.
    pub session: Option<String>,
    /// The session this run resumes (继续), and what the user said then.
    pub resume: Option<String>,
    pub ask: Option<String>,
    /// A task's last words when it succeeded: its summary.
    pub result: Option<String>,
    /// When it was asked, in the stamps' clock: orders runs of the same second.
    pub stamp: u64,
}

/// A document's comments, every device's merged.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Comments {
    /// In the order made.
    pub threads: Vec<Thread>,
    /// In the order written.
    pub comments: Vec<Comment>,
    pub runs: Vec<Run>,
}

impl Comments {
    pub fn thread(&self, id: &str) -> Option<&Thread> { self.threads.iter().find(|t| t.id == id) }
    pub fn run(&self, id: &str) -> Option<&Run> { self.runs.iter().find(|r| r.id == id) }
    /// A thread's comments not deleted, oldest first.
    pub fn of(&self, thread: &str) -> Vec<&Comment> { self.comments.iter().filter(|c| c.thread == thread && !c.deleted).collect() }
    /// A thread's runs, oldest first.
    pub fn runs_of(&self, thread: &str) -> Vec<&Run> { self.runs.iter().filter(|r| r.thread == thread).collect() }
    /// The comment threads shown: not deleted, with a comment (tasks are not listed).
    pub fn live(&self) -> impl Iterator<Item = &Thread> { self.threads.iter().filter(|t| !t.deleted && t.task.is_none() && self.comments.iter().any(|c| c.thread == t.id && !c.deleted)) }
    /// The to-dos given to agents, not taken back.
    pub fn tasks(&self) -> impl Iterator<Item = &Thread> { self.threads.iter().filter(|t| !t.deleted && t.task.is_some()) }
    /// A thread's latest run.
    pub fn last_run(&self, thread: &str) -> Option<&Run> { self.runs.iter().rfind(|r| r.thread == thread) }
    pub fn open_count(&self) -> usize { self.live().filter(|t| !t.resolved).count() }
}

fn merged_into(all: &mut BTreeMap<String, BTreeMap<String, (Value, u64, String)>>, from: BTreeMap<String, Fields>, dev: &str) {
    for (id, fields) in from {
        let o = all.entry(id).or_default();
        for (f, (v, s)) in fields {
            match o.get(&f) {
                Some((_, s0, d0)) if (*s0, d0.as_str()) >= (s, dev) => {}
                _ => { o.insert(f, (v, s, dev.to_string())); }
            }
        }
    }
}

fn devices_in(dir: &Path) -> Vec<(String, DeviceFile)> {
    let Ok(rd) = crate::vfs::read_dir(dir) else { return vec![] };
    let mut out = vec![];
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        // `<device>.json`, or a sync's copy of it (`<device> 2.json`).
        let Some(stem) = name.strip_suffix(".json") else { continue };
        let dev = stem.split(' ').next().unwrap_or(stem).to_string();
        if let Some(f) = reread::<DeviceFile>(&e.path()) { out.push((dev, f)); }
    }
    out
}

type Objects = BTreeMap<String, BTreeMap<String, (Value, u64, String)>>;

/// Every device's files in `dir`, merged by kind: objects by id, each field
/// the latest; and the latest stamp seen.
fn merge(dir: &Path) -> ([Objects; 3], u64) {
    let mut kinds: [Objects; 3] = Default::default();
    let mut seen = 0;
    for (dev, f) in devices_in(dir) {
        for m in [&f.threads, &f.comments, &f.runs] { for o in m.values() { for (_, s) in o.values() { seen = seen.max(*s) } } }
        let DeviceFile { threads, comments, runs, .. } = f;
        merged_into(&mut kinds[0], threads, &dev);
        merged_into(&mut kinds[1], comments, &dev);
        merged_into(&mut kinds[2], runs, &dev);
    }
    (kinds, seen)
}

fn get<T: serde::de::DeserializeOwned>(o: &BTreeMap<String, (Value, u64, String)>, f: &str) -> Option<T> { o.get(f).and_then(|(v, _, _)| serde_json::from_value(v.clone()).ok()) }

/// A document's comments, from the folder `dir` (`.quiet/comments/<id>/`).
pub fn read(dir: &Path) -> Comments {
    let ([threads, comments, runs], _) = merge(dir);
    let mut out = Comments::default();
    for (id, o) in threads {
        out.threads.push(Thread { anchor: get(&o, "anchor").unwrap_or_default(), resolved: get(&o, "resolved").unwrap_or(false), deleted: get(&o, "deleted").unwrap_or(false), created: get(&o, "created").unwrap_or(0), task: get(&o, "task"), checked: get(&o, "checked"), id });
    }
    for (id, o) in comments {
        let Some(thread) = get::<String>(&o, "thread") else { continue };
        let stamp = o.get("thread").map(|(_, s, _)| *s).unwrap_or(0);
        out.comments.push(Comment { thread, author: get(&o, "author").unwrap_or(Author::Me), body: get(&o, "body").unwrap_or_default(), at: get(&o, "at").unwrap_or(0), deleted: get(&o, "deleted").unwrap_or(false), run: get(&o, "run"), stamp, id });
    }
    for (id, o) in runs {
        let (Some(agent), Some(thread)) = (get::<String>(&o, "agent"), get::<String>(&o, "thread")) else { continue };
        let stamp = o.get("agent").map(|(_, s, _)| *s).unwrap_or(0);
        out.runs.push(Run { agent, thread, comment: get(&o, "comment").unwrap_or_default(), device: get(&o, "device").unwrap_or_default(), started: get(&o, "started").unwrap_or(0), state: get(&o, "state").unwrap_or(RunState::Failed), ended: get(&o, "ended"), note: get(&o, "note"), pid: get(&o, "pid"),
            cwd: get(&o, "cwd"), branch: get(&o, "branch"), session: get(&o, "session"), resume: get(&o, "resume"), ask: get(&o, "ask"), result: get(&o, "result"), stamp, id });
    }
    out.threads.sort_by(|a, b| (a.created, &a.id).cmp(&(b.created, &b.id)));
    out.comments.sort_by(|a, b| (a.at, a.stamp, &a.id).cmp(&(b.at, b.stamp, &b.id)));
    out.runs.sort_by(|a, b| (a.started, a.stamp, &a.id).cmp(&(b.started, b.stamp, &b.id)));
    out
}

static CLOCK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Write `changes` into device `me`'s file in `dir`, each stamped later than
/// every stamp there is (a hybrid logical clock, as `meta`'s); returns the
/// comments as they are then. The caller holds the library's write lock.
pub fn write(dir: &Path, me: &str, changes: &[Change]) -> Result<Comments> {
    if changes.is_empty() { return Ok(read(dir)) }
    let (_, seen) = merge(dir);
    let path = dir.join(format!("{me}.json"));
    let mut f: DeviceFile = reread(&path).unwrap_or_default();
    f.v = 1;
    for c in changes {
        let last = CLOCK.load(std::sync::atomic::Ordering::Relaxed);
        let s = crate::time::now_ms().max(last.max(seen) + 1);
        CLOCK.store(s, std::sync::atomic::Ordering::Relaxed);
        let m = match c.obj { Obj::Thread => &mut f.threads, Obj::Comment => &mut f.comments, Obj::Run => &mut f.runs };
        m.entry(c.id.clone()).or_default().insert(c.field.to_string(), (c.value.clone(), s));
    }
    crate::vfs::create_dir_all(dir)?;
    write_atomic(&path, &serde_json::to_vec_pretty(&f)?)?;
    Ok(read(dir))
}

/// A new id: `prefix` and ten base-32 characters.
pub fn new_id(prefix: &str) -> String {
    const A: &[u8] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let b = uuid::Uuid::new_v4().into_bytes();
    format!("{prefix}-{}", b.iter().take(10).map(|x| A[(*x & 31) as usize] as char).collect::<String>())
}

/// Seconds now.
pub fn now() -> u64 { crate::time::now_ms() / 1000 }

/// Thread `t` (a `new_id("t")`, its marks perhaps on the text already) on
/// `anchor`, opened with `body` by `author`: the first comment's id and the
/// changes that write them.
pub fn start(t: &str, anchor: &Anchor, author: &Author, body: &str) -> (String, Vec<Change>) {
    let (c, mut ch) = reply(t, author, body, None);
    ch.splice(0..0, [Change::new(Obj::Thread, t, "anchor", anchor), Change::new(Obj::Thread, t, "created", now())]);
    (c, ch)
}

/// A comment in `thread`: its id and the changes that write it.
pub fn reply(thread: &str, author: &Author, body: &str, run: Option<&str>) -> (String, Vec<Change>) {
    let c = new_id("c");
    let mut ch = vec![Change::new(Obj::Comment, &c, "thread", thread), Change::new(Obj::Comment, &c, "author", author), Change::new(Obj::Comment, &c, "body", body), Change::new(Obj::Comment, &c, "at", now())];
    if let Some(r) = run { ch.push(Change::new(Obj::Comment, &c, "run", r)); }
    (c, ch)
}

/// A run of `agent` asked by `comment`, waiting to start on device `device`.
pub fn ask(thread: &str, comment: &str, agent: &str, device: &str) -> (String, Vec<Change>) {
    let r = new_id("r");
    (r.clone(), vec![Change::new(Obj::Run, &r, "agent", agent), Change::new(Obj::Run, &r, "thread", thread), Change::new(Obj::Run, &r, "comment", comment), Change::new(Obj::Run, &r, "device", device), Change::new(Obj::Run, &r, "started", now()), Change::new(Obj::Run, &r, "state", RunState::Queued)])
}

/// Run `run` at `state`, ended now when that is not an active one.
pub fn run_state(run: &str, state: RunState, note: Option<&str>) -> Vec<Change> {
    let mut ch = vec![Change::new(Obj::Run, run, "state", state)];
    if !state.active() { ch.push(Change::new(Obj::Run, run, "ended", now())); }
    if let Some(n) = note { ch.push(Change::new(Obj::Run, run, "note", n)); }
    ch
}

/// To-do thread `t` (its marks on the to-do's text already) given as `task`.
pub fn assign(t: &str, anchor: &Anchor, task: &Task) -> Vec<Change> {
    vec![Change::new(Obj::Thread, t, "anchor", anchor), Change::new(Obj::Thread, t, "created", now()), Change::new(Obj::Thread, t, "task", task)]
}

/// A task's run, waiting to start on device `device`; with `resume`, going
/// on with that session (继续) and what the user said.
pub fn ask_task(thread: &str, agent: &str, device: &str, resume: Option<(&str, &str)>) -> (String, Vec<Change>) {
    let (r, mut ch) = ask(thread, "", agent, device);
    if let Some((session, said)) = resume { ch.push(Change::new(Obj::Run, &r, "resume", session)); ch.push(Change::new(Obj::Run, &r, "ask", said)); }
    (r, ch)
}

// ------------------------------------------------------------------ anchors

/// The texts a thread can be on, in document order: each text block's own
/// (not code, which takes no marks) and a table's cells', with the ref of
/// the block that names it and which of that block's texts it is.
fn spots(doc: &Document) -> Vec<(String, usize)> {
    let mut out = vec![];
    for it in block_ref::items(doc) {
        let pin = block_ref::pin(&it);
        let mut nth = 0;
        let mut each = |b: &Block| { if holds(b) { out.push((pin.clone(), nth)); } nth += 1; };
        match &it.block.kind {
            BlockKind::Table(t) => { each(it.block); for c in t.rows.iter().flatten().filter(|c| !c.is_covered()) { cell_blocks(&c.blocks, &mut each); } }
            _ => each(it.block),
        }
    }
    out
}

fn cell_blocks(bs: &[Block], f: &mut impl FnMut(&Block)) { for b in bs { f(b); cell_blocks(&b.children, f); } }
fn cell_blocks_mut(bs: &mut [Block], f: &mut impl FnMut(&mut Block)) { for b in bs { f(b); cell_blocks_mut(&mut b.children, f); } }

fn holds(b: &Block) -> bool { b.kind.has_text() && !matches!(b.kind, BlockKind::Code { .. }) }

/// Each text `spots` lists, in the same order, given to change.
fn each_spot_mut(doc: &mut Document, mut f: impl FnMut(usize, &mut RichText)) {
    fn walk(bs: &mut [Block], k: &mut usize, f: &mut dyn FnMut(usize, &mut RichText)) {
        for b in bs {
            let mut one = |b: &mut Block| { if holds(b) { f(*k, &mut b.text); *k += 1; } };
            if let BlockKind::Table(_) = &b.kind {
                one(b);
                if let BlockKind::Table(t) = &mut b.kind { for c in t.rows.iter_mut().flatten().filter(|c| !c.is_covered()) { cell_blocks_mut(&mut c.blocks, &mut one); } }
            } else { one(b); }
            walk(&mut b.children, k, f);
        }
    }
    walk(&mut doc.blocks, &mut 0, &mut f);
}

fn each_spot(doc: &Document) -> Vec<&RichText> {
    fn cells<'a>(bs: &'a [Block], out: &mut Vec<&'a RichText>) { for b in bs { if holds(b) { out.push(&b.text) } cells(&b.children, out) } }
    fn walk<'a>(bs: &'a [Block], out: &mut Vec<&'a RichText>) {
        for b in bs {
            if holds(b) { out.push(&b.text); }
            if let BlockKind::Table(t) = &b.kind { for c in t.rows.iter().flatten().filter(|c| !c.is_covered()) { cells(&c.blocks, out) } }
            walk(&b.children, out);
        }
    }
    let mut out = vec![];
    walk(&doc.blocks, &mut out);
    out
}

const AROUND: usize = 24;

fn chars(s: &str) -> usize { s.chars().count() }
fn byte_at(s: &str, ch: usize) -> usize { s.char_indices().nth(ch).map(|(i, _)| i).unwrap_or(s.len()) }

/// Every thread's anchor as the marks in `doc` say, by thread id.
pub fn anchors(doc: &Document) -> BTreeMap<String, Anchor> {
    let names = spots(doc);
    let texts = each_spot(doc);
    // Each thread's parts: (spot, byte range), in order.
    let mut parts: BTreeMap<String, Vec<(usize, std::ops::Range<usize>)>> = BTreeMap::new();
    for (k, t) in texts.iter().enumerate() {
        for (r, m) in t.spans() {
            for id in m.comments.as_deref().unwrap_or_default() {
                let v = parts.entry(id.to_string()).or_default();
                match v.last_mut() { Some((k0, r0)) if *k0 == k && r0.end == r.start => r0.end = r.end, _ => v.push((k, r.clone())) }
            }
        }
    }
    let mut out = BTreeMap::new();
    for (id, ps) in parts {
        let (k0, r0) = ps[0].clone();
        let (kl, rl) = ps[ps.len() - 1].clone();
        let (first, last) = (&texts[k0].text, &texts[kl].text);
        let before = &first[..r0.start];
        let after = &last[rl.end..];
        out.insert(id, Anchor {
            block: names[k0].0.clone(), nth: names[k0].1, start: chars(before),
            quote: ps.iter().map(|(k, r)| texts[*k].text[r.clone()].to_string()).collect(),
            prefix: before.chars().rev().take(AROUND).collect::<Vec<_>>().into_iter().rev().collect(),
            suffix: after.chars().take(AROUND).collect(),
            detached: false,
        });
    }
    out
}

/// Where `a` is in `doc` now: (spot, byte range) per part; None when its
/// text is nowhere. First the block its ref names (the occurrence nearest its
/// start), else the one place in the document with the most of its text
/// around it, else the first.
fn find(doc: &Document, a: &Anchor) -> Option<Vec<(usize, std::ops::Range<usize>)>> {
    let q0 = a.quote.first().filter(|q| !q.is_empty())?;
    let names = spots(doc);
    let texts = each_spot(doc);
    let occurrences = |t: &str| t.match_indices(q0.as_str()).map(|(i, _)| i).collect::<Vec<_>>();
    let mut at: Option<(usize, usize)> = None;
    if let Some(id) = block_ref::locate(doc, &a.block) {
        // The ref's block, found again: its spot of the same `nth`.
        let pin = block_ref::items(doc).iter().find(|it| it.block.id == id).map(block_ref::pin);
        if let Some(k) = names.iter().position(|(p, n)| Some(p) == pin.as_ref() && *n == a.nth) {
            let t = &texts[k].text;
            let want = byte_at(t, a.start);
            at = occurrences(t).into_iter().min_by_key(|i| i.abs_diff(want)).map(|i| (k, i));
        }
    }
    if at.is_none() {
        let score = |t: &str, i: usize| {
            let before: Vec<char> = t[..i].chars().rev().collect();
            let after: Vec<char> = t[i + q0.len()..].chars().collect();
            let p = a.prefix.chars().rev().zip(&before).take_while(|(x, y)| x == *y).count();
            let s = a.suffix.chars().zip(&after).take_while(|(x, y)| x == *y).count();
            p + s
        };
        let mut best: Option<(usize, usize, usize)> = None;
        for (k, t) in texts.iter().enumerate() {
            for i in occurrences(&t.text) {
                let s = score(&t.text, i);
                if best.is_none_or(|(_, _, b)| s > b) { best = Some((k, i, s)); }
            }
        }
        at = best.map(|(k, i, _)| (k, i));
    }
    let (k, i) = at?;
    let mut out = vec![(k, i..i + q0.len())];
    // The rest of a thread that ran through several blocks: each next part
    // at the start of a following text (within a few), else the thread
    // keeps its first part.
    let mut from = k + 1;
    for q in a.quote.iter().skip(1) {
        let Some(j) = (from..texts.len().min(from + 8)).find(|j| texts[*j].text.starts_with(q.as_str()) && !q.is_empty()) else { break };
        out.push((j, 0..q.len()));
        from = j + 1;
    }
    Some(out)
}

/// Put thread `id`'s anchor `a` back on `doc`'s text as marks; false when
/// its text is nowhere (the thread is then detached).
pub fn attach(doc: &mut Document, id: &str, a: &Anchor) -> bool {
    let Some(parts) = find(doc, a) else { return false };
    let id: Arc<str> = id.into();
    each_spot_mut(doc, |k, t| for (pk, r) in &parts { if *pk == k { t.update_marks(r.clone(), |m| m.add_comment(&id)); } });
    true
}

/// Whether thread `id` is on `doc`'s text.
pub fn on(doc: &Document, id: &str) -> bool {
    each_spot(doc).iter().any(|t| t.runs.iter().any(|r| r.marks.comments.as_deref().is_some_and(|c| c.iter().any(|x| &**x == id))))
}

/// Every comment mark taken off `doc` (a document read for the command line).
pub fn strip(doc: &mut Document) {
    doc.for_each_block_mut(|b| if b.text.has_comments() { b.text = b.text.visible().into_owned(); });
}

/// After an edit (or opening, or reading the file again): each live
/// thread's anchor as `doc` has it. A thread whose marks went (an undo to
/// before it, the file changed elsewhere) is attached again from what was
/// written; one whose text is gone is detached, its quote kept. Returns the
/// changes to write.
pub fn reconcile(doc: &mut Document, c: &Comments) -> Vec<Change> {
    let mut now = anchors(doc);
    let mut out = vec![];
    for t in c.threads.iter().filter(|t| !t.deleted) {
        match now.remove(&t.id) {
            Some(a) => if a != t.anchor { out.push(Change::new(Obj::Thread, &t.id, "anchor", &a)); },
            None => {
                if !t.anchor.detached && !attach(doc, &t.id, &t.anchor) {
                    out.push(Change::new(Obj::Thread, &t.id, "anchor", Anchor { detached: true, ..t.anchor.clone() }));
                } else if let Some(a) = anchors(doc).remove(&t.id) && a != t.anchor {
                    out.push(Change::new(Obj::Thread, &t.id, "anchor", &a));
                }
            }
        }
    }
    out
}

// ------------------------------------------------------------------ agents

/// What an agent's output is, for showing what it did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Output {
    /// Claude Code's `--output-format stream-json`.
    ClaudeStream,
    /// Codex's `exec --json` events.
    CodexJson,
    /// Pi's `--mode json` events.
    PiJson,
    /// Lines of text.
    Text,
}

/// An agent comments can ask: its name and face, and how the app starts it.
/// The built-in ones (`builtin`) and, later, the user's own (the same
/// record in `quiet-md/agents.json`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Agent {
    pub id: String,
    pub name: String,
    /// The command looked for on the PATH; empty: not known yet, never found.
    #[serde(default)]
    pub command: String,
    /// Its arguments: `{prompt}` replaced by the task, `{library}` by the
    /// library's folder and `{cwd}` by the folder it runs in.
    #[serde(default)]
    pub args: Vec<String>,
    /// Its arguments to go on with one of its sessions (继续), `{session}`
    /// replaced too; empty: it cannot.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resume_args: Vec<String>,
    #[serde(default = "text")]
    pub output: Output,
    /// The avatar: a letter on a colour (`#rrggbb`), or an image file.
    #[serde(default)]
    pub letter: String,
    #[serde(default)]
    pub color: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Started and read by the app as tested (`false`: its flags are as its
    /// documentation gives them, not yet tried here).
    #[serde(default)]
    pub tested: bool,
}

fn text() -> Output { Output::Text }

impl Agent {
    /// The arguments of a run: `args`, or `resume_args` going on with
    /// `session`, the placeholders filled. `{prompt}` only as a whole
    /// argument, so nothing in the prompt is taken for a placeholder. None: it
    /// cannot go on with a session.
    pub fn argv(&self, prompt: &str, session: Option<&str>, library: &str, cwd: &str) -> Option<Vec<String>> {
        let src = match session { Some(_) if self.resume_args.is_empty() => return None, Some(_) => &self.resume_args, None => &self.args };
        Some(src.iter().map(|x| if x == "{prompt}" { prompt.to_string() } else { x.replace("{session}", session.unwrap_or("")).replace("{library}", library).replace("{cwd}", cwd) }).collect())
    }
}

fn agent(id: &str, name: &str, command: &str, args: &[&str], resume_args: &[&str], output: Output, letter: &str, color: &str, tested: bool) -> Agent {
    let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect();
    Agent { id: id.into(), name: name.into(), command: command.into(), args: v(args), resume_args: v(resume_args), output, letter: letter.into(), color: color.into(), image: None, tested }
}

/// The agents Quiet knows. Each is asked with the permissions the user has
/// (D1): what it changes is kept as versions and can be undone.
pub fn builtin() -> Vec<Agent> {
    vec![
        // `--add-dir`: working in a project's folder, it still reaches the library.
        agent("claude", "Claude Code", "claude", &["-p", "{prompt}", "--output-format", "stream-json", "--verbose", "--permission-mode", "bypassPermissions", "--add-dir", "{library}"],
            &["-p", "{prompt}", "--resume", "{session}", "--output-format", "stream-json", "--verbose", "--permission-mode", "bypassPermissions", "--add-dir", "{library}"], Output::ClaudeStream, "C", "#d97757", true),
        // Without a sandbox (the bypass) it writes anywhere, the library too.
        agent("codex", "Codex", "codex", &["exec", "--json", "--skip-git-repo-check", "--dangerously-bypass-approvals-and-sandbox", "{prompt}"],
            &["exec", "resume", "--json", "--skip-git-repo-check", "--dangerously-bypass-approvals-and-sandbox", "{session}", "{prompt}"], Output::CodexJson, "X", "#10a37f", false),
        agent("pi", "Pi", "pi", &["--mode", "json", "-p", "{prompt}"], &[], Output::PiJson, "π", "#6b5bd2", false),
        agent("deepseek", "DeepSeek Harness", "", &[], &[], Output::Text, "D", "#4d6bfe", false),
    ]
}

/// The built-in agents and the user's own (`agents.json` in this
/// computer's application data: a list of `Agent`; one with a built-in id
/// replaces it).
pub fn registry() -> Vec<Agent> {
    let mut all = builtin();
    let own: Vec<Agent> = reread(&local_base(Path::new("")).join("agents.json")).unwrap_or_default();
    for a in own { match all.iter_mut().find(|b| b.id == a.id) { Some(b) => *b = a, None => all.push(a) } }
    all
}

pub fn agent_named(id: &str) -> Option<Agent> { registry().into_iter().find(|a| a.id == id) }

/// At most `n` characters of `s`. A prompt goes to its agent as one argument,
/// and Windows takes 32 767 characters for a whole command line.
fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n).collect::<String>()) }
}

/// How to tell agent `id` what to do: the document, the text commented, the
/// thread so far, and that its answer goes back through
/// `quiet comment reply` once, as Markdown, without its working.
pub fn prompt(doc_path: &str, thread: &Thread, c: &Comments, agent_name: &str, zh: bool) -> String {
    let mut said: Vec<String> = c.of(&thread.id).iter().map(|m| {
        let who = match &m.author { Author::Me => if zh { "用户".to_string() } else { "User".to_string() }, Author::Agent { agent } => agent_named(agent).map(|a| a.name).unwrap_or(agent.clone()), Author::Named { name } => name.clone() };
        format!("[{who}] {}", clip(&m.body, 4000))
    }).collect();
    // A long thread: its latest messages (`quiet comment read` has it all).
    while said.len() > 1 && said.iter().map(|m| m.chars().count()).sum::<usize>() > 12000 { said.remove(0); }
    let anchor = if thread.anchor.detached { String::new() } else { format!("{}{}", doc_path, thread.anchor.block) };
    let quote = clip(&thread.anchor.text(), 2000);
    if zh {
        format!("你是 {agent_name}，在 Quiet 笔记应用里被用户在一条评论中 @ 了。\n\n文档：{doc_path}\n位置：{anchor}\n被评论的原文：「{quote}」\n\n评论线程（从早到晚）：\n{}\n\n请完成用户在评论里的要求。用 `quiet` 命令读写笔记库（`quiet read {doc_path}`，`quiet read {anchor} --section`，`quiet help`）。你有和用户相同的权限；对文档的修改都会留下版本，可以撤销。\n\n完成后，用且只用一次这条命令把结果发回这条评论：\n  quiet comment reply {} --text '你的回复'\n（长回复用 `--text -` 从标准输入读。）回复写结论，可以用 Markdown，不要描述你的过程和工具调用；不要用别的方式回复。", said.join("\n"), thread.id)
    } else {
        format!("You are {agent_name}. The user mentioned you in a comment in the Quiet notes app.\n\nDocument: {doc_path}\nAt: {anchor}\nThe text commented on: \"{quote}\"\n\nThe thread, oldest first:\n{}\n\nDo what the user asks in the comment. Read and write the library with the `quiet` command (`quiet read {doc_path}`, `quiet read {anchor} --section`, `quiet help`). You have the user's permissions; every change to a document is kept as a version and can be undone.\n\nWhen you are done, send your answer to this thread once, with exactly this command:\n  quiet comment reply {} --text 'your reply'\n(`--text -` reads a long reply from standard input.) Reply with the result, in Markdown if useful; do not describe your steps or tool calls, and do not answer any other way.", said.join("\n"), thread.id)
    }
}

/// Where a task's run works, for its prompt.
pub struct Place<'a> {
    /// The folder it runs in.
    pub cwd: &'a str,
    /// It is the library's own folder.
    pub library: bool,
    /// A worktree's branch, and the repository it was made from.
    pub worktree: Option<(&'a str, &'a str)>,
}

/// How to tell an agent to do a to-do (docs/design/AGENT_TASKS.md): the
/// to-do's text, what is under it (`detail`, Markdown), the user's note, the
/// document and where in it, and the folder it works in. Its last words are
/// its summary; it leaves the to-do's box to Quiet.
pub fn task_prompt(doc_path: &str, thread: &Thread, todo: &str, detail: &str, place: &Place, agent_name: &str, zh: bool) -> String {
    let at = format!("{}{}", doc_path, thread.anchor.block);
    let note = clip(thread.task.as_ref().map(|t| t.note.trim()).unwrap_or(""), 4000);
    let todo = clip(todo, 2000);
    // What is under it, as much as a command line holds; `quiet read` has the rest.
    let detail = clip(detail.trim(), 6000);
    if zh {
        let mut s = format!("你是 {agent_name}。用户在 Quiet 笔记应用里把一条待办指派给了你。\n\n待办：{todo}\n");
        if !detail.is_empty() { s += &format!("\n待办下面的说明：\n{detail}\n"); }
        if !note.is_empty() { s += &format!("\n用户补充：{note}\n"); }
        s += &format!("\n所在文档：{doc_path}（这条待办在 {at}）\n");
        s += &match (place.library, place.worktree) {
            (true, _) => format!("工作目录：{}（就是这个笔记库）\n", place.cwd),
            (false, Some((branch, repo))) => format!("工作目录：{}，这是仓库 {repo} 为这次任务新建的 git worktree，分支 {branch}。只在这里改动；需要的话可以在这个分支上提交，不要合并、推送或删除分支。\n", place.cwd),
            (false, None) => format!("工作目录：{}\n", place.cwd),
        };
        s += "\n请完成这项任务。需要读写笔记时用 `quiet` 命令（`quiet read <文档>`、`quiet help`）；你有和用户相同的权限，对笔记的修改都会留下版本，可以撤销。\n\n没有用户的决定就做不下去时（缺信息，或有几种做法要用户选），不要猜，也不要先做一半：让最后一段以 `QUESTION:` 开头写出问题（可以列出选项），然后结束。用户会在同一个会话里回答你。\n\n完成后，最后一段话写结果总结（Markdown，几行即可）：做了什么、改了哪些文件、还有什么要用户处理。不要自己勾选这条待办，Quiet 会在你成功结束后勾上它。";
        s
    } else {
        let mut s = format!("You are {agent_name}. In the Quiet notes app the user gave you a to-do.\n\nTo-do: {todo}\n");
        if !detail.is_empty() { s += &format!("\nWhat is written under it:\n{detail}\n"); }
        if !note.is_empty() { s += &format!("\nThe user added: {note}\n"); }
        s += &format!("\nDocument: {doc_path} (the to-do is at {at})\n");
        s += &match (place.library, place.worktree) {
            (true, _) => format!("Working folder: {} (the notes library itself)\n", place.cwd),
            (false, Some((branch, repo))) => format!("Working folder: {}, a git worktree of {repo} made for this task on branch {branch}. Change things only here; you may commit on this branch, but do not merge, push or delete branches.\n", place.cwd),
            (false, None) => format!("Working folder: {}\n", place.cwd),
        };
        s += "\nDo the task. Read and write notes with the `quiet` command (`quiet read <document>`, `quiet help`); you have the user's permissions, and every change to a note is kept as a version that can be undone.\n\nIf you can't go on without the user's decision (something is missing, or there are ways to do it the user should choose between), don't guess and don't do half of it: make your last paragraph the question, starting with `QUESTION:` (options welcome), and stop. The user answers in this same session.\n\nWhen you are done, make your last message a short summary in Markdown: what you did, which files changed, and what is left for the user. Do not tick the to-do yourself: Quiet ticks it when you finish successfully.";
        s
    }
}

/// What 继续 sends to the session it goes on with: the user's words, and the
/// same ending as the task's.
pub fn follow_prompt(said: &str, zh: bool) -> String {
    let said = clip(said, 8000);
    if zh { format!("{said}\n\n完成后，最后一段话写这一轮的结果总结（Markdown，几行即可）；还要问用户的话，像之前一样让最后一段以 `QUESTION:` 开头。") }
    else { format!("{said}\n\nWhen you are done, make your last message a short summary of this round, in Markdown; if you must ask the user something again, start your last paragraph with `QUESTION:` as before.") }
}

/// What a task's agent asks when its last words hold a paragraph starting
/// with `QUESTION:` (task_prompt; Markdown's `**` or `>` around it allowed):
/// those words without the marker. None: no question, it finished.
pub fn question(said: &str) -> Option<String> {
    let lines: Vec<&str> = said.lines().collect();
    let strip = |l: &str| l.trim_start().trim_start_matches(['>', '#', '*', '_', ' ']).to_string();
    let at = lines.iter().rposition(|l| strip(l).starts_with("QUESTION:"))?;
    let first = strip(lines[at]);
    let first = first["QUESTION:".len()..].trim_start_matches(['*', '_']).trim();
    let mut out: Vec<String> = lines[..at].iter().map(|l| l.to_string()).collect();
    if !first.is_empty() { out.push(first.to_string()); }
    out.extend(lines[at + 1..].iter().map(|l| l.to_string()));
    let q = out.join("\n").trim().to_string();
    (!q.is_empty()).then_some(q)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Block, BlockKind, RichText};

    fn doc(texts: &[&str]) -> Document { Document { blocks: texts.iter().map(|t| Block::new(BlockKind::Text, RichText::plain(*t))).collect(), ..Default::default() } }

    fn mark(d: &mut Document, k: usize, r: std::ops::Range<usize>, id: &str) {
        let id: Arc<str> = id.into();
        each_spot_mut(d, |j, t| if j == k { t.update_marks(r.clone(), |m| m.add_comment(&id)) });
    }

    #[test]
    fn a_task_that_ends_on_a_question_is_asking() {
        assert_eq!(question("改好了：src/a.rs"), None);
        assert_eq!(question("Which one?"), None, "only the marker asks");
        assert_eq!(question("有两个登录页。\n\nQUESTION: 改 /login 还是 /signin？\n- A\n- B").as_deref(), Some("有两个登录页。\n\n改 /login 还是 /signin？\n- A\n- B"));
        assert_eq!(question("**QUESTION:** Which branch?").as_deref(), Some("Which branch?"));
        assert_eq!(question("> QUESTION:\n> keep the old API?").as_deref(), Some("> keep the old API?"));
        assert_eq!(question("QUESTION:"), None);
    }

    #[test]
    fn an_anchor_is_found_again_after_edits_around_it() {
        let mut d = doc(&["第一段", "这里是第三季度营收的数字", "最后"]);
        mark(&mut d, 1, 9..27, "t-1");
        let a = anchors(&d).remove("t-1").unwrap();
        assert_eq!((a.quote.clone(), a.start, a.block.starts_with("#2~")), (vec!["第三季度营收".to_string()], 3, true));
        // Written without marks: the same text as without the comment.
        assert_eq!(crate::docxml::serialize(&d), crate::docxml::serialize(&doc(&["第一段", "这里是第三季度营收的数字", "最后"])));
        // A block added above and the paragraph's text changed: found by what it said.
        let mut e = doc(&["新的", "第一段", "说明：这里是第三季度营收的数字（修正）", "最后"]);
        assert!(attach(&mut e, "t-1", &a));
        assert_eq!(anchors(&e)["t-1"].quote, vec!["第三季度营收".to_string()]);
        // Two places say it: the one with the same text around it.
        let mut f = doc(&["第三季度营收", "这里是第三季度营收的数字"]);
        let a2 = Anchor { block: "#9~zzzz".into(), ..a.clone() };
        assert!(attach(&mut f, "t-1", &a2));
        assert_eq!(anchors(&f)["t-1"].block, block_ref::pin(&block_ref::items(&f)[1]));
        // Gone: detached on reconcile, its quote kept.
        let mut g = doc(&["别的"]);
        let c = Comments { threads: vec![Thread { id: "t-1".into(), anchor: a.clone(), resolved: false, deleted: false, created: 0, task: None, checked: None }], ..Default::default() };
        let ch = reconcile(&mut g, &c);
        assert_eq!(ch.len(), 1);
        let back: Anchor = serde_json::from_value(ch[0].value.clone()).unwrap();
        assert!(back.detached && back.quote == a.quote);
    }

    #[test]
    fn a_thread_through_several_blocks_keeps_each_part() {
        let mut d = doc(&["前面 甲乙", "丙丁", "戊己 后面"]);
        mark(&mut d, 0, 7..13, "t-2");
        mark(&mut d, 1, 0..6, "t-2");
        mark(&mut d, 2, 0..6, "t-2");
        let a = anchors(&d).remove("t-2").unwrap();
        assert_eq!(a.quote, vec!["甲乙", "丙丁", "戊己"]);
        let mut e = doc(&["前面 甲乙", "丙丁", "戊己 后面"]);
        assert!(attach(&mut e, "t-2", &a));
        assert_eq!(anchors(&e)["t-2"], a);
    }

    #[test]
    fn devices_write_their_own_files_and_read_each_others() {
        let dir = crate::vfs::temp_dir().join(format!("quiet-comments-{}", uuid::Uuid::new_v4()));
        let anchor = Anchor { block: "#1~abcd".into(), quote: vec!["x".into()], ..Default::default() };
        let t = new_id("t");
        let (_, ch) = start(&t, &anchor, &Author::Me, "看一下 @Claude Code");
        write(&dir, "dev-a", &ch).unwrap();
        let (_, ch) = reply(&t, &Author::Agent { agent: "claude".into() }, "**好**", None);
        let c = write(&dir, "dev-b", &ch).unwrap();
        assert_eq!(c.of(&t).len(), 2);
        assert_eq!(c.of(&t)[1].author, Author::Agent { agent: "claude".into() });
        // Resolved on one device, reopened later on the other: the later wins.
        write(&dir, "dev-a", &[Change::new(Obj::Thread, &t, "resolved", true)]).unwrap();
        let c = write(&dir, "dev-b", &[Change::new(Obj::Thread, &t, "resolved", false)]).unwrap();
        assert!(!c.thread(&t).unwrap().resolved);
        assert!(dir.join("dev-a.json").exists() && dir.join("dev-b.json").exists());
        let (r, ch) = ask(&t, "c-x", "claude", "dev-a");
        write(&dir, "dev-a", &ch).unwrap();
        let c = write(&dir, "dev-a", &run_state(&r, RunState::Done, None)).unwrap();
        assert!(c.run(&r).is_some_and(|r| r.state == RunState::Done && r.ended.is_some()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn typing_at_the_edge_of_commented_text_is_not_commented() {
        let mut d = doc(&["abc"]);
        mark(&mut d, 0, 0..3, "t-3");
        let t = &d.blocks[0].text;
        assert!(t.marks_at(3).comments.is_none() && t.marks_at(1).comments.is_some());
    }

    #[test]
    fn a_task_is_kept_beside_the_comments_and_not_listed_with_them() {
        let dir = crate::vfs::temp_dir().join(format!("quiet-tasks-{}", uuid::Uuid::new_v4()));
        let anchor = Anchor { block: "#2~abcd".into(), quote: vec!["修复登录页".into()], ..Default::default() };
        let task = Task { agent: "codex".into(), dir: "/tmp/foo".into(), worktree: true, note: "先跑测试".into() };
        let t = new_id("t");
        write(&dir, "dev-a", &assign(&t, &anchor, &task)).unwrap();
        // A comment thread beside it.
        let (_, ch) = start("t-c", &anchor, &Author::Me, "看一下");
        let c = write(&dir, "dev-a", &ch).unwrap();
        assert_eq!(c.thread(&t).unwrap().task.as_ref(), Some(&task));
        assert_eq!((c.tasks().count(), c.live().count(), c.open_count()), (1, 1, 1));
        // Its runs: the first, then 继续 on the session the first reported.
        let (r1, ch) = ask_task(&t, "codex", "dev-a", None);
        write(&dir, "dev-a", &ch).unwrap();
        write(&dir, "dev-a", &[Change::new(Obj::Run, &r1, "session", "s-1"), Change::new(Obj::Run, &r1, "result", "改好了")]).unwrap();
        let (r2, ch) = ask_task(&t, "codex", "dev-a", Some(("s-1", "再加个测试")));
        let c = write(&dir, "dev-a", &ch).unwrap();
        let (a, b) = (c.run(&r1).unwrap(), c.run(&r2).unwrap());
        assert_eq!((a.session.as_deref(), a.result.as_deref(), a.comment.as_str()), (Some("s-1"), Some("改好了"), ""));
        assert_eq!((b.resume.as_deref(), b.ask.as_deref()), (Some("s-1"), Some("再加个测试")));
        assert_eq!(c.last_run(&t).map(|r| r.id.as_str()), Some(r2.as_str()));
        // Taken back: gone from the tasks, its runs kept.
        let c = write(&dir, "dev-a", &[Change::new(Obj::Thread, &t, "deleted", true)]).unwrap();
        assert_eq!((c.tasks().count(), c.runs_of(&t).len()), (0, 2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_agent_is_started_with_its_placeholders_filled() {
        let claude = builtin().into_iter().find(|a| a.id == "claude").unwrap();
        let v = claude.argv("做 {session} 这件事", None, "/lib", "/repo").unwrap();
        assert_eq!(v[1], "做 {session} 这件事", "the prompt is passed as it is");
        assert!(v.windows(2).any(|w| w == ["--add-dir", "/lib"]));
        let v = claude.argv("继续", Some("s-9"), "/lib", "/repo").unwrap();
        assert!(v.windows(2).any(|w| w == ["--resume", "s-9"]));
        let codex = builtin().into_iter().find(|a| a.id == "codex").unwrap();
        let v = codex.argv("go", Some("s-1"), "/lib", "/repo").unwrap();
        assert_eq!(&v[..2], ["exec", "resume"]);
        assert_eq!(&v[v.len() - 2..], ["s-1", "go"]);
        let pi = builtin().into_iter().find(|a| a.id == "pi").unwrap();
        assert!(pi.argv("go", Some("s-1"), "/lib", "/repo").is_none(), "no resume_args: no 继续");
    }
}
