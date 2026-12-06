const { OptionType, definePlugin, definePluginSettings, stores, messages } = equicord;

const settings = definePluginSettings({
    sortByAffinity: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Whether to sort implicit relationships by their affinity to you.",
        restartNeeded: true,
    },
});

const scores = new Map<string, number>();

definePlugin({
    name: "ImplicitRelationships",
    description: "Shows your implicit relationships in the Friends tab.",
    tags: ["Friends", "Servers"],
    authors: [{ name: "Dolfies", id: "852892297661906993" }],
    settings,

    stop() {
        scores.clear();
    },

    gateway: {
        MESSAGE_CREATE(data: Record<string, any>) {
            const uid = data?.author?.id ? String(data.author.id) : "";
            const me = stores.me();
            if (!uid || (me?.id && uid === me.id)) return;
            const weight = data.guild_id ? 1 : 3;
            scores.set(uid, (scores.get(uid) ?? 0) + weight);
        },
    },

    commands: [
        {
            name: "affinity",
            description: "Show top implicit user affinities tracked from chat & DMs",
            execute(ctx) {
                const top = Array.from(scores.entries()).sort((a, b) => b[1] - a[1]).slice(0, 10);
                if (!top.length) {
                    messages.sendBotMessage(ctx.channelId, "No implicit relationship scores recorded yet.");
                    return { cancel: true };
                }
                const lines = top.map(([uid, score], i) => {
                    const u = stores.user(uid);
                    return `${i + 1}. ${u?.global_name || u?.username || uid} (score: ${score})`;
                });
                messages.sendBotMessage(ctx.channelId, `Top implicit affinities:\n${lines.join("\n")}`);
                return { cancel: true };
            },
        },
    ],
});
