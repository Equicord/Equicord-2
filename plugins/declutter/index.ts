const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    userProfileHeader: {
        type: OptionType.COMPONENT,
        description: "User Profile",
        render(): Equicord.UiNode { return { type: "heading", title: "User Profile" }; },
    },
    removeAvatarDecoration: { type: OptionType.BOOLEAN, description: "Remove avatar decorations. This is/will be disabled if Decor is enabled.", default: false, restartNeeded: true },
    removeNameplate: { type: OptionType.BOOLEAN, description: "Remove nameplates.", default: true, restartNeeded: true },
    removeProfileEffect: { type: OptionType.BOOLEAN, description: "Remove profile animation effects on open.", default: true, restartNeeded: true },
    removeProfileFrame: { type: OptionType.BOOLEAN, description: "Remove profile frames.", default: true, restartNeeded: true },
    removeClanTag: { type: OptionType.BOOLEAN, description: "Remove clan tags.", default: true, restartNeeded: true },
    removeDisplayNameStyles: { type: OptionType.BOOLEAN, description: "Remove animated/styled display names in the member list.", default: true, restartNeeded: true },
    alwaysShowUsername: { type: OptionType.BOOLEAN, description: "Always show username instead of status.", default: true, restartNeeded: true },
    accessibilityNotice: {
        type: OptionType.COMPONENT,
        description: "Accessibility notice",
        render(): Equicord.UiNode {
            return { type: "notice", color: "info", text: "Discord already has a built-in username style option in Accessibility settings." };
        },
    },
    friendsListHeader: {
        type: OptionType.COMPONENT,
        description: "Above Friends/DMs List",
        render(): Equicord.UiNode { return { type: "heading", title: "Above Friends/DMs List" }; },
    },
    removeShopAboveDms: { type: OptionType.BOOLEAN, description: "Remove shops above DMs list.", default: false, restartNeeded: true },
    removeQuestsAboveDms: { type: OptionType.BOOLEAN, description: "Remove quests above DMs list.", default: false, restartNeeded: true },
    removeLibraryAboveDms: { type: OptionType.BOOLEAN, description: "Remove library above DMs list.", default: false, restartNeeded: true },
    removeFamilyCenterAboveDms: { type: OptionType.BOOLEAN, description: "Remove family center above DMs list.", default: false, restartNeeded: true },
    miscHeader: {
        type: OptionType.COMPONENT,
        description: "Misc",
        render(): Equicord.UiNode { return { type: "heading", title: "Misc" }; },
    },
    removeServerBoostInfo: { type: OptionType.BOOLEAN, description: "Remove server boost info above channel list.", default: true, restartNeeded: true },
    removeBillingSettings: { type: OptionType.BOOLEAN, description: "Remove billing settings.", default: true, restartNeeded: true },
    removeGiftButton: { type: OptionType.BOOLEAN, description: "Remove gift button.", default: true, restartNeeded: true },
    removeUnavailableEmojiPicker: { type: OptionType.BOOLEAN, description: "Remove unavailable categories from the emoji picker.", default: true, restartNeeded: true },
    removeAudioMenus: { type: OptionType.BOOLEAN, description: "Remove menus next to mute and deafen buttons.", default: true, restartNeeded: true },
    removeButtonTooltips: { type: OptionType.BOOLEAN, description: "Remove button tooltips.", default: false, restartNeeded: true },
    removeAccountPopoutBadges: { type: OptionType.BOOLEAN, description: "Remove badges from the account popout.", default: false, restartNeeded: true },
    removeAccountPopoutOrbs: { type: OptionType.BOOLEAN, description: "Remove orbs from the account popout.", default: false, restartNeeded: true },
    removeInvisibleWarning: { type: OptionType.BOOLEAN, description: "Remove the invisible status warning from the account popout.", default: false, restartNeeded: true },
});

definePlugin({
    name: "Declutter",
    description: "Cleans up Discord by removing non-essential UI elements like profile effects, shop tabs, boosts, and more.",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "Leon135", id: "309275452231385088" },
        { name: "prism", id: "390884143749136386" },
        { name: "Kyuuhachi", id: "236588665420251137" },
        { name: "SomeAspy", id: "516750892372852754" },
    ],
    settings,
});
