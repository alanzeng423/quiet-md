//! 评论 in the editor: the commented text drawn on yellow (only threads the
//! workspace shows: open, not deleted), the one open in the panel stronger;
//! 评论 from the floating toolbar or ⌘⌥M asks the workspace for a new thread
//! on the selection, and a click in commented text opens its thread.

use super::view::{Editor, EditorEvent};
use crate::model::RichText;
use gpui::*;
use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

/// What the editor draws of the comments (`Editor::comment_look`).
#[derive(Clone, Default)]
pub struct CommentLook {
    /// The threads drawn.
    pub shown: HashSet<Arc<str>>,
    /// The thread open in the panel.
    pub active: Option<Arc<str>>,
}

impl Editor {
    pub fn set_comment_look(&mut self, look: CommentLook, cx: &mut Context<Self>) {
        self.comment_look = look;
        cx.notify();
    }

    /// The commented ranges of `t` to draw, each with whether it is the active thread's.
    pub(super) fn comment_hits(&self, t: &RichText) -> Vec<(Range<usize>, bool)> {
        if self.comment_look.shown.is_empty() || !t.has_comments() { return vec![] }
        let look = &self.comment_look;
        let mut out: Vec<(Range<usize>, bool)> = vec![];
        for (r, m) in t.spans() {
            let Some(ids) = m.comments.as_deref() else { continue };
            if !ids.iter().any(|i| look.shown.contains(i)) { continue }
            let active = look.active.as_ref().is_some_and(|a| ids.contains(a));
            match out.last_mut() { Some((r0, a0)) if r0.end == r.start && *a0 == active => r0.end = r.end, _ => out.push((r, active)) }
        }
        out
    }

    /// 评论 (toolbar, ⌘⌥M): a thread on the selection, made by the workspace.
    pub fn comment_selection(&mut self, cx: &mut Context<Self>) {
        if self.read_only || self.core.sel.is_collapsed() { return }
        self.menu = None;
        cx.emit(EditorEvent::NewComment);
    }

    /// A click left the caret inside commented text: its thread (the
    /// innermost shown one, if several cover it), for the panel to open.
    pub(super) fn comment_click(&mut self, cx: &mut Context<Self>) {
        if self.comment_look.shown.is_empty() || !self.core.sel.is_collapsed() { return }
        let p = self.core.sel.head;
        let Some(t) = self.core.text_of(p.block) else { return };
        let hit = t.spans().find(|(r, _)| r.start < p.offset && p.offset < r.end).and_then(|(_, m)| m.comments.clone());
        let Some(id) = hit.and_then(|ids| ids.iter().rev().find(|i| self.comment_look.shown.contains(*i)).cloned()) else { return };
        cx.emit(EditorEvent::OpenComment(id.to_string()));
    }
}
