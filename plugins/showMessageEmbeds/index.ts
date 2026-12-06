const { definePlugin, ui, stores, messages, RestAPI } = equicord;

const SUPPRESS_EMBEDS = 1 << 2;
let removeMenu: (() => void) | null = null;

definePlugin({
    name: "ShowMessageEmbeds",
    description: "Adds a context menu option to show embeds for links that don't have one",
    tags: ["Appearance", "Chat"],
    authors: [{ name: "Suffocate", id: "772601756776923187" }],

    start() {
        removeMenu = ui.contextMenus.add("message", {
            id: "vc-show-message-embeds",
            label: "Show Embeds",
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
                const cached = stores.message(ctx.channelId, msgId);
                const flags = Number(cached?.flags ?? 0) & ~SUPPRESS_EMBEDS;
                void RestAPI.patch({
                    url: `/channels/${ctx.channelId}/messages/${msgId}`,
                    body: { flags },
                }).catch(() => {
                    messages.sendBotMessage(ctx.channelId, `ShowMessageEmbeds: failed to update message ${msgId}.`);
                });
                return { cancel: true };
            },
        },
    ],
});
