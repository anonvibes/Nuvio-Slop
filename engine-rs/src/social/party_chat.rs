//! Kotlin features/party/PartyChat.kt.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use parking_lot::Mutex;
use rand::Rng;
use serde_json::Value;

use crate::core::{log, Core, StateFlow};

use super::party_api;
use super::party_models::*;

pub const MAX_LENGTH: usize = 500;
const HISTORY_LIMIT: usize = 100;
const MESSAGE_LIMIT: usize = 200;
const CLIENT_ID_LENGTH: usize = 20;
const CLIENT_ID_ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PartyChatStatus {
    #[default]
    Sent,
    Sending,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PartyChatMessage {
    pub key: String,
    pub id: Option<i64>,
    pub member_id: String,
    pub name: String,
    pub avatar_url: Option<String>,
    pub avatar_color: Option<String>,
    pub body: String,
    pub sent_at: i64,
    pub mine: bool,
    pub client_id: Option<String>,
    pub status: PartyChatStatus,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PartyChatRoom {
    pub party_id: String,
    pub member_id: String,
    pub members: Vec<PartyMember>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PartyChatMerge {
    pub messages: Vec<PartyChatMessage>,
    pub added: Vec<PartyChatMessage>,
}

#[derive(Default)]
struct ChatState {
    room: Option<PartyChatRoom>,
    own_member_ids: HashSet<String>,
    loaded: bool,
    open: bool,
}

/// Kotlin `object PartyChat`.
pub struct PartyChat {
    core: Arc<Core>,
    pub messages: StateFlow<Vec<PartyChatMessage>>,
    pub unread: StateFlow<i32>,
    state: Mutex<ChatState>,
    sync_lock: tokio::sync::Mutex<()>,
}

impl PartyChat {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            messages: StateFlow::new(Vec::new()),
            unread: StateFlow::new(0),
            state: Mutex::new(ChatState::default()),
            sync_lock: tokio::sync::Mutex::new(()),
        }
    }

    pub fn set_open(&self, value: bool) {
        self.state.lock().open = value;
        if value {
            self.unread.set(0);
        }
    }

    pub fn send(&self, text: &str) {
        let body = take_utf16(text.trim(), MAX_LENGTH);
        if body.is_empty() {
            return;
        }
        let Some(room) = self.state.lock().room.clone() else { return };
        let me = room.members.iter().find(|m| m.id == room.member_id);
        let client_id = new_client_id();
        let message = PartyChatMessage {
            key: client_id.clone(),
            id: None,
            member_id: room.member_id.clone(),
            name: me.map(|m| m.display_name.clone()).unwrap_or_default(),
            avatar_url: me.and_then(|m| m.avatar_url.clone()),
            avatar_color: me.and_then(|m| m.avatar_color.clone()),
            body,
            sent_at: self.core.app().social.party_repository.now_ms(),
            mine: true,
            client_id: Some(client_id),
            status: PartyChatStatus::Sending,
        };
        self.messages.modify(|list| list.push(message.clone()));
        let app = self.core.app();
        tokio::spawn(async move { app.social.party_chat.deliver(&room.party_id, message).await });
    }

    pub fn retry(&self, key: &str) {
        let Some(target) = self.room_id() else { return };
        let message = self
            .messages
            .with(|list| list.iter().find(|m| m.key == key && m.status == PartyChatStatus::Failed).cloned());
        let Some(message) = message else { return };
        self.set_status(key, PartyChatStatus::Sending);
        let app = self.core.app();
        tokio::spawn(async move { app.social.party_chat.deliver(&target, message).await });
    }

    pub(crate) fn start(&self, next: PartyChatRoom) {
        if self.room_id().as_deref() != Some(next.party_id.as_str()) {
            self.stop();
        }
        {
            let mut state = self.state.lock();
            state.own_member_ids.insert(next.member_id.clone());
            state.room = Some(next);
        }
        let app = self.core.app();
        tokio::spawn(async move { app.social.party_chat.sync().await });
    }

    pub(crate) fn stop(&self) {
        {
            let mut state = self.state.lock();
            state.room = None;
            state.own_member_ids.clear();
            state.loaded = false;
        }
        self.messages.set(Vec::new());
        self.unread.set(0);
    }

    pub(crate) fn refresh(&self) {
        let app = self.core.app();
        tokio::spawn(async move {
            let chat = &app.social.party_chat;
            chat.sync().await;
            let Some(target) = chat.room_id() else { return };
            let failed: Vec<PartyChatMessage> = chat
                .messages
                .with(|list| list.iter().filter(|m| m.status == PartyChatStatus::Failed).cloned().collect());
            for message in failed {
                chat.set_status(&message.key, PartyChatStatus::Sending);
                chat.deliver(&target, message).await;
            }
        });
    }

    pub(crate) fn receive(&self, payload: &Value) {
        if self.room_id().is_none() {
            return;
        }
        let Ok(message) = serde_json::from_value::<PartyChatPayload>(payload.clone()) else { return };
        self.apply(vec![message], false, true);
    }

    fn room_id(&self) -> Option<String> {
        self.state.lock().room.as_ref().map(|r| r.party_id.clone())
    }

    fn device_id(&self) -> String {
        self.core.app().account.sync_client_identity.current_client_id()
    }

    async fn sync(&self) {
        let _guard = self.sync_lock.lock().await;
        let Some(target) = self.room_id() else { return };
        let loaded = self.state.lock().loaded;
        let after = if loaded { self.messages.with(|list| list.iter().rev().find_map(|m| m.id)) } else { None };
        let history = match party_api::list_messages(&self.core, &target, &self.device_id(), after).await {
            Ok(history) => history,
            Err(_) => {
                log::line("PartyChat", "Chat history failed");
                return;
            }
        };
        if self.room_id().as_deref() != Some(target.as_str()) || history.error.is_some() {
            return;
        }
        let first_load = {
            let mut state = self.state.lock();
            let first = !state.loaded;
            state.loaded = true;
            first
        };
        let replace_older = after.is_some() && history.messages.len() >= HISTORY_LIMIT;
        self.apply(history.messages, replace_older, !first_load);
    }

    async fn deliver(&self, target: &str, message: PartyChatMessage) {
        let result =
            party_api::send_message(&self.core, target, &self.device_id(), &message.body, &message.key).await;
        if result.is_err() {
            log::line("PartyChat", "Chat message failed");
        }
        if self.room_id().as_deref() != Some(target) {
            return;
        }
        match result.ok().and_then(|r| r.message) {
            Some(sent) => self.apply(vec![sent], false, false),
            None => self.set_status(&message.key, PartyChatStatus::Failed),
        }
    }

    fn apply(&self, payloads: Vec<PartyChatPayload>, replace_older: bool, notify: bool) {
        let (own, open) = {
            let state = self.state.lock();
            (state.own_member_ids.clone(), state.open)
        };
        let incoming: Vec<PartyChatMessage> = payloads
            .into_iter()
            .map(|p| PartyChatMessage {
                key: format!("id:{}", p.id),
                id: Some(p.id),
                mine: p.mine || own.contains(&p.member_id),
                member_id: p.member_id,
                name: p.name,
                avatar_url: p.avatar_url,
                avatar_color: p.avatar_color,
                body: p.body,
                sent_at: p.sent_at,
                client_id: p.client_id,
                status: PartyChatStatus::Sent,
            })
            .collect();
        let mut added = Vec::new();
        self.messages.modify(|list| {
            let result = merge_party_chat(list, &incoming, replace_older, MESSAGE_LIMIT);
            *list = result.messages;
            added = result.added;
        });
        if !notify || open {
            return;
        }
        let from_others = added.iter().filter(|m| !m.mine).count() as i32;
        if from_others > 0 {
            self.unread.modify(|n| *n += from_others);
        }
    }

    fn set_status(&self, key: &str, status: PartyChatStatus) {
        self.messages.modify(|list| {
            for message in list.iter_mut().filter(|m| m.key == key && m.id.is_none()) {
                message.status = status;
            }
        });
    }
}

/// Kotlin `String.take(n)` (UTF-16 units; never leaves half a surrogate pair).
fn take_utf16(text: &str, max: usize) -> String {
    let mut used = 0;
    text.chars()
        .take_while(|c| {
            used += c.len_utf16();
            used <= max
        })
        .collect()
}

fn new_client_id() -> String {
    let mut rng = rand::thread_rng();
    (0..CLIENT_ID_LENGTH).map(|_| CLIENT_ID_ALPHABET[rng.gen_range(0..CLIENT_ID_ALPHABET.len())] as char).collect()
}

pub fn merge_party_chat(
    current: &[PartyChatMessage],
    incoming: &[PartyChatMessage],
    replace_older: bool,
    limit: usize,
) -> PartyChatMerge {
    let oldest_incoming = incoming.iter().filter_map(|m| m.id).min();
    let base: Vec<&PartyChatMessage> = match oldest_incoming.filter(|_| replace_older) {
        Some(oldest) => current.iter().filter(|m| m.id.is_none_or(|id| id >= oldest)).collect(),
        None => current.iter().collect(),
    };
    let mut confirmed: BTreeMap<i64, PartyChatMessage> =
        base.iter().filter_map(|m| m.id.map(|id| (id, (*m).clone()))).collect();
    let mut pending: Vec<PartyChatMessage> = base.iter().filter(|m| m.id.is_none()).map(|m| (*m).clone()).collect();
    let mut added = Vec::new();
    let mut sorted: Vec<&PartyChatMessage> = incoming.iter().collect();
    sorted.sort_by_key(|m| m.id);
    for message in sorted {
        let Some(id) = message.id else { continue };
        if confirmed.contains_key(&id) {
            continue;
        }
        let local = message
            .client_id
            .as_ref()
            .filter(|_| message.mine)
            .and_then(|client_id| pending.iter().position(|p| &p.key == client_id));
        match local {
            Some(index) => {
                let local = pending.remove(index);
                confirmed.insert(id, PartyChatMessage { key: local.key, ..message.clone() });
            }
            None => {
                confirmed.insert(id, message.clone());
                added.push(message.clone());
            }
        }
    }
    let mut messages: Vec<PartyChatMessage> = confirmed.into_values().chain(pending).collect();
    if messages.len() > limit {
        messages.drain(..messages.len() - limit);
    }
    PartyChatMerge { messages, added }
}
