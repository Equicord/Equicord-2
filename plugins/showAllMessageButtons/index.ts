import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, RestAPI, messages, native } = equicord;

let running = false;
let removePinBtn: (() => void) | null = null;
let removeDeleteBtn: (() => void) | null = null;

function syncButtons(override?: { noShiftPin?: boolean; noShiftDelete?: boolean; }): void {
    if (!running) return;
    const noShiftPin = override?.noShiftPin ?? settings.store.noShiftPin;
    const noShiftDelete = override?.noShiftDelete ?? settings.store.noShiftDelete;

    if (noShiftPin && !removePinBtn) {
        removePinBtn = ui.messagePopover.add("show-all-message-buttons-pin", {
            icon: "icons/Pin.svg",
            tooltip: "Pin / Unpin Message (No Shift)",
            async onClick(event) {
                if (!event.channelId || !event.messageId) {
                    native.showToast?.("ShowAllMessageButtons: select a message first.", "warning");
                    return;
                }
                const msg = await getContextMessage(event);
                const isPinned = Boolean(msg?.pinned);
                const req = isPinned
                    ? RestAPI.del(`/channels/${event.channelId}/pins/${event.messageId}`)
                    : RestAPI.put(`/channels/${event.channelId}/pins/${event.messageId}`);
                void req
                    .then(() => {
                        messages.updateMessage(event.channelId!, event.messageId!, { pinned: !isPinned });
                        native.showToast?.(isPinned ? "Message unpinned." : "Message pinned.", "success");
                    })
                    .catch(() => native.showToast?.("ShowAllMessageButtons: failed to update pin status.", "danger"));
            },
        });
    } else if (!noShiftPin && removePinBtn) {
        removePinBtn();
        removePinBtn = null;
    }

    if (noShiftDelete && !removeDeleteBtn) {
        removeDeleteBtn = ui.messagePopover.add("show-all-message-buttons-delete", {
            icon: "icons/Trash.svg",
            color: "danger",
            tooltip: "Delete Message (No Shift)",
            onClick(event) {
                if (!event.channelId || !event.messageId) {
                    native.showToast?.("ShowAllMessageButtons: select a message first.", "warning");
                    return;
                }
                void RestAPI.del(`/channels/${event.channelId}/messages/${event.messageId}`)
                    .then(() => native.showToast?.("Message deleted.", "success"))
                    .catch(() => native.showToast?.("ShowAllMessageButtons: failed to delete message.", "danger"));
            },
        });
    } else if (!noShiftDelete && removeDeleteBtn) {
        removeDeleteBtn();
        removeDeleteBtn = null;
    }
}

const settings = definePluginSettings({
    noShiftDelete: {
        type: OptionType.BOOLEAN,
        description: "Remove requirement to hold shift for deleting a message.",
        default: true,
        onChange(value: boolean) {
            syncButtons({ noShiftDelete: value });
        },
    },
    noShiftPin: {
        type: OptionType.BOOLEAN,
        description: "Remove requirement to hold shift for pinning a message.",
        default: true,
        onChange(value: boolean) {
            syncButtons({ noShiftPin: value });
        },
    },
    noQuickReacts: {
        default: true,
        restartNeeded: true,
        type: OptionType.BOOLEAN,
        description: "Hide quick reacts. By default, showing the full menu hides quick react buttons.",
    },
});

definePlugin({
    name: "ShowAllMessageButtons",
    description: "Always show all message buttons no matter if you are holding the shift key or not.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "Nuckyz", id: "235834946571337729" }],
    settings,

    start() {
        running = true;
        syncButtons();
    },

    stop() {
        running = false;
        removePinBtn?.();
        removePinBtn = null;
        removeDeleteBtn?.();
        removeDeleteBtn = null;
    },
});
