const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages, native } = equicord;

const DEFAULT_BASE_URL = "https://decor.fieryflames.dev";
const DEFAULT_CDN_URL = "https://ugc.decor.fieryflames.dev";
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
        default: DEFAULT_BASE_URL,
    },
    agreedToGuidelines: {
        type: OptionType.BOOLEAN,
        description: "Agreed to guidelines",
        hidden: true,
        default: false,
    },
});

let removeSection: (() => void) | null = null;
let cdnUrl = DEFAULT_CDN_URL;

function decorateUrl(hash: string): string {
    return `${cdnUrl}/${encodeURIComponent(hash)}.png`;
}

async function loadConfig(): Promise<void> {
    try {
        const response = await fetch(`${baseUrl()}/api/config`);
        if (!response.ok) return;
        const config = await response.json<{ CDN_URL?: string }>();
        if (config.CDN_URL && /^https:\/\//i.test(config.CDN_URL)) {
            cdnUrl = config.CDN_URL.replace(/\/+$/, "");
        }
    } catch {
        // Retain the default CDN when offline.
    }
}

function baseUrl(): string {
    return (settings.store.baseUrl || DEFAULT_BASE_URL).replace(/\/+$/, "");
}

async function fetchDecorUsers(ids: string[]): Promise<void> {
    if (!ids.length) return;
    try {
        const res = await fetch(`${baseUrl()}/api/users?ids=${encodeURIComponent(JSON.stringify(ids))}`);
        if (res.ok) {
            const map = await res.json<Record<string, string | null>>();
            if (map && typeof map === "object") {
                for (const [uid, hash] of Object.entries(map)) {
                    if (typeof hash === "string" && hash) userDecorations[uid] = hash;
                    else if (hash === null) delete userDecorations[uid];
                }
                await dataStore.set(CACHE_KEY, userDecorations);
            }
        }
    } catch {
        // Offline / unreachable
    }
}

async function inspectDecorForUser(userId: string): Promise<void> {
    const user = stores.user(userId);
    const displayName = user?.global_name || user?.username || userId;
    await fetchDecorUsers([userId]);
    const hash = userDecorations[userId];
    if (!hash) {
        native.showToast?.(`No Decor avatar decoration found for ${displayName}.`, "info");
        return;
    }
    const cdn = decorateUrl(hash);
    native.copyToClipboard?.(cdn);
    native.showToast?.(`Copied Decor decoration URL for ${displayName}.`, "success");
    ui.modals.confirm({
        title: `Decor — ${displayName}`,
        body: `Avatar decoration hash: ${hash}\nCDN URL copied to clipboard:\n${cdn}`,
        confirmText: "Open in Browser",
        onConfirm() {
            native.openExternal?.(cdn);
        },
    });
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
            icon: "icons/ImageSparkle.svg",
            label: "Decor Avatar Decoration",
            onClick(event) {
                const userId = event.userId || stores.me()?.id || "";
                if (!userId) {
                    native.showToast?.("No user selected to inspect Decor decoration.", "warning");
                    return;
                }
                void inspectDecorForUser(userId);
            },
        });
        await loadConfig();
        ui.profileSections.update("decor-avatar-decoration", { tooltip: "Look up this user's Decor decoration" });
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
                    const cdn = decorateUrl(hash);
                    messages.sendBotMessage(ctx.channelId, `Decor for ${userId}: ${cdn}`);
                    return { cancel: true };
                }
                void fetchDecorUsers([userId]).then(() => {
                    const found = userDecorations[userId];
                    messages.sendBotMessage(
                        ctx.channelId,
                        found ? `Decor for ${userId}: ${decorateUrl(found)}` : `No Decor decoration for ${userId}.`,
                    );
                });
                return { cancel: true };
            },
        },
    ],
});
