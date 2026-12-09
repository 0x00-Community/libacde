use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::model::Event;

pub(crate) const RUNTIME_DRAG: &str = "application/x-acde-runtime-drag";
const SETTLING: Duration = Duration::from_secs(2);
const LONGEST: Duration = Duration::from_secs(60);

struct Drags {
    next: u64,
    live: Vec<(u64, Instant)>,
    ended: Option<Instant>,
}

impl Drags {
    const fn new() -> Self {
        Self { next: 0, live: Vec::new(), ended: None }
    }

    fn start(&mut self, now: Instant) -> u64 {
        self.next += 1;
        self.live.push((self.next, now));
        self.next
    }

    fn end(&mut self, drag: u64, now: Instant) {
        let before = self.live.len();
        self.live.retain(|(live, _)| *live != drag);
        if self.live.len() != before {
            self.ended = Some(self.ended.map_or(now, |ended| ended.max(now)));
        }
    }

    fn recent(&self, now: Instant) -> bool {
        let since = |at: Instant| now.saturating_duration_since(at);
        self.live.iter().any(|(_, started)| since(*started) < LONGEST + SETTLING) || self.ended.is_some_and(|ended| since(ended) < SETTLING)
    }
}

static DRAGS: Mutex<Drags> = Mutex::new(Drags::new());

fn drags() -> MutexGuard<'static, Drags> {
    DRAGS.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) struct Held(u64);

impl Held {
    pub(crate) fn start() -> Self {
        Held(drags().start(Instant::now()))
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        drags().end(self.0, Instant::now());
    }
}

fn is_tag(kind: &str) -> bool {
    kind.trim().eq_ignore_ascii_case(RUNTIME_DRAG)
}

pub(crate) fn tag(data: &mut HashMap<String, String>) {
    data.retain(|kind, _| !is_tag(kind));
    data.insert(RUNTIME_DRAG.to_owned(), std::process::id().to_string());
}

pub(crate) fn settle(event: &mut Event) {
    settle_with(event, || drags().recent(Instant::now()));
}

fn settle_with(event: &mut Event, recent: impl FnOnce() -> bool) {
    let mut tagged = false;
    if let Some(mime) = &mut event.mime {
        let before = mime.len();
        mime.retain(|kind| !is_tag(kind));
        tagged |= mime.len() != before;
    }
    if event.kind != "dnddrop" {
        return;
    }
    if let Some(data) = &mut event.data {
        let before = data.len();
        data.retain(|kind, _| !is_tag(kind));
        tagged |= data.len() != before;
    }
    let external = !tagged && event.external.unwrap_or_else(|| !recent());
    event.external = Some(external);
    if !external {
        event.files = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dropped(data: &[(&str, &str)], external: Option<bool>) -> Event {
        let data = data.iter().map(|(kind, text)| ((*kind).to_owned(), (*text).to_owned())).collect();
        Event { kind: "dnddrop".into(), data: Some(data), files: Some(vec!["/tmp/j8probe/a".to_owned()]), external, ..Default::default() }
    }

    fn verdict(mut event: Event, recent: bool) -> (bool, Event) {
        settle_with(&mut event, || recent);
        (event.external == Some(true), event)
    }

    #[test]
    fn a_drag_counts_as_recent_while_it_lasts_and_shortly_after_it_ends() {
        let mut drags = Drags::new();
        let now = Instant::now();
        assert!(!drags.recent(now), "no drag yet");
        let first = drags.start(now);
        let second = drags.start(now);
        assert!(drags.recent(now + LONGEST), "a drag held for a minute");
        assert!(!drags.recent(now + LONGEST + SETTLING), "a drag nobody ended does not block drops for ever");
        drags.end(first, now + Duration::from_secs(1));
        assert!(drags.recent(now + Duration::from_secs(10)), "another drag is still live");
        drags.end(second, now + Duration::from_secs(10));
        drags.end(second, now + Duration::from_secs(30));
        assert!(drags.recent(now + Duration::from_secs(10) + SETTLING / 2), "a drop that arrives just after the drag ended");
        assert!(!drags.recent(now + Duration::from_secs(10) + SETTLING), "ending an ended drag again changes nothing");
    }

    #[test]
    fn a_tagged_drop_is_never_a_host_drop_and_loses_its_tag_and_files() {
        for said in [None, Some(true), Some(false)] {
            let (external, event) = verdict(dropped(&[("text/uri-list", "file:///tmp/j8probe/a"), ("Application/X-Acde-Runtime-Drag ", "1")], said), false);
            assert!(!external, "the host said {said:?}");
            assert_eq!(event.files, None);
            let data = event.data.unwrap();
            assert_eq!(data.keys().collect::<Vec<_>>(), ["text/uri-list"], "the page gets its data without the tag");
        }
    }

    #[test]
    fn an_untagged_drop_follows_the_host_and_otherwise_fails_closed_near_a_runtime_drag() {
        let plain = || dropped(&[("text/uri-list", "file:///tmp/j8probe/a")], None);
        assert!(verdict(plain(), false).0, "no drag of ours in flight: a host drop");
        let (external, event) = verdict(plain(), true);
        assert!(!external, "a drag of ours in flight or just ended");
        assert_eq!(event.files, None);
        assert!(verdict(dropped(&[("text/uri-list", "file:///tmp/j8probe/a")], Some(true)), true).0, "the host knows the source is outside");
        assert!(!verdict(dropped(&[("text/uri-list", "file:///tmp/j8probe/a")], Some(false)), false).0, "the host knows the source is inside");
    }

    #[test]
    fn the_tag_is_hidden_from_the_types_a_drag_shows_and_replaces_one_the_page_set() {
        let mut moved = Event { kind: "dndenter".into(), mime: Some(vec![RUNTIME_DRAG.to_owned(), "text/plain".to_owned()]), ..Default::default() };
        settle_with(&mut moved, || unreachable!());
        assert_eq!(moved.mime.unwrap(), ["text/plain"]);
        assert_eq!(moved.external, None);
        let mut data = HashMap::from([("APPLICATION/X-ACDE-RUNTIME-DRAG".to_owned(), "forged".to_owned()), ("text/plain".to_owned(), "x".to_owned())]);
        tag(&mut data);
        assert_eq!(data.len(), 2);
        assert_eq!(data.get(RUNTIME_DRAG), Some(&std::process::id().to_string()));
    }
}
