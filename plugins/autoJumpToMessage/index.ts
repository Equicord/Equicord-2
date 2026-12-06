const { OptionType, definePlugin, definePluginSettings, stores, messages, native } = equicord;

const settings = definePluginSettings({
    onlyWhenUnfocused: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Only automatically jump to messages when Discord's window is unfocused.",
    },
});

let lastIncoming: { guildId: string | null; channelId: string; messageId: string; } | null = null;

definePlugin({
    name: "AutoJumpToMessage",
    description: "Automatically opens the channel from new messages.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "k304", id: "255004979637649408" }],
    settings,

    stop() {
        lastIncoming = null;
    },

    gateway: {
        MESSAGE_CREATE(data: Record<string, any>) {
            const me = stores.me();
            if (!data?.id || !data?.channel_id) return;
            if (me?.id && data.author?.id === me.id) return;
            lastIncoming = {
                guildId: data.guild_id ?? null,
                channelId: String(data.channel_id),
                messageId: String(data.id),
            };
        },
    },

    commands: [
        {
            name: "jumpunread",
            description: "Copy the jump link to the latest incoming message received",
            execute(ctx) {
                if (!lastIncoming) {
                    messages.sendBotMessage(ctx.channelId, "No new incoming message tracked yet.");
                    return { cancel: true };
                }
                const url = `https://discord.com/channels/${lastIncoming.guildId || "@me"}/${lastIncoming.channelId}/${lastIncoming.messageId}`;
                native.copyToClipboard?.(url);
                messages.sendBotMessage(ctx.channelId, `Latest incoming message: ${url}`);
                return { cancel: true };
            },
        },
    ],
});
