const { OptionType, definePlugin, definePluginSettings, stores } = equicord;

const settings = definePluginSettings({
    noSpotifyAutoPause: {
        description: "Disable Spotify auto-pause",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
    keepSpotifyActivityOnIdle: {
        description: "Keep Spotify activity playing when idling",
        type: OptionType.BOOLEAN,
        default: false,
        restartNeeded: true,
    },
});

let lastSpotifyActivity: Record<string, any> | null = null;

function isSpotifyActivity(a: any): boolean {
    return Boolean(a && a.type === 2 && (String(a.name ?? "").toLowerCase() === "spotify" || a.id === "spotify:1"));
}

definePlugin({
    name: "SpotifyCrack",
    description: "Free listen along, no auto-pausing in voice chat, and allows activity to continue playing when idling",
    tags: ["Media", "Utility", "Activity"],
    authors: [
        { name: "Cynosphere", id: "150745989836308480" },
        { name: "Nuckyz", id: "235834946571337729" },
    ],
    settings,

    start() {
        const acts = stores.status()?.activities;
        if (Array.isArray(acts)) {
            lastSpotifyActivity = acts.find(isSpotifyActivity) ?? null;
        }
    },

    stop() {
        lastSpotifyActivity = null;
    },

    gatewaySendBefore: {
        PRESENCE_UPDATE(d: Record<string, any>) {
            if (!d || typeof d !== "object") return;
            const acts: any[] = Array.isArray(d.activities) ? d.activities : [];
            const spotify = acts.find(isSpotifyActivity);
            if (spotify) {
                lastSpotifyActivity = spotify;
                return;
            }
            if (settings.store.keepSpotifyActivityOnIdle && lastSpotifyActivity && (d.status === "idle" || d.afk === true)) {
                d.activities = [...acts, lastSpotifyActivity];
                return d;
            }
        },
    },

    onBeforeRestRequest(req) {
        if (settings.store.noSpotifyAutoPause && req.url.includes("/spotify") && req.url.includes("/pause")) {
            return { cancel: true };
        }
    },
});
