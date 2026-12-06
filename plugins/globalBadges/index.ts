const { OptionType, definePlugin, definePluginSettings, badges, dataStore, messages, stores } = equicord;

const CACHE_KEY = "global-badges-cache";

const settings = definePluginSettings({
    apiUrl: {
        type: OptionType.STRING,
        description: "API to use",
        default: "https://badges.equicord.org/",
        restartNeeded: false,
    },
    apiUrlPermission: {
        type: OptionType.COMPONENT,
        description: "GlobalBadges API endpoint notice",
        render(): Equicord.UiNode {
            return {
                type: "notice",
                color: "info",
                text: `GlobalBadges queries ${settings.store.apiUrl || "https://badges.equicord.org/"} for cross-client mod badges.`,
            };
        },
    },
    showClientMods: {
        type: OptionType.COMPONENT,
        description: "Toggle badge providers",
        render(): Equicord.UiNode {
            return {
                type: "text",
                text: "Displays badges from Equicord, ReviewDB, Aliucord, Replugged, BetterDiscord, Bunny, Revenge, and other client mods.",
                color: "muted",
            };
        },
    },
    showCustom: { type: OptionType.BOOLEAN, description: "Show Custom Badges", default: true, restartNeeded: false, hidden: true },
    showNekocord: { type: OptionType.BOOLEAN, description: "Show Nekocord Badges", default: true, restartNeeded: false, hidden: true },
    showReviewDB: { type: OptionType.BOOLEAN, description: "Show ReviewDB Badges", default: true, restartNeeded: false, hidden: true },
    showAero: { type: OptionType.BOOLEAN, description: "Show Aero Badges", default: true, restartNeeded: false, hidden: true },
    showAliucord: { type: OptionType.BOOLEAN, description: "Show Aliucord Badges", default: true, restartNeeded: false, hidden: true },
    showRaincord: { type: OptionType.BOOLEAN, description: "Show Raincord Badges", default: true, restartNeeded: false, hidden: true },
    showVelocity: { type: OptionType.BOOLEAN, description: "Show Velocity Badges", default: true, restartNeeded: false, hidden: true },
    showEnmity: { type: OptionType.BOOLEAN, description: "Show Enmity Badges", default: true, restartNeeded: false, hidden: true },
    showPaicord: { type: OptionType.BOOLEAN, description: "Show Paicord Badges", default: true, restartNeeded: false, hidden: true },
    showBunny: { type: OptionType.BOOLEAN, description: "Show Bunny Badges", default: true, restartNeeded: false, hidden: true },
    showGooseMod: { type: OptionType.BOOLEAN, description: "Show GooseMod Badges", default: true, restartNeeded: false, hidden: true },
    showReplugged: { type: OptionType.BOOLEAN, description: "Show Replugged Badges", default: true, restartNeeded: false, hidden: true },
    showBetterDiscord: { type: OptionType.BOOLEAN, description: "Show BetterDiscord Badges", default: true, restartNeeded: false, hidden: true },
    showVendroidEnhanced: { type: OptionType.BOOLEAN, description: "Show Vendroid Enhanced Badges", default: true, restartNeeded: false, hidden: true },
    showRevenge: { type: OptionType.BOOLEAN, description: "Show Revenge Badges", default: true, restartNeeded: false, hidden: true },
    showReCord: { type: OptionType.BOOLEAN, description: "Show ReCord Badges", default: true, restartNeeded: false, hidden: true },
});

interface RemoteBadge {
    tooltip?: string;
    badge?: string;
    mod?: string;
}

const badgeCache = new Map<string, RemoteBadge[]>();
const registeredCleanups: (() => void)[] = [];

function registerUserBadges(userId: string, list: RemoteBadge[]): void {
    list.forEach((b, idx) => {
        if (!b?.badge) return;
        const id = `global-badge-${userId}-${idx}`;
        registeredCleanups.push(
            badges.add({
                id,
                description: b.tooltip || b.mod || "Global Badge",
                iconSrc: b.badge,
                userIds: [userId],
                position: badges.BadgePosition.END,
            }),
        );
    });
}

async function fetchUserBadges(userId: string): Promise<RemoteBadge[]> {
    if (badgeCache.has(userId)) return badgeCache.get(userId)!;
    const base = (settings.store.apiUrl || "https://badges.equicord.org/").replace(/\/+$/, "");
    try {
        const res = await fetch(`${base}/api/badges/${userId}`);
        if (res.ok) {
            const parsed = await res.json<Record<string, any>>();
            const flat: RemoteBadge[] = [];
            for (const [mod, entries] of Object.entries(parsed || {})) {
                if (Array.isArray(entries)) {
                    for (const item of entries) {
                        if (item && typeof item === "object") {
                            flat.push({ tooltip: item.tooltip, badge: item.badge, mod });
                        }
                    }
                }
            }
            badgeCache.set(userId, flat);
            registerUserBadges(userId, flat);
            await dataStore.set(CACHE_KEY, Object.fromEntries(badgeCache));
            return flat;
        }
    } catch {
        // Offline / unreachable
    }
    return [];
}

definePlugin({
    name: "GlobalBadges",
    description: "Adds global badges from other client mods",
    tags: ["Appearance"],
    authors: [
        { name: "HypedDomi", id: "354191516979429376" },
        { name: "wolfieeeeeeee", id: "347096063569559553" },
        { name: "thororen", id: "848339671629299742" },
        { name: "August (auggeeo)", id: "594864203102158859" },
    ],
    settings,

    async start() {
        const saved = await dataStore.get<Record<string, RemoteBadge[]>>(CACHE_KEY);
        if (saved && typeof saved === "object") {
            for (const [uid, list] of Object.entries(saved)) {
                if (Array.isArray(list)) {
                    badgeCache.set(uid, list);
                    registerUserBadges(uid, list);
                }
            }
        }
    },

    stop() {
        while (registeredCleanups.length) registeredCleanups.pop()?.();
        badgeCache.clear();
    },

    commands: [
        {
            name: "globalbadges",
            description: "Look up cached or remote GlobalBadges for a user",
            usage: "/globalbadges [userId]",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /globalbadges <userId>");
                    return { cancel: true };
                }
                const cached = badgeCache.get(userId);
                if (cached) {
                    const labels = cached.map(b => b.tooltip || b.mod || "Badge");
                    messages.sendBotMessage(
                        ctx.channelId,
                        labels.length ? `GlobalBadges for ${userId}: ${labels.join(", ")}` : `No GlobalBadges for ${userId}.`,
                    );
                    return { cancel: true };
                }
                void fetchUserBadges(userId).then(list => {
                    const labels = list.map(b => b.tooltip || b.mod || "Badge");
                    messages.sendBotMessage(
                        ctx.channelId,
                        labels.length ? `GlobalBadges for ${userId}: ${labels.join(", ")}` : `No GlobalBadges found for ${userId}.`,
                    );
                });
                return { cancel: true };
            },
        },
    ],
});
