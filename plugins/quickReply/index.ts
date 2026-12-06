const { OptionType, definePlugin, definePluginSettings, stores, messages, RestAPI } = equicord;

const MentionOptions = {
    DISABLED: 0,
    ENABLED: 1,
    NO_REPLY_MENTION_PLUGIN: 2,
} as const;

const settings = definePluginSettings({
    shouldMention: {
        type: OptionType.SELECT,
        description: "Ping reply by default",
        options: [
            { label: "Follow NoReplyMention plugin (if enabled)", value: MentionOptions.NO_REPLY_MENTION_PLUGIN, default: true },
            { label: "Enabled", value: MentionOptions.ENABLED },
            { label: "Disabled", value: MentionOptions.DISABLED },
        ],
    },
    ignoreBlockedAndIgnored: {
        type: OptionType.BOOLEAN,
        description: "Ignore messages by blocked/ignored users when navigating",
        default: true,
    },
});

definePlugin({
    name: "QuickReply",
    description: "Reply to (ctrl + up/down) and edit (ctrl + shift + up/down) messages via keybinds",
    tags: ["Chat", "Shortcuts"],
    authors: [
        { name: "fawn", id: "336678828233588736" },
        { name: "V", id: "343383572805058560" },
        { name: "pylix", id: "492949202121261067" },
    ],
    settings,

    commands: [
        {
            name: "qreply",
            description: "Quickly reply to the latest eligible message (or a specific message ID) in this channel",
            usage: "/qreply [messageId] <text>",
            execute(ctx) {
                let targetId = "";
                let bodyText = "";
                if (ctx.args.length >= 2 && /^\d{17,20}$/.test(ctx.args[0])) {
                    targetId = ctx.args[0];
                    bodyText = ctx.args.slice(1).join(" ").trim();
                } else {
                    bodyText = ctx.rawArgs.trim();
                    const blocked = new Set(stores.blocked().map(r => String(r?.id)));
                    const list = stores.messages(ctx.channelId, 50);
                    for (let i = list.length - 1; i >= 0; i--) {
                        const m = list[i];
                        if (!m?.id) continue;
                        if (settings.store.ignoreBlockedAndIgnored && blocked.has(String(m?.author?.id ?? ""))) continue;
                        targetId = String(m.id);
                        break;
                    }
                }
                if (!targetId || !bodyText) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /qreply [messageId] <reply text>");
                    return { cancel: true };
                }
                const repliedUser = Number(settings.store.shouldMention) === MentionOptions.ENABLED;
                void RestAPI.post({
                    url: `/channels/${ctx.channelId}/messages`,
                    body: {
                        content: bodyText,
                        message_reference: { message_id: targetId, channel_id: ctx.channelId },
                        allowed_mentions: { replied_user: repliedUser },
                    },
                }).catch(() => {
                    messages.sendBotMessage(ctx.channelId, "QuickReply: failed to send reply.");
                });
                return { cancel: true };
            },
        },
    ],
});
