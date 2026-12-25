//! How much of a room's history the agents still read. Mirrors the first half of `electron/orchestrator/contextManager.ts`.

use crate::model::*;

/// JavaScript counts text in UTF-16 units, and the limits were chosen with that count.
pub fn js_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The messages agents still read, and the older ones that were summarized. Compaction markers are in neither.
pub fn active_messages(room: &Room) -> (Vec<&RoomMessage>, Vec<&RoomMessage>) {
    let mut all: Vec<_> = room.messages.iter().filter(|m| m.compaction_marker.is_none()).collect();
    let first = room.compacted_before_message_id.as_deref().filter(|id| !id.is_empty());
    match first.and_then(|id| all.iter().position(|m| m.id == id)) {
        Some(at) => {
            let active = all.split_off(at);
            (active, all)
        }
        None => (all, vec![]),
    }
}

/// The shared memory as agents read it.
pub fn memory_for_prompt(memory: &MemoryState) -> String {
    let last = |items: &[String], count: usize, between: &str| items[items.len().saturating_sub(count)..].join(between);
    let bullets = |items: &[String]| items.iter().map(|item| format!("  - {item}")).collect::<Vec<_>>().join("\n");
    let mut parts = vec![format!("Goal: {}", if memory.goal.is_empty() { "(not set yet)" } else { &memory.goal })];
    if !memory.invariants.is_empty() {
        parts.push(format!("PINNED INVARIANTS (NEVER VIOLATE):\n{}", bullets(&memory.invariants)));
    }
    if !memory.dead_ends.is_empty() {
        parts.push(format!("DEAD-ENDS ALREADY TRIED (DO NOT REPEAT THESE):\n{}", bullets(&memory.dead_ends)));
    }
    if !memory.decisions.is_empty() {
        parts.push(format!("Decisions: {}", last(&memory.decisions, 8, " | ")));
    }
    if !memory.files_changed.is_empty() {
        parts.push(format!("Files changed: {}", last(&memory.files_changed, 15, ", ")));
    }
    if !memory.blockers.is_empty() {
        parts.push(format!("Active blockers: {}", memory.blockers.join(" | ")));
    }
    if !memory.rolling_brief.is_empty() {
        parts.push(format!("DISTILLED BRIEF OF EARLIER CONVERSATION:\n{}", memory.rolling_brief));
    }
    if !memory.notes.is_empty() {
        parts.push(format!("Notes: {}", js_start(&memory.notes, 1200)));
    }
    parts.join("\n")
}

/// The first `units` UTF-16 units, never half a character. The same as `text.slice(0, units)`.
pub fn js_start(text: &str, units: usize) -> &str {
    let mut used = 0;
    let end = text.char_indices().find(|(_, c)| {
        used += c.len_utf16();
        used > units
    });
    end.map_or(text, |(at, _)| &text[..at])
}

/// The last `units` UTF-16 units, never half a character. The same as `text.slice(-units)`.
pub fn js_end(text: &str, units: usize) -> &str {
    let mut used = 0;
    let start = text.char_indices().rev().find(|(_, c)| {
        used += c.len_utf16();
        used > units
    });
    start.map_or(text, |(at, c)| &text[at + c.len_utf8()..])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fullness {
    Fresh,
    Warm,
    Crowded,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ContextHealth {
    pub used_tokens: f64,
    pub budget_tokens: f64,
    /// Used of the budget, at most 1.5.
    pub ratio: f64,
    pub status: Fullness,
    pub active: usize,
    pub compacted: usize,
    pub has_brief: bool,
}

/// The length of a text, but not more than this. The window asks for it at every picture, and a long answer doesn't have
/// to be read to its end for that.
fn up_to(text: &str, most: usize) -> usize {
    text.encode_utf16().take(most).count()
}

pub fn context_health(room: &Room, budget_tokens: f64) -> ContextHealth {
    let budget_tokens = budget_tokens.max(4000.0);
    let (active, compacted) = active_messages(room);
    let mut chars = js_len(&memory_for_prompt(&room.memory));
    for message in &active {
        chars += up_to(&message.content, 6000);
        chars += message.consultations.iter().flatten().map(|c| up_to(&c.answer, 1500)).sum::<usize>();
        let diagnosis = message.war_room.as_ref().and_then(|war| war.synthesis.as_ref());
        chars += diagnosis.map_or(0, |s| up_to(&s.content, 2000));
    }
    let used_tokens = (chars as f64 / 4.0).ceil();
    let ratio = ((used_tokens / budget_tokens).min(1.5) * 1000.0).round() / 1000.0;
    ContextHealth {
        used_tokens,
        budget_tokens,
        ratio,
        status: if ratio >= 0.72 {
            Fullness::Crowded
        } else if ratio >= 0.45 {
            Fullness::Warm
        } else {
            Fullness::Fresh
        },
        active: active.len(),
        compacted: compacted.len(),
        has_brief: !room.memory.rolling_brief.trim().is_empty(),
    }
}
