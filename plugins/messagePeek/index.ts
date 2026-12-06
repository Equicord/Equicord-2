const { OptionType, definePlugin, definePluginSettings, stores, messages } = equicord;

const settings = definePluginSettings({
    hideMuted: {
        type: OptionType.BOOLEAN,
        description: "Hide message previews and timestamps for muted DMs and group chats.",
        default: false,
    },
});

const latestByChannel = new Map<string, { author: string; content: string; at: number; }>();

definePlugin({
    name: "MessagePeek",
    description: "Shows the last message preview and timestamp in the Direct Messages list.",
    tags: ["Appearance", "Chat"],
    authors: [
        { name: "prism", id: "390884143749136386" },
        { name: "justjxke", id: "852558183087472640" },
    ],
    settings,

    stop() {
        latestByChannel.clear();
    },

    gateway: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (!data?.channel_id) return;
            const author = data.author?.global_name || data.author?.username || "Unknown";
            const content = typeof data.content === "string" && data.content
                ? data.content
                : Array.isArray(data.attachments) && data.attachments.length
                    ? `[${data.attachments.length} attachment(s)]`
                    : "[embed/system]";
            latestByChannel.set(String(data.channel_id), { author, content, at: Date.now() });
        },
    },

    commands: [
        {
            name: "dmpeeks",
            description: "Preview the latest messages seen across DM channels",
            execute(ctx) {
                const lines: string[] = [];
                for (const [cid, info] of latestByChannel.entries()) {
                    const ch = stores.channel(cid);
                    if (ch?.guild_id) continue;
                    lines.push(`• ${info.author}: ${info.content.slice(0, 60)}`);
                }
                messages.sendBotMessage(
                    ctx.channelId,
                    lines.length ? `Recent DM previews:\n${lines.slice(0, 10).join("\n")}` : "No DM messages previewed yet.",
                );
                return { cancel: true };
            },
        },
    ],
});
