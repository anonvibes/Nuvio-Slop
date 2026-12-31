//! The PartyChatTest.kt cases with no test of their own in party_chat.rs (row grouping and time labels are the
//! screens').

use super::*;

fn message(id: Option<i64>, key: &str, status: PartyChatStatus) -> PartyChatMessage {
    PartyChatMessage {
        key: key.into(),
        id,
        member_id: "a".into(),
        name: "a".into(),
        avatar_url: None,
        avatar_color: None,
        body: "text".into(),
        sent_at: 0,
        mine: id.is_none(),
        client_id: None,
        status,
    }
}

fn sent(id: i64) -> PartyChatMessage {
    message(Some(id), &format!("id:{id}"), PartyChatStatus::Sent)
}

#[test]
fn duplicates_are_ignored() {
    let result = merge_party_chat(&[sent(1), sent(2)], &[sent(2), sent(1)], false, 200);
    assert_eq!(result.messages.iter().map(|m| m.id).collect::<Vec<_>>(), [Some(1), Some(2)]);
    assert!(result.added.is_empty());
}

#[test]
fn pending_and_failed_messages_stay_at_the_bottom() {
    let current = [sent(1), message(None, "localAAAA0001", PartyChatStatus::Failed)];
    let result = merge_party_chat(&current, &[sent(2)], false, 200);
    let keys: Vec<&str> = result.messages.iter().map(|m| m.key.as_str()).collect();
    assert_eq!(keys, ["id:1", "id:2", "localAAAA0001"]);
}

#[test]
fn confirmed_own_message_keeps_its_text() {
    let body = "\u{627}\u{644}\u{62d}\u{644}\u{642}\u{647} 1125 \u{645}\u{646} one piece";
    let mut local = message(None, "localAAAA0001", PartyChatStatus::Sending);
    local.body = body.into();
    let mut confirmed = sent(2);
    confirmed.mine = true;
    confirmed.client_id = Some("localAAAA0001".into());
    confirmed.body = body.into();

    let result = merge_party_chat(&[sent(1), local], &[confirmed], false, 200);

    let last = result.messages.last().unwrap();
    assert_eq!((last.id, last.status, last.body.as_str()), (Some(2), PartyChatStatus::Sent, body));
}
