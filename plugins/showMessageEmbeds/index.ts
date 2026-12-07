const { definePlugin, ui, stores, messages, RestAPI, native } = equicord;

const SUPPRESS_EMBEDS = 1 << 2;
let removeMenu: (() => void) | null = null;

async function unsuppressEmbeds(channelId: string, msgId: string): Promise<void> {
    const cached = stores.message(channelId, msgId);
    const flags = Number(cached?.flags ?? 0) & ~SUPPRESS_EMBEDS;
    await RestAPI.patch({
        url: `/channels/${channelId}/messages/${msgId}`,
        body: { flags },
    });
    messages.updateMessage(channelId, msgId, { flags });
}

definePlugin({
    name: "ShowMessageEmbeds",
    description: "Adds a context menu option to show embeds for links that don't have one",
    tags: ["Appearance", "Chat"],
    authors: [{ name: "Suffocate", id: "772601756776923187" }],

    start() {
        removeMenu = ui.contextMenus.add("message", {
            id: "vc-show-message-embeds",
            label: "Show Embeds",
            onClick(event) {
                if (!event.channelId || !event.messageId) {
                    native.showToast?.("ShowMessageEmbeds: select a message first.", "warning");
                    return;
                }
                void unsuppressEmbeds(event.channelId, event.messageId)
                    .then(() => {
                        native.showToast?.("ShowMessageEmbeds: embeds restored for message.", "success");
                    })
                    .catch(() => {
                        native.showToast?.("ShowMessageEmbeds: failed to restore embeds (check permissions).", "danger");
                    });
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },

    commands: [
        {
            name: "showembeds",
            description: "Un-suppress embeds on a message so Discord renders link previews",
            usage: "/showembeds <messageId>",
            execute(ctx) {
                const msgId = (ctx.args[0] || "").trim();
                if (!msgId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /showembeds <messageId>");
                    return { cancel: true };
                }
                void unsuppressEmbeds(ctx.channelId, msgId).catch(() => {
                    messages.sendBotMessage(ctx.channelId, `ShowMessageEmbeds: failed to update message ${msgId}.`);
                });
                return { cancel: true };
            },
        },
    ],
});
