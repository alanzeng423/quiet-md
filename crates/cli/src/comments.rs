//! `quiet comment`: a document's 评论 (core's `store::comments`), for the
//! agent a comment asked (@Claude Code) to answer in, and for anyone reading
//! a thread. A reply is written at once, as this computer's, under the
//! library's lock, and the app shows it; it is not part of a document's
//! commit. Run by the app for a comment's agent, `QUIET_COMMENT_RUN` names
//! the run: its reply is the agent's and ends the run, once.

use fdl_core::store::comments::{self, Author, Change, Comments, Obj, RunState, Thread};
use serde_json::{Value, json};

use crate::fail::{R, fail};
use crate::session::{Session, date};
use crate::{Args, Input};

/// Where a thread is: its top-level folder, its document, the comments there.
struct Found { top: String, doc: String, all: Comments }

fn find(s: &mut Session, thread: &str) -> R<Found> {
    let keys: Vec<String> = s.tops.folders.iter().filter(|r| r.error.is_none()).map(|r| r.key.clone()).collect();
    for top in keys {
        let store = s.lib(&top)?;
        for doc in store.commented() {
            let all = store.comments(&doc);
            if all.threads.iter().any(|t| t.id == thread) { return Ok(Found { top, doc, all }); }
        }
    }
    Err(fail("not_found", format!("no comment thread {thread}")).hint("`quiet comment list DOC` lists a document's threads"))
}

fn who(a: &Author) -> String {
    match a {
        Author::Me => "me".into(),
        Author::Agent { agent } => comments::agent_named(agent).map(|x| x.name).unwrap_or_else(|| agent.clone()),
        Author::Named { name } => name.clone(),
    }
}

fn thread_json(t: &Thread, c: &Comments, full: bool) -> Value {
    let list = c.of(&t.id);
    let mut v = json!({ "id": t.id, "ref": t.anchor.block, "quote": t.anchor.text(), "resolved": t.resolved, "detached": t.anchor.detached, "comments": list.len() });
    if full {
        v["thread"] = json!(list.iter().map(|m| json!({ "id": m.id, "author": who(&m.author), "at": date(m.at), "body": m.body })).collect::<Vec<_>>());
        v["running"] = json!(c.runs_of(&t.id).iter().filter(|r| r.state.active()).map(|r| who(&Author::Agent { agent: r.agent.clone() })).collect::<Vec<_>>());
    } else if let Some(m) = list.last() {
        v["last"] = json!({ "author": who(&m.author), "body": m.body });
    }
    v
}

fn line(s: &str, n: usize) -> String {
    let one = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= n { one } else { format!("{}…", one.chars().take(n).collect::<String>()) }
}

