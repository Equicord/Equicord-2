const { definePlugin, dataStore, ui, messages, native } = equicord;

const STORE_KEY = "HideAttachments_HiddenIds";
const hiddenIds = new Set<string>();
let removePopover: (() => void) | null = null;

function persist(): void {
    void dataStore.set(STORE_KEY, Array.from(hiddenIds));
}

function toggleHideMessageMedia(channelId: string, messageId: string): boolean {
    if (hiddenIds.has(messageId)) {
        hiddenIds.delete(messageId);
        persist();
        return false;
    }
    hiddenIds.add(messageId);
    persist();
    messages.updateMessage(channelId, messageId, { attachments: [], embeds: [] });
    return true;
}

definePlugin({
    name: "HideMedia",
    description: "Hide attachments and embeds for individual messages via hover button",
    tags: ["Chat", "Appearance"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "c0nnorgg", id: "1088882977985003620" },
    ],

    async start() {
        removePopover = ui.messagePopover.add("hide-media", {
            label: "Hide Media",
            onClick(event) {
                if (!event.channelId || !event.messageId) {
                    native.showToast?.("HideMedia: hover a message first or use /hidemedia <messageId>", "info");
                    return;
                }
                const hid = toggleHideMessageMedia(event.channelId, event.messageId);
                native.showToast?.(
                    hid
                        ? "HideMedia: hid attachments and embeds on message"
                        : "HideMedia: unhid media on message",
                    hid ? "success" : "info",
                );
            },
        });
        const saved = await dataStore.get<string[]>(STORE_KEY);
        if (Array.isArray(saved)) {
            for (const id of saved) {
                if (typeof id === "string") hiddenIds.add(id);
            }
        }
    },

    stop() {
        removePopover?.();
        removePopover = null;
        hiddenIds.clear();
    },

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (typeof data?.id === "string" && hiddenIds.has(data.id)) {
                return { ...data, attachments: [], embeds: [] };
            }
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            if (typeof data?.id === "string" && hiddenIds.has(data.id)) {
                return { ...data, attachments: [], embeds: [] };
            }
        },
    },

    commands: [
        {
            name: "hidemedia",
            description: "Toggle hiding attachments and embeds on a specific message ID",
            usage: "/hidemedia <messageId>",
            execute(ctx) {
                const msgId = (ctx.args[0] || "").trim();
                if (!msgId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /hidemedia <messageId>");
                    return { cancel: true };
                }
                const hid = toggleHideMessageMedia(ctx.channelId, msgId);
                messages.sendBotMessage(
                    ctx.channelId,
                    hid ? `Hid attachments and embeds for message ${msgId}.` : `Unhid media for message ${msgId}.`,
                );
                return { cancel: true };
            },
        },
    ],
});
