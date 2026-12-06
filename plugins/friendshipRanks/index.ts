const { OptionType, definePlugin, definePluginSettings, badges, stores, ui, messages } = equicord;

const settings = definePluginSettings({
    showFriendsInChat: {
        type: OptionType.BOOLEAN,
        description: "Show a friend icon on messages from friends.",
        default: false,
    },
});

const RANKS: { minDays: number; title: string; }[] = [
    { minDays: 1825, title: "Royal (5+ years)" },
    { minDays: 1095, title: "Besties (3+ years)" },
    { minDays: 730, title: "BFF (2+ years)" },
    { minDays: 365, title: "Star (1+ year)" },
    { minDays: 180, title: "Close Friend (6+ months)" },
    { minDays: 90, title: "Pal (3+ months)" },
    { minDays: 30, title: "Buddy (1+ month)" },
    { minDays: 0, title: "Sprout (Friend)" },
];

function computeRank(sinceIso?: string): { title: string; days: number; } {
    if (!sinceIso) return { title: "Sprout (Friend)", days: 0 };
    const ts = Date.parse(sinceIso);
    if (!Number.isFinite(ts)) return { title: "Sprout (Friend)", days: 0 };
    const days = Math.max(0, Math.floor((Date.now() - ts) / 86_400_000));
    const tier = RANKS.find(r => days >= r.minDays) ?? RANKS[RANKS.length - 1];
    return { title: tier.title, days };
}

const cleanups: (() => void)[] = [];

function syncFriendBadges(): void {
    while (cleanups.length) cleanups.pop()?.();
    for (const rel of stores.friends()) {
        if (!rel?.id) continue;
        const { title, days } = computeRank(rel.since);
        cleanups.push(
            badges.add({
                id: `friendship-rank-${rel.id}`,
                description: `Friendship Rank: ${title} (${days}d)`,
                userIds: [String(rel.id)],
                position: badges.BadgePosition.END,
            }),
        );
    }
    if (settings.store.showFriendsInChat) {
        cleanups.push(ui.messageDecorations.add("friendship-rank-icon", { label: "Friend Icon" }));
    }
}

definePlugin({
    name: "FriendshipRanks",
    description: "Adds badges showcasing how long you have been friends with a user for",
    tags: ["Friends"],
    authors: [
        { name: "Samwich", id: "976176454511509554" },
        { name: "luca.beyer", id: "405090676771127317" },
    ],
    settings,

    start() {
        syncFriendBadges();
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    gateway: {
        READY() {
            syncFriendBadges();
        },
        RELATIONSHIP_ADD() {
            syncFriendBadges();
        },
        RELATIONSHIP_REMOVE() {
            syncFriendBadges();
        },
    },

    commands: [
        {
            name: "friendrank",
            description: "Check your Friendship Rank with a friend",
            usage: "/friendrank <userId>",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || "";
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /friendrank <userId>");
                    return { cancel: true };
                }
                const rel = stores.relationship(userId);
                if (!rel || rel.type !== 1) {
                    messages.sendBotMessage(ctx.channelId, `User ${userId} is not in your friends list.`);
                    return { cancel: true };
                }
                const { title, days } = computeRank(rel.since);
                messages.sendBotMessage(ctx.channelId, `Friendship Rank with ${userId}: ${title} (${days} days).`);
                return { cancel: true };
            },
        },
    ],
});