/// `quiet comment list|read|reply|resolve|delete|restore …`.
pub fn command(s: &mut Session, a: &Args, input: &mut Input, out: &mut String) -> R<()> {
    let json_out = a.has("json");
    let dry = a.has("dry-run");
    let sub = a.nth(0, "what to do: list, read, reply, resolve, delete or restore")?.to_string();
    match sub.as_str() {
        "list" | "ls" => {
            let spec = a.nth(1, "a document")?;
            let doc = s.find_entry(spec)?;
            let top = s.top_of(&doc)?;
            let path = s.entry_by_id(&doc).map(|e| s.label(e)).unwrap_or_default();
            let all = s.lib(&top)?.comments(&doc);
            let shown: Vec<&Thread> = all.live().filter(|t| a.has("all") || t.resolved == a.has("resolved")).collect();
            if json_out { *out += &format!("{}\n", json!({ "doc": path, "threads": shown.iter().map(|t| thread_json(t, &all, false)).collect::<Vec<_>>() })); return Ok(()); }
            if shown.is_empty() { *out += &format!("{path}: no {}comments\n", if a.has("all") { "" } else if a.has("resolved") { "resolved " } else { "open " }); return Ok(()); }
            for t in shown {
                let list = all.of(&t.id);
                let state = if t.resolved { "resolved" } else { "open" };
                let at = if t.anchor.detached { "(text deleted)".to_string() } else { t.anchor.block.clone() };
                let last = list.last().map(|m| format!("[{}] {}", who(&m.author), line(&m.body, 60))).unwrap_or_default();
                *out += &format!("{}\t{state}\t{at}\t「{}」\t{} comment{}\t{last}\n", t.id, line(&t.anchor.text(), 30), list.len(), if list.len() == 1 { "" } else { "s" });
            }
            Ok(())
        }
        "read" | "show" => {
            let id = a.nth(1, "a thread (t-…)")?.to_string();
            let f = find(s, &id)?;
            let path = s.entry_by_id(&f.doc).map(|e| s.label(e)).unwrap_or_default();
            let t = f.all.thread(&id).unwrap();
            if json_out { let mut v = thread_json(t, &f.all, true); v["doc"] = json!(path); *out += &format!("{v}\n"); return Ok(()); }
            *out += &format!("{id} in {path}{} — {}\n", if t.anchor.detached { String::new() } else { t.anchor.block.clone() }, if t.resolved { "resolved" } else { "open" });
            *out += &if t.anchor.detached { format!("on (text since deleted): 「{}」\n", t.anchor.text()) } else { format!("on: 「{}」\n", t.anchor.text()) };
            for m in f.all.of(&id) { *out += &format!("\n[{}] {} ({})\n{}\n", who(&m.author), date(m.at), m.id, m.body.trim_end()); }
            for r in f.all.runs_of(&id).iter().filter(|r| r.state.active()) { *out += &format!("\n{} is working on it\n", who(&Author::Agent { agent: r.agent.clone() })); }
            Ok(())
        }
        "reply" => {
            let id = a.nth(1, "a thread (t-…)")?.to_string();
            let body = match a.get("text").or(a.get("md")) {
                Some("-") => input.text()?,
                Some(t) => t.to_string(),
                None => return Err(fail("usage", "reply needs --text TEXT (or --text - to read it from standard input)")),
            };
            if body.trim().is_empty() { return Err(fail("bad_args", "the reply is empty")); }
            let f = find(s, &id)?;
            let run = std::env::var("QUIET_COMMENT_RUN").ok().filter(|r| !r.is_empty());
            let (author, run) = match run {
                Some(r) => {
                    let Some(rec) = f.all.run(&r) else { return Err(fail("not_found", format!("QUIET_COMMENT_RUN names no run of this thread's document ({r})"))) };
                    if rec.thread != id { return Err(fail("bad_args", format!("this run was asked in thread {}, not {id}", rec.thread)).hint(format!("reply with `quiet comment reply {} …`", rec.thread))); }
                    if !rec.state.active() { return Err(fail("bad_args", "this run has already replied (or was stopped)").hint("a run replies once; its answer is in the thread")); }
                    (Author::Agent { agent: rec.agent.clone() }, Some(r))
                }
                None => (a.get("as").filter(|n| !n.trim().is_empty()).map(|n| Author::Named { name: n.trim().to_string() }).unwrap_or(Author::Named { name: "Agent".into() }), None),
            };
            let (c, mut ch) = comments::reply(&id, &author, body.trim_end(), run.as_deref());
            if let Some(r) = &run { ch.extend(comments::run_state(r, RunState::Done, None)); }
            // Answering a resolved thread opens it again, as in 飞书.
            if f.all.thread(&id).is_some_and(|t| t.resolved) { ch.push(Change::new(Obj::Thread, &id, "resolved", false)); }
            write(s, &f, &ch, dry)?;
            *out += &if json_out { format!("{}\n", json!({ "thread": id, "comment": c, "committed": !dry })) } else { format!("{} {c} in {id} as {}\n", if dry { "would reply" } else { "replied" }, who(&author)) };
            Ok(())
        }
        "resolve" => {
            let id = a.nth(1, "a thread (t-…)")?.to_string();
            let f = find(s, &id)?;
            let open = a.has("reopen");
            write(s, &f, &[Change::new(Obj::Thread, &id, "resolved", !open)], dry)?;
            *out += &if json_out { format!("{}\n", json!({ "thread": id, "resolved": !open, "committed": !dry })) } else { format!("{id} {}{}\n", if open { "reopened" } else { "resolved" }, if dry { " (dry run)" } else { "" }) };
            Ok(())
        }
        // A thread or a single comment taken away, or brought back: nothing is lost.
        "delete" | "rm" | "restore" => {
            let id = a.nth(1, "a thread (t-…) or a comment (c-…)")?.to_string();
            let back = sub == "restore";
            let (obj, thread) = if id.starts_with("c-") {
                let f = find_comment(s, &id)?;
                (Obj::Comment, f)
            } else { (Obj::Thread, id.clone()) };
            let f = find(s, &thread)?;
            write(s, &f, &[Change::new(obj, &id, "deleted", !back)], dry)?;
            *out += &if json_out { format!("{}\n", json!({ "id": id, "deleted": !back, "committed": !dry })) } else { format!("{id} {}{}\n", if back { "restored" } else { "deleted (`quiet comment restore` brings it back)" }, if dry { " (dry run)" } else { "" }) };
            Ok(())
        }
        other => Err(fail("usage", format!("no comment command {other:?}")).hint("`quiet help comment`")),
    }
}

fn find_comment(s: &mut Session, id: &str) -> R<String> {
    let keys: Vec<String> = s.tops.folders.iter().filter(|r| r.error.is_none()).map(|r| r.key.clone()).collect();
    for top in keys {
        let store = s.lib(&top)?;
        for doc in store.commented() {
            if let Some(c) = store.comments(&doc).comments.iter().find(|c| c.id == id) { return Ok(c.thread.clone()); }
        }
    }
    Err(fail("not_found", format!("no comment {id}")))
}

fn write(s: &mut Session, f: &Found, ch: &[Change], dry: bool) -> R<()> {
    if dry { return Ok(()) }
    s.lib(&f.top)?.write_comments(&f.doc, ch)?;
    Ok(())
}
