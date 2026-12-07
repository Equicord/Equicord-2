const { OptionType, definePlugin, definePluginSettings, ui, stores, RestAPI, native } = equicord;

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
            onClick(event) {
                if (event.channelId && event.messageId) {
                    const msg = stores.message(event.channelId, event.messageId);
                    const meId = stores.me()?.id;
                    const isOwn = Boolean(meId && msg?.author?.id === meId);
                    const isPinned = Boolean(msg?.pinned);
                    const preview = String(msg?.content || "(no text content)").slice(0, 120);
                    if (isOwn && settings.store.noShiftDelete) {
                        ui.modals.confirm({
                            title: "Quick Delete Message",
                            body: `Delete your message without holding Shift?\n\n"${preview}"`,
                            confirmText: "Delete",
                            onConfirm() {
                                void RestAPI.del(`/channels/${event.channelId}/messages/${event.messageId}`)
                                    .then(() => native.showToast?.("Message deleted.", "success"))
                                    .catch(() => native.showToast?.("ShowAllMessageButtons: failed to delete message.", "danger"));
                            },
                        });
                        return;
                    }
                    if (settings.store.noShiftPin) {
                        ui.modals.confirm({
                            title: isPinned ? "Quick Unpin Message" : "Quick Pin Message",
                            body: `${isPinned ? "Unpin" : "Pin"} this message without holding Shift?\n\n"${preview}"`,
                            confirmText: isPinned ? "Unpin" : "Pin",
                            onConfirm() {
                                const req = isPinned
                                    ? RestAPI.del(`/channels/${event.channelId}/pins/${event.messageId}`)
                                    : RestAPI.put(`/channels/${event.channelId}/pins/${event.messageId}`);
                                void req
                                    .then(() => native.showToast?.(isPinned ? "Message unpinned." : "Message pinned.", "success"))
                                    .catch(() => native.showToast?.("ShowAllMessageButtons: failed to update pin status.", "danger"));
                            },
                        });
                        return;
                    }
                }
                settings.store.noShiftDelete = !settings.store.noShiftDelete;
                settings.store.noShiftPin = settings.store.noShiftDelete;
                native.showToast?.(
                    `ShowAllMessageButtons: no-shift delete/pin ${settings.store.noShiftDelete ? "enabled" : "disabled"}.`,
                    "info",
                );
            },
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },
});
