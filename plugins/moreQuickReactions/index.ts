const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, RestAPI } = equicord;

const settings = definePluginSettings({
    reactionCount: {
        description: "Number of reactions (0-42)",
        type: OptionType.NUMBER,
        restartNeeded: true,
        default: 5,
    },
    frequentEmojis: {
        description: "Use frequently used emojis instead of favorite emojis",
        type: OptionType.BOOLEAN,
        restartNeeded: true,
        default: true,
    },
    rows: {
        description: "Rows of quick reactions to display",
        type: OptionType.SLIDER,
        default: 2,
        markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
    },
    columns: {
        description: "Columns of quick reactions to display",
        type: OptionType.SLIDER,
        default: 4,
        markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
    },
    compactMode: {
        description: "Scales the buttons to 75% of their original scale, whilst increasing the inner emoji to 125% scale. Emojis will be 93.75% of the original size. Recommended to have a minimum of 5 columns",
        type: OptionType.BOOLEAN,
        default: false,
    },
    scroll: {
        description: "Enable scrolling the list of emojis",
        type: OptionType.BOOLEAN,
        default: true,
    },
});

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "MoreQuickReactions",
    description: "Improves the quick react buttons in the message context menu.",
    tags: ["Emotes", "Reactions", "Customisation", "Shortcuts"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Sqaaakoi", id: "259558259491340288" },
        { name: "i am me", id: "984392761929256980" },
    ],
    settings,

    start() {
        removeMenu = ui.contextMenus.add("message", {
            id: "vc-more-quick-reactions",
            label: "Quick Reactions",
            reactionCount: settings.store.reactionCount,
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },

    commands: [
        {
            name: "qreact",
            description: "Quickly add one or more reactions to a message",
            usage: "/qreact <messageId> <emoji...>",
            execute(ctx) {
                const msgId = ctx.args[0] || stores.messages(ctx.channelId, 1)[0]?.id;
                const emojis = ctx.args.slice(1);
                if (!msgId || emojis.length === 0) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /qreact <messageId> <emoji1> [emoji2...]");
                    return { cancel: true };
                }
                for (const em of emojis.slice(0, Math.max(1, Number(settings.store.reactionCount) || 5))) {
                    const clean = em.replace(/^<a?:([^:>]+):(\d+)>$/, "$1:$2");
                    void RestAPI.put(`/channels/${ctx.channelId}/messages/${msgId}/reactions/${encodeURIComponent(clean)}/@me`);
                }
                return { cancel: true };
            },
        },
    ],
});
