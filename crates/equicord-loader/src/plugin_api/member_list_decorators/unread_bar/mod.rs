//! Only a mounted list can report Phoenix's completed new-message count.
//! History sync also runs the pending selector, which is just one summand.
mod locate;
#[cfg(all(windows, target_arch = "x86_64"))]
mod native;

use serde_json::Value;

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) use native::{clear_account, forget, include, ingest, install};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Lease {
    account: u64,
    channel: u64,
    guild: Option<u64>,
    revision: u64,
}

impl Lease {
    fn affected(self, event: &str, data: &Value) -> bool {
        let id = |key: &str| data[key].as_str().and_then(|id| id.parse::<u64>().ok());
        let guild = |key: &str| self.guild.is_some() && self.guild == id(key);
        match event {
            "READY" | "RELATIONSHIP_ADD" | "RELATIONSHIP_UPDATE" | "RELATIONSHIP_REMOVE" => true,
            "MESSAGE_ACK" | "MESSAGE_CREATE" | "MESSAGE_UPDATE" | "MESSAGE_DELETE" | "MESSAGE_DELETE_BULK" => {
                id("channel_id") == Some(self.channel)
            }
            "CHANNEL_UNREAD_UPDATE" | "PASSIVE_UPDATE_V1" | "PASSIVE_UPDATE_V2" if guild("guild_id") => {
                let field = match event {
                    "CHANNEL_UNREAD_UPDATE" => "channel_unread_updates",
                    "PASSIVE_UPDATE_V1" => "channels",
                    _ => "updated_channels",
                };
                data[field].as_array().is_some_and(|updates| {
                    updates
                        .iter()
                        .any(|update| update["id"].as_str().and_then(|id| id.parse().ok()) == Some(self.channel))
                })
            }
            "GUILD_CREATE" | "GUILD_DELETE" | "GUILD_UPDATE" => guild("id"),
            "GUILD_MEMBERS_CHUNK"
            | "GUILD_MEMBER_UPDATE"
            | "GUILD_ROLE_CREATE"
            | "GUILD_ROLE_UPDATE"
            | "GUILD_ROLE_DELETE"
            | "THREAD_LIST_SYNC" => guild("guild_id"),
            "CHANNEL_CREATE" | "CHANNEL_UPDATE" | "CHANNEL_DELETE" => {
                id("id") == Some(self.channel) || guild("guild_id")
            }
            "THREAD_CREATE" | "THREAD_UPDATE" | "THREAD_DELETE" | "THREAD_MEMBER_UPDATE" | "THREAD_MEMBERS_UPDATE" => {
                id("id") == Some(self.channel)
            }
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Count {
    bounds: (u64, u64),
    count: u32,
    estimated: bool,
}

#[derive(Default)]
struct Slot {
    lease: Lease,
    value: Option<Count>,
}

impl Slot {
    fn begin(&mut self, account: u64, channel: u64, guild: Option<u64>) -> Lease {
        if (self.lease.account, self.lease.channel, self.lease.guild) != (account, channel, guild) {
            self.value = None;
        }
        self.lease = Lease {
            account,
            channel,
            guild,
            revision: self.lease.revision.wrapping_add(1),
        };
        self.lease
    }

    fn forget(&mut self) -> bool {
        self.lease = Lease {
            revision: self.lease.revision.wrapping_add(1),
            ..Lease::default()
        };
        self.value.take().is_some()
    }

    fn publish(&mut self, lease: Lease, value: Option<Count>) -> bool {
        if self.lease != lease || self.value == value {
            return false;
        }
        self.value = value;
        true
    }

    fn get(&self, account: u64, channel: u64, bounds: (u64, u64)) -> Option<Count> {
        self.value
            .filter(|item| self.lease.account == account && self.lease.channel == channel && item.bounds == bounds)
    }
}

#[derive(Clone, Copy)]
struct Frame {
    lease: Lease,
    boundary: Option<u64>,
    result: Option<(u32, bool)>,
}

impl Frame {
    // The entry snapshot bypasses the pending selector. It never sets a
    // boundary, even if the same channel still has its entry bar onscreen.
    fn finish(self, bounds: Option<(u64, u64)>) -> Option<Count> {
        let (acked, latest) = bounds?;
        let (count, estimated) = self.result?;
        (acked != 0 && self.boundary == Some(acked) && latest > acked && count != 0).then_some(Count {
            bounds: (acked, latest),
            count,
            estimated,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mounted_unread_rejects_frozen_bars_manual_ack_changes_and_missing_messages() {
        let mut slot = Slot::default();
        let lease = slot.begin(1, 11, Some(10));
        let mut frame = Frame {
            lease,
            boundary: None,
            result: Some((3, false)),
        };
        let bounds = (100, 103);
        assert_eq!(frame.finish(Some(bounds)), None);
        frame.boundary = Some(100);
        assert_eq!(frame.finish(None), None);
        assert_eq!(frame.finish(Some((99, 103))), None);
        assert_eq!(frame.finish(Some((100, 100))), None);
        let count = frame.finish(Some(bounds)).unwrap();
        assert!(slot.publish(frame.lease, Some(count)));
        assert!(!slot.publish(frame.lease, Some(count)));
        assert_eq!(slot.get(1, 11, bounds), Some(count));
        assert_eq!(slot.get(1, 11, (100, 104)), None);
        assert_eq!(slot.get(1, 11, (102, 103)), None);
        assert_eq!(slot.get(2, 11, bounds), None);
        assert!(slot.publish(frame.lease, None));
        assert_eq!(slot.get(1, 11, bounds), None);
    }

    #[test]
    fn mounted_unread_separates_panes_and_invalidates_detached_and_in_flight_results() {
        let mut main = Slot::default();
        let mut side = Slot::default();
        let first = main.begin(1, 11, Some(10));
        let other = side.begin(1, 12, None);
        let count = Count {
            bounds: (100, 102),
            count: 2,
            estimated: false,
        };
        assert!(main.publish(first, Some(count)));
        assert!(side.publish(
            other,
            Some(Count {
                estimated: true,
                ..count
            })
        ));
        assert!(!main.get(1, 11, count.bounds).unwrap().estimated);
        assert!(side.get(1, 12, count.bounds).unwrap().estimated);
        for (event, data) in [
            ("MESSAGE_ACK", json!({"channel_id":"11"})),
            ("MESSAGE_DELETE_BULK", json!({"channel_id":"11"})),
            (
                "PASSIVE_UPDATE_V2",
                json!({"guild_id":"10","updated_channels":[{"id":"11"}]}),
            ),
            ("GUILD_ROLE_UPDATE", json!({"guild_id":"10"})),
            ("GUILD_MEMBER_UPDATE", json!({"guild_id":"10","roles":[]})),
            ("GUILD_DELETE", json!({"id":"10"})),
            ("CHANNEL_UPDATE", json!({"guild_id":"10","id":"14"})),
            ("CHANNEL_DELETE", json!({"id":"11"})),
            ("THREAD_MEMBERS_UPDATE", json!({"id":"11"})),
        ] {
            assert!(first.affected(event, &data));
            assert!(!other.affected(event, &data));
        }
        for event in ["READY", "RELATIONSHIP_UPDATE"] {
            assert!(first.affected(event, &Value::Null));
            assert!(other.affected(event, &Value::Null));
        }
        assert!(main.forget());
        let remount = main.begin(1, 11, Some(10));
        assert_ne!(first, remount);
        assert!(!main.publish(first, Some(count)));
        assert!(side.get(1, 12, count.bounds).is_some());
        side.begin(1, 13, None);
        assert!(!side.publish(other, Some(count)));
        main.begin(2, 11, Some(10));
        assert!(!main.publish(remount, Some(count)));
    }
}
