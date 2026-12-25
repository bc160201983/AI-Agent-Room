//! Opens the folder with the rooms. It happens beside the window, because there can be a lot to read.

use agent_room_core::model::{AppSettings, CostSummary, Room};
use agent_room_core::rooms::Access;
use agent_room_core::secrets::{Key, random};
use agent_room_core::store::{Claim, Store};
use agent_room_engine::attachments::{Queued, Unsent, queues, unsent};
use agent_room_engine::phones::Phones;
use agent_room_engine::{Brain, Engine, Event};
use async_channel::Receiver;
use gpui_kit::{App, FutureExt as _, Task};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

/// The user's phone and other PCs hear what happens in the rooms here, once they can connect.
pub type Heard = Arc<OnceLock<Weak<Phones>>>;

/// Everything the window starts with.
pub struct Opened {
    pub engine: Arc<Engine>,
    /// Keeps other programs away from the folder.
    pub claim: Claim,
    /// What happens in the rooms, in order.
    pub events: Receiver<(String, Event)>,
    pub heard: Heard,
    pub rooms: Vec<Arc<Room>>,
    pub settings: AppSettings,
    pub costs: CostSummary,
    pub queues: BTreeMap<String, Vec<Queued>>,
    pub unsent: Unsent,
    pub notice: Option<String>,
    /// Some rooms could not be read. Their backups may be fine.
    pub damaged: bool,
}

/// Where the key that locks saved API keys is in the system's keychain.
const KEYCHAIN: &str = "https://github.com/bc160201983/AI-Agent-Room";

/// The key that locks saved API keys, from the system's keychain, where one is made the first time. Windows needs none:
/// it locks them with the user's account. Without a keychain they are saved the way Electron does it then, not locked.
pub fn keychain_key(cx: &App) -> Task<Option<Key>> {
    if cfg!(windows) || crate::watched() {
        return Task::ready(None);
    }
    let found = cx.read_credentials(KEYCHAIN);
    // A Mac may ask the user first. On Linux nobody may answer at all.
    let limit = Duration::from_secs(if crate::MAC { 120 } else { 10 });
    let clock = cx.background_executor().clone();
    cx.spawn(async move |cx| match found.with_timeout(limit, &clock).await {
        Ok(Ok(Some((_, key)))) => key.try_into().ok(),
        Ok(Ok(None)) => {
            let key: Key = random();
            let saved = cx.update(|cx| cx.write_credentials(KEYCHAIN, "AI Agent Room", &key));
            matches!(saved.with_timeout(limit, &clock).await, Ok(Ok(()))).then_some(key)
        }
        _ => None,
    })
}

pub fn open(folder: &Path, brain: Arc<dyn Brain>, key: Option<Key>) -> Result<Opened, String> {
    let store = Store::open(folder, Access::ReadWrite);
    if !cfg!(windows) {
        store.use_key(key);
    }
    let words = |error: agent_room_core::rooms::StoreError| error.to_string();
    let claim = store.claim().map_err(words)?;
    let copy = store.keep_original().map_err(|error| format!("Your rooms could not be copied first, so nothing was opened or changed. {error}"))?;
    let list = store.list_rooms().map_err(words)?;
    let count = |n: usize| if n == 1 { "1 room".to_owned() } else { format!("{n} rooms") };
    let mut notice = Vec::new();
    if list.damaged > 0 {
        notice.push(format!("{} could not be read. Everything else is available.", count(list.damaged)));
    }
    if list.unsupported > 0 {
        notice.push(format!("{} saved by another version can’t be shown here. Nothing was changed.", count(list.unsupported)));
    }
    if let Some(copy) = copy {
        notice.push(format!("A copy of your rooms from the other version is in {}.", copy.display()));
    }
    let list_damaged = list.damaged > 0;
    let mut rooms: Vec<Arc<Room>> = list.rooms.into_iter().map(Arc::new).collect();
    if rooms.is_empty() {
        rooms.push(store.create_room("Room 1", None, false).map_err(words)?);
    }
    let (settings, costs, queues, unsent) = (store.settings(), store.costs(), queues(&store), unsent(&store));
    let (tell, events) = async_channel::unbounded();
    let heard = Heard::default();
    let hears = heard.clone();
    let listener = Arc::new(move |room: &str, event: Event| {
        if let Some(phones) = hears.get().and_then(Weak::upgrade) {
            phones.observe(room, &event);
        }
        // The window is gone when nobody hears this.
        let _ = tell.try_send((room.to_owned(), event));
    });
    let store = Arc::new(store);
    let keys = store.clone();
    let engine = Engine::new(store, brain, Arc::new(move |id| keys.api_key(id)), listener);
    engine.open_hub(Arc::new(crate::github_program()));
    Ok(Opened { engine, claim, events, heard, rooms, settings, costs, queues, unsent, damaged: list_damaged, notice: (!notice.is_empty()).then(|| notice.join(" ")) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_room_engine::Connected;
    use std::prelude::v1::test;

    #[test]
    fn starts_with_a_room_and_keeps_others_out() {
        let dir = tempfile::tempdir().unwrap();
        let first = open(dir.path(), Arc::new(Connected::default()), None).unwrap();
        assert_eq!((first.rooms.len(), first.rooms[0].name.as_str(), first.notice.as_deref()), (1, "Room 1", None));
        assert!(open(dir.path(), Arc::new(Connected::default()), None).is_err_and(|problem| problem.contains("Close it first")));
        drop(first);
        assert_eq!(open(dir.path(), Arc::new(Connected::default()), None).unwrap().rooms.len(), 1);
    }
}
