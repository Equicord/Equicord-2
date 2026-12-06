const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages } = equicord;

const CACHE_KEY = "Decor_usersCache";
let userDecorations: Record<string, string> = {};

const settings = definePluginSettings({
    changeDecoration: {
        type: OptionType.COMPONENT,
        description: "Manage your Decor avatar decoration",
        render(): Equicord.UiNode {
            const meId = stores.me()?.id || "";
            const current = meId ? userDecorations[meId] : undefined;
            return {
                type: "text",
                text: current
                    ? `Current Decor preset hash: ${current}`
                    : "Use /decor <userId> to look up avatar decorations from Decor.",
                color: "muted",
            };
        },
    },
    baseUrl: {
        type: OptionType.STRING,
        hidden: true,
        description: "Decor api url",
        default: "https://decor.fieryflames.dev",
    },
    agreedToGuidelines: {
        type: OptionType.BOOLEAN,
        description: "Agreed to guidelines",
        hidden: true,
        default: false,
    },
});

let removeSection: (() => void) | null = null;

async function fetchDecorUsers(ids: string[]): Promise<void> {
    if (!ids.length) return;
    const base = (settings.store.baseUrl || "https://decor.fieryflames.dev").replace(/\/+$/, "");
    try {
        const res = await fetch(`${base}/api/users?ids=${encodeURIComponent(JSON.stringify(ids))}`);
        if (res.ok) {
            const map = await res.json<Record<string, string | null>>();
            if (map && typeof map === "object") {
                for (const [uid, hash] of Object.entries(map)) {
                    if (typeof hash === "string" && hash) userDecorations[uid] = hash;
                }
                await dataStore.set(CACHE_KEY, userDecorations);
            }
        }
    } catch {
        // Offline / unreachable
    }
}

definePlugin({
    name: "Decor",
    description: "Create and use your own custom avatar decorations, or pick your favorite from the presets.",
    tags: ["Appearance", "Customisation"],
    authors: [{ name: "Fiery", id: "890228870559698955" }],
    settings,

    async start() {
        const saved = await dataStore.get<Record<string, string>>(CACHE_KEY);
        if (saved && typeof saved === "object") userDecorations = { ...saved };
        removeSection = ui.profileSections.add("decor-avatar-decoration", {
            label: "Decor Avatar Decoration",
        });
    },

    stop() {
        removeSection?.();
        removeSection = null;
    },

    commands: [
        {
            name: "decor",
            description: "Look up a user's Decor custom avatar decoration",
            usage: "/decor [userId]",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /decor <userId>");
                    return { cancel: true };
                }
                const hash = userDecorations[userId];
                if (hash) {
                    const cdn = `https://cdn.decor.fieryflames.dev/${hash}.png`;
                    messages.sendBotMessage(ctx.channelId, `Decor for ${userId}: ${cdn}`);
                    return { cancel: true };
                }
                void fetchDecorUsers([userId]).then(() => {
                    const found = userDecorations[userId];
                    messages.sendBotMessage(
                        ctx.channelId,
                        found ? `Decor for ${userId}: https://cdn.decor.fieryflames.dev/${found}.png` : `No Decor decoration for ${userId}.`,
                    );
                });
                return { cancel: true };
            },
        },
    ],
});
