const { OptionType, definePlugin, definePluginSettings, dataStore, ui, messages, stores } = equicord;

const API_URL = "https://usrbg.is-hardly.online/users";
const CACHE_KEY = "usrbg-database";

interface UsrbgData {
    endpoint: string;
    bucket: string;
    prefix: string;
    users: Record<string, string>;
}

const settings = definePluginSettings({
    nitroFirst: {
        description: "Banner to use if both Nitro and USRBG banners are present",
        type: OptionType.SELECT,
        options: [
            { label: "Nitro banner", value: true, default: true },
            { label: "USRBG banner", value: false },
        ],
    },
    voiceBackground: {
        description: "Use USRBG banners as voice chat backgrounds",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
});

let db: UsrbgData | null = null;
let removeProfileSection: (() => void) | null = null;

function getBannerUrl(userId: string): string | null {
    if (!db?.users?.[userId]) return null;
    const etag = db.users[userId];
    return `${db.endpoint}/${db.bucket}/${db.prefix}${userId}?${etag}`;
}

async function loadDatabase(): Promise<void> {
    const cached = await dataStore.get<UsrbgData>(CACHE_KEY);
    if (cached && typeof cached === "object" && cached.users) {
        db = cached;
    }
    try {
        const res = await fetch(API_URL);
        if (res.ok) {
            const parsed = await res.json<UsrbgData>();
            if (parsed && parsed.users) {
                db = parsed;
                await dataStore.set(CACHE_KEY, parsed);
            }
        }
    } catch {
        // Offline / unreachable: keep cached database if present.
    }
}

definePlugin({
    name: "USRBG",
    description: "Displays user banners from USRBG, allowing anyone to get a banner without Nitro",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "AutumnVN", id: "393694671383166998" },
        { name: "katlyn", id: "250322741406859265" },
        { name: "pylix", id: "492949202121261067" },
        { name: "TheKodeToad", id: "706152404072267788" },
    ],
    settings,

    start() {
        removeProfileSection = ui.profileSections.add("usrbg-banner", {
            label: "USRBG Banner",
            nitroFirst: settings.store.nitroFirst,
            voiceBackground: settings.store.voiceBackground,
        });
        void loadDatabase();
    },

    stop() {
        removeProfileSection?.();
        removeProfileSection = null;
    },

    commands: [
        {
            name: "usrbg",
            description: "Look up a user's USRBG banner URL",
            usage: "/usrbg [userId]",
            execute(ctx) {
                const targetId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                if (!targetId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /usrbg <userId>");
                    return { cancel: true };
                }
                const url = getBannerUrl(targetId);
                messages.sendBotMessage(
                    ctx.channelId,
                    url ? `USRBG banner for ${targetId}: ${url}` : `No USRBG banner found for ${targetId}.`,
                );
                return { cancel: true };
            },
        },
    ],
});
