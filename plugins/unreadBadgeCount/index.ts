const { OptionType, definePlugin, definePluginSettings, stores, messages } = equicord;

const settings = definePluginSettings({
    showOnMutedChannels: {
        description: "Show unread count on muted channels",
        type: OptionType.BOOLEAN,
        default: false,
    },
    notificationCountLimit: {
        description: "Show +99 instead of true amount",
        type: OptionType.BOOLEAN,
        default: false,
    },
});

const unreadCounts = new Map<string, number>();

definePlugin({
    name: "UnreadCountBadge",
    description: "Shows unread message count badges on channels in the channel list",
    tags: ["Appearance", "Customisation", "Servers"],
    authors: [{ name: "Joona", id: "297410829589020673" }],
    settings,

    stop() {
        unreadCounts.clear();
    },

    gateway: {
        MESSAGE_CREATE(data: Record<string, any>) {
            const cid = data?.channel_id ? String(data.channel_id) : "";
            const me = stores.me();
            if (!cid) return;
            if (me?.id && data?.author?.id === me.id) {
                unreadCounts.delete(cid);
                return;
            }
            unreadCounts.set(cid, (unreadCounts.get(cid) ?? 0) + 1);
        },
        MESSAGE_ACK(data: Record<string, any>) {
            const cid = data?.channel_id ? String(data.channel_id) : "";
            if (cid) unreadCounts.delete(cid);
        },
    },

    commands: [
        {
            name: "unreads",
            description: "List channels with unread message counts tracked in this session",
            execute(ctx) {
                if (unreadCounts.size === 0) {
                    messages.sendBotMessage(ctx.channelId, "No unread messages tracked.");
                    return { cancel: true };
                }
                const lines: string[] = [];
                for (const [cid, count] of unreadCounts.entries()) {
                    const ch = stores.channel(cid);
                    const badge = settings.store.notificationCountLimit && count > 99 ? "+99" : String(count);
                    lines.push(`• #${ch?.name || cid}: ${badge}`);
                }
                messages.sendBotMessage(ctx.channelId, `Unread channels:\n${lines.join("\n")}`);
                return { cancel: true };
            },
        },
    ],
});
