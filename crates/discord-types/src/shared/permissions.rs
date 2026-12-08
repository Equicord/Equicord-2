use std::fmt;
use std::ops::BitOr;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct Permissions(u64);

impl Permissions {
    pub const fn empty() -> Permissions {
        Permissions(0)
    }

    pub const fn from_bits_retain(bits: u64) -> Permissions {
        Permissions(bits)
    }

    pub const fn bits(self) -> u64 {
        self.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl BitOr for Permissions {
    type Output = Permissions;

    fn bitor(self, other: Permissions) -> Permissions {
        Permissions(self.0 | other.0)
    }
}

impl fmt::Display for Permissions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissions_go_on_the_wire_as_decimal_text() {
        assert_eq!(Permissions::empty().to_string(), "0");
        assert!(Permissions::empty().is_empty());
        let both = Permissions::from_bits_retain(1 << 40) | Permissions::from_bits_retain(8);
        assert_eq!(both.bits(), 1099511627784);
        assert_eq!(both.to_string(), "1099511627784");
    }
}
