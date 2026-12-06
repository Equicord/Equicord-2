const { OptionType, definePlugin, definePluginSettings, dataStore, stores, messages } = equicord;

const STORE_KEY = "SortFriendRequests_receivedAt";
let receivedAt: Record<string, number> = {};

const settings = definePluginSettings({
    showDates: {
        type: OptionType.BOOLEAN,
        description: "Show dates on friend requests",
        default: false,
        restartNeeded: true,
    },
});

definePlugin({
    name: "SortFriends",
    description: "Sorts friend requests by date of receipt",
    tags: ["Friends", "Organisation"],
    authors: [
        { name: "Megumin", id: "545581357812678656" },
        { name: "gii", id: "156481332652802048" },
    ],
    settings,

    async start() {
        const saved = await dataStore.get<Record<string, number>>(STORE_KEY);
        if (saved && typeof saved === "object") receivedAt = { ...saved };
    },

    gateway: {
        RELATIONSHIP_ADD(data: Record<string, any>) {
            if (data?.id && (Number(data.type) === 3 || Number(data.type) === 4)) {
                const id = String(data.id);
                if (!receivedAt[id]) {
                    receivedAt[id] = Date.now();
                    void dataStore.set(STORE_KEY, receivedAt);
                }
            }
        },
        RELATIONSHIP_REMOVE(data: Record<string, any>) {
            if (data?.id && receivedAt[String(data.id)]) {
                delete receivedAt[String(data.id)];
                void dataStore.set(STORE_KEY, receivedAt);
            }
        },
    },

    commands: [
        {
            name: "pendingreqs",
            description: "List tracked pending friend requests sorted by most recently received",
            execute(ctx) {
                const entries = Object.entries(receivedAt).sort((a, b) => b[1] - a[1]);
                if (!entries.length) {
                    messages.sendBotMessage(ctx.channelId, "No tracked pending friend requests.");
                    return { cancel: true };
                }
                const lines = entries.slice(0, 15).map(([id, ts]) => {
                    const u = stores.user(id);
                    const name = u?.username || id;
                    const date = settings.store.showDates ? ` (${new Date(ts).toISOString().slice(0, 10)})` : "";
                    return `• ${name}${date}`;
                });
                messages.sendBotMessage(ctx.channelId, `Pending friend requests:\n${lines.join("\n")}`);
                return { cancel: true };
            },
        },
    ],
});
