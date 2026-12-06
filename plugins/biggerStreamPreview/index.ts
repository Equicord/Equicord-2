const { definePlugin, ui, stores, messages } = equicord;

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "BiggerStreamPreview",
    description: "This plugin allows you to enlarge stream previews",
    tags: ["Media", "Appearance"],
    authors: [{ name: "phil", id: "305288513941667851" }],

    start() {
        removeMenu = ui.contextMenus.add("user-context", {
            id: "vc-bigger-stream-preview",
            label: "View Stream Preview",
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },

    commands: [
        {
            name: "streampreview",
            description: "Check whether a user is currently streaming in a tracked voice channel",
            usage: "/streampreview <userId>",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                const vs = userId ? stores.voiceState(userId) : undefined;
                if (!vs?.channel_id || !vs.self_stream) {
                    messages.sendBotMessage(ctx.channelId, `User ${userId || "?"} is not currently streaming.`);
                } else {
                    messages.sendBotMessage(ctx.channelId, `User ${userId} is live streaming in <#${vs.channel_id}>.`);
                }
                return { cancel: true };
            },
        },
    ],
});
