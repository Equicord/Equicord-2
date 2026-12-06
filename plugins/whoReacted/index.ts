const { OptionType, definePlugin, definePluginSettings, stores, messages, RestAPI } = equicord;

const settings = definePluginSettings({
    clickableAvatars: {
        description: "While this is enabled, clicking a reacting user's avatar will open their profile instead of adding the reaction",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
});

const MAX_CACHE = 500;
const reactionUsers = new Map<string, Set<string>>();

function emojiKey(emoji: any): string {
    if (!emoji) return "";
    return emoji.id ? `${emoji.name}:${emoji.id}` : String(emoji.name ?? "");
}

function cacheKey(channelId: string, messageId: string, emoji: string): string {
    return `${channelId}:${messageId}:${emoji}`;
}

function recordReaction(channelId: string, messageId: string, emoji: string, userId: string): void {
    const key = cacheKey(channelId, messageId, emoji);
    let set = reactionUsers.get(key);
    if (!set) {
        if (reactionUsers.size >= MAX_CACHE) {
            const oldest = reactionUsers.keys().next().value;
            if (oldest) reactionUsers.delete(oldest);
        }
        set = new Set();
        reactionUsers.set(key, set);
    }
    set.add(userId);
}

function removeReaction(channelId: string, messageId: string, emoji: string, userId: string): void {
    const key = cacheKey(channelId, messageId, emoji);
    const set = reactionUsers.get(key);
    if (!set) return;
    set.delete(userId);
    if (set.size === 0) reactionUsers.delete(key);
}

function formatUserName(userId: string): string {
    const u = stores.user(userId);
    if (u?.global_name) return `${u.global_name} (${u.username})`;
    if (u?.username) return String(u.username);
    return `<@${userId}>`;
}

definePlugin({
    name: "WhoReacted",
    description: "Renders the avatars of users who reacted to a message",
    tags: ["Reactions", "Chat", "Appearance"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Kanna", id: "317728561106518019" },
        { name: "newwares", id: "421405303951851520" },
        { name: "paige", id: "1375697625864601650" },
    ],
    settings,

    stop() {
        reactionUsers.clear();
    },

    gateway: {
        MESSAGE_REACTION_ADD(data: Record<string, any>) {
            if (!data?.channel_id || !data?.message_id || !data?.user_id || !data?.emoji) return;
            recordReaction(String(data.channel_id), String(data.message_id), emojiKey(data.emoji), String(data.user_id));
        },
        MESSAGE_REACTION_REMOVE(data: Record<string, any>) {
            if (!data?.channel_id || !data?.message_id || !data?.user_id || !data?.emoji) return;
            removeReaction(String(data.channel_id), String(data.message_id), emojiKey(data.emoji), String(data.user_id));
        },
        MESSAGE_REACTION_REMOVE_ALL(data: Record<string, any>) {
            if (!data?.channel_id || !data?.message_id) return;
            const prefix = `${data.channel_id}:${data.message_id}:`;
            for (const key of Array.from(reactionUsers.keys())) {
                if (key.startsWith(prefix)) reactionUsers.delete(key);
            }
        },
    },

    commands: [
        {
            name: "whoreacted",
            description: "List users who reacted to a message in this channel",
            usage: "/whoreacted <messageId> [emoji]",
            execute(ctx) {
                const [msgId, filterEmoji] = ctx.args;
                if (!msgId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /whoreacted <messageId> [emoji]");
                    return { cancel: true };
                }
                const prefix = `${ctx.channelId}:${msgId}:`;
                const lines: string[] = [];
                for (const [key, users] of reactionUsers.entries()) {
                    if (!key.startsWith(prefix)) continue;
                    const em = key.slice(prefix.length);
                    if (filterEmoji && em !== filterEmoji) continue;
                    const names = Array.from(users).map(formatUserName).join(", ");
                    lines.push(`${em}: ${names}`);
                }
                if (lines.length > 0) {
                    messages.sendBotMessage(ctx.channelId, lines.join("\n"));
                } else if (filterEmoji) {
                    void RestAPI.get<any[]>(`/channels/${ctx.channelId}/messages/${msgId}/reactions/${encodeURIComponent(filterEmoji)}`)
                        .then(res => {
                            const list = Array.isArray(res.body) ? res.body : [];
                            const names = list.map(u => u?.global_name || u?.username || u?.id).filter(Boolean);
                            messages.sendBotMessage(
                                ctx.channelId,
                                names.length ? `${filterEmoji}: ${names.join(", ")}` : `No reactors found for ${filterEmoji}.`,
                            );
                        })
                        .catch(() => {
                            messages.sendBotMessage(ctx.channelId, `No tracked reactions found for message ${msgId}.`);
                        });
                } else {
                    messages.sendBotMessage(ctx.channelId, `No tracked reactions found for message ${msgId}.`);
                }
                return { cancel: true };
            },
        },
    ],
});
