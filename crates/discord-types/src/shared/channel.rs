wire_enum!(ChannelType(u8), UnknownChannelType, "channel type" {
    GroupDm = 3,
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_types_are_their_wire_values() {
        assert_eq!(ChannelType::try_from(3), Ok(ChannelType::GroupDm));
        assert_eq!(u8::from(ChannelType::GroupDm), 3);
    }

    #[test]
    fn an_unknown_channel_type_is_named_with_its_value() {
        assert_eq!(ChannelType::try_from(1), Err(UnknownChannelType(1)));
        assert_eq!(UnknownChannelType(1).to_string(), "unknown channel type 1");
    }
}
