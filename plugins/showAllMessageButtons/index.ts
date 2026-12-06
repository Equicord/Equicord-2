const { OptionType, definePlugin, definePluginSettings, ui } = equicord;

const settings = definePluginSettings({
    noShiftDelete: {
        type: OptionType.BOOLEAN,
        description: "Remove requirement to hold shift for deleting a message.",
        default: true,
    },
    noShiftPin: {
        type: OptionType.BOOLEAN,
        description: "Remove requirement to hold shift for pinning a message.",
        default: true,
    },
    noQuickReacts: {
        default: true,
        restartNeeded: true,
        type: OptionType.BOOLEAN,
        description: "Hide quick reacts. By default, showing the full menu hides quick react buttons.",
    },
});

let removeSlot: (() => void) | null = null;

definePlugin({
    name: "ShowAllMessageButtons",
    description: "Always show all message buttons no matter if you are holding the shift key or not.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "Nuckyz", id: "235834946571337729" }],
    settings,

    start() {
        removeSlot = ui.messagePopover.add("show-all-message-buttons", {
            label: "Show All Message Buttons",
            noShiftDelete: settings.store.noShiftDelete,
            noShiftPin: settings.store.noShiftPin,
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },
});
