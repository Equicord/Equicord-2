use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::str::FromStr;

pub const DISCORD_EPOCH: u64 = 1_420_070_400_000;
pub const TIMESTAMP_SHIFT: u32 = 22;

pub enum UserMarker {}
pub enum ChannelMarker {}
pub enum GuildMarker {}
pub enum MessageMarker {}

pub type UserId = Id<UserMarker>;
pub type ChannelId = Id<ChannelMarker>;
pub type GuildId = Id<GuildMarker>;
pub type MessageId = Id<MessageMarker>;

#[repr(transparent)]
pub struct Id<M> {
    value: u64,
    marker: PhantomData<fn(M) -> M>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseIdError {
    Empty,
    NotDecimal,
    TooLarge,
}

impl<M> Id<M> {
    pub const fn new(value: u64) -> Id<M> {
        Id {
            value,
            marker: PhantomData,
        }
    }

    pub const fn get(self) -> u64 {
        self.value
    }

    pub const fn millis_since_discord_epoch(self) -> u64 {
        self.value >> TIMESTAMP_SHIFT
    }

    pub const fn unix_millis(self) -> u64 {
        self.millis_since_discord_epoch() + DISCORD_EPOCH
    }
}

impl<M> Clone for Id<M> {
    fn clone(&self) -> Id<M> {
        *self
    }
}

impl<M> Copy for Id<M> {}

impl<M> PartialEq for Id<M> {
    fn eq(&self, other: &Id<M>) -> bool {
        self.value == other.value
    }
}

impl<M> Eq for Id<M> {}

impl<M> PartialOrd for Id<M> {
    fn partial_cmp(&self, other: &Id<M>) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<M> Ord for Id<M> {
    fn cmp(&self, other: &Id<M>) -> Ordering {
        self.value.cmp(&other.value)
    }
}

impl<M> Hash for Id<M> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.value.hash(state);
    }
}

impl<M> fmt::Debug for Id<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Id({})", self.value)
    }
}

impl<M> fmt::Display for Id<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.value, f)
    }
}

impl<M> FromStr for Id<M> {
    type Err = ParseIdError;

    fn from_str(text: &str) -> Result<Id<M>, ParseIdError> {
        if text.is_empty() {
            return Err(ParseIdError::Empty);
        }
        if !text.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(ParseIdError::NotDecimal);
        }
        text.parse().map(Id::new).map_err(|_| ParseIdError::TooLarge)
    }
}

impl fmt::Display for ParseIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ParseIdError::Empty => "the id is empty",
            ParseIdError::NotDecimal => "the id is not decimal digits",
            ParseIdError::TooLarge => "the id does not fit in 64 bits",
        })
    }
}

impl std::error::Error for ParseIdError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_reads_and_prints_the_decimal_text_discord_sends() {
        let owner: UserId = "390884143749136386".parse().unwrap();
        let other: UserId = "1".parse().unwrap();
        assert_eq!(owner.get(), 390884143749136386);
        assert_eq!(other.get(), 1);
        assert_ne!(owner, other);
        assert_eq!(owner.to_string(), "390884143749136386");
        assert_eq!(other.to_string(), "1");
        assert_eq!(UserId::new(u64::MAX).to_string(), "18446744073709551615");
    }

    #[test]
    fn each_malformed_id_is_refused_by_name() {
        assert_eq!("".parse::<UserId>(), Err(ParseIdError::Empty));
        assert_eq!("+1".parse::<UserId>(), Err(ParseIdError::NotDecimal));
        assert_eq!("-1".parse::<UserId>(), Err(ParseIdError::NotDecimal));
        assert_eq!(" 1".parse::<UserId>(), Err(ParseIdError::NotDecimal));
        assert_eq!("1a".parse::<UserId>(), Err(ParseIdError::NotDecimal));
        assert_eq!("18446744073709551616".parse::<UserId>(), Err(ParseIdError::TooLarge));
    }

    #[test]
    fn the_timestamp_comes_from_the_top_bits_after_the_discord_epoch() {
        let owner = UserId::new(390884143749136386);
        assert_eq!(owner.millis_since_discord_epoch(), 93194042146);
        assert_eq!(owner.unix_millis(), 1513264442146);
        assert_eq!(UserId::new(1).millis_since_discord_epoch(), 0);
        assert_eq!(UserId::new(1).unix_millis(), 1420070400000);
    }
}
