const { OptionType, definePlugin, definePluginSettings, gateway, stores, messages, native } = equicord;

const NameFormat = {
    StatusName: "status-name",
    ArtistFirst: "artist-first",
    SongFirst: "song-first",
    ArtistOnly: "artist-only",
    SongOnly: "song-only",
    AlbumName: "album-name",
} as const;

const settings = definePluginSettings({
    servicesEnabled: { description: "Enable rich presence services.", type: OptionType.BOOLEAN, default: true, restartNeeded: false },
    serviceSettings: {
        type: OptionType.COMPONENT,
        description: "Service configuration.",
        render(): Equicord.UiNode {
            const services = [
                { key: "sfm", label: "stats.fm", enabled: settings.store.sfm_enabled },
                { key: "gr", label: "Gensokyo Radio", enabled: settings.store.gr_enabled },
                { key: "jf", label: "Jellyfin", enabled: settings.store.jf_enabled },
                { key: "px", label: "Plex", enabled: settings.store.px_enabled },
                { key: "nd", label: "Navidrome", enabled: settings.store.nd_enabled },
                { key: "abs", label: "AudioBookShelf", enabled: settings.store.abs_enabled },
                { key: "tosu", label: "osu! (tosu)", enabled: settings.store.tosu_enabled },
            ];
            return {
                type: "stack",
                gap: 6,
                children: [
                    {
                        type: "row",
                        gap: 6,
                        wrap: true,
                        children: services.map(svc => ({
                            type: "button" as const,
                            id: `rpc-toggle-${svc.key}`,
                            label: `${svc.enabled ? "✓ " : ""}${svc.label}`,
                            variant: svc.enabled ? ("primary" as const) : ("secondary" as const),
                            action: `toggle:${svc.key}`,
                        })),
                    },
                    {
                        type: "row",
                        gap: 6,
                        children: [
                            { type: "button", id: "rpc-refresh", label: "Refresh Presence", variant: "secondary", action: "refresh" },
                            { type: "button", id: "rpc-clear", label: "Clear Presence", variant: "danger_secondary", action: "clear" },
                        ],
                    },
                    {
                        type: "text",
                        text: lastActivitySummary || "No active RichPresence broadcast yet.",
                        color: "muted",
                    },
                ],
            };
        },
        onAction(action) {
            if (action === "refresh") {
                void pollActiveService(true);
                return;
            }
            if (action === "clear") {
                clearPresence();
                native.showToast?.("RichPresence cleared", "info");
                return;
            }
            if (action.startsWith("toggle:")) {
                const k = action.slice(7);
                const map: Record<string, keyof typeof settings.store> = {
                    sfm: "sfm_enabled",
                    gr: "gr_enabled",
                    jf: "jf_enabled",
                    px: "px_enabled",
                    nd: "nd_enabled",
                    abs: "abs_enabled",
                    tosu: "tosu_enabled",
                };
                const field = map[k];
                if (field) {
                    const next = !settings.store[field];
                    (settings.store as Record<string, unknown>)[field] = next;
                    if (next) void pollActiveService(false);
                }
            }
        },
    },
    abs_enabled: { description: "Enable AudioBookShelf presence.", type: OptionType.BOOLEAN, default: false, hidden: true },
    tosu_enabled: { description: "Enable osu! (tosu) presence.", type: OptionType.BOOLEAN, default: false, hidden: true },
    sfm_enabled: { description: "Enable stats.fm presence.", type: OptionType.BOOLEAN, default: false, hidden: true },
    jf_enabled: { description: "Enable Jellyfin presence.", type: OptionType.BOOLEAN, default: false, hidden: true },
    gr_enabled: { description: "Enable Gensokyo Radio presence.", type: OptionType.BOOLEAN, default: false, hidden: true },
    nd_enabled: { description: "Enable Navidrome presence.", type: OptionType.BOOLEAN, default: false, hidden: true },
    px_enabled: { description: "Enable Plex presence.", type: OptionType.BOOLEAN, default: false, hidden: true },
    abs_serverUrl: { description: "AudioBookShelf server URL.", type: OptionType.STRING, default: "", hidden: true },
    abs_username: { description: "AudioBookShelf username.", type: OptionType.STRING, default: "", hidden: true },
    abs_password: { description: "AudioBookShelf password.", type: OptionType.STRING, default: "", hidden: true },
    sfm_username: { description: "Stats.fm username.", type: OptionType.STRING, default: "", hidden: true },
    sfm_shareUsername: { description: "Show link to stats.fm profile.", type: OptionType.BOOLEAN, default: false, hidden: true },
    sfm_shareSong: { description: "Show link to song on stats.fm.", type: OptionType.BOOLEAN, default: true, hidden: true },
    sfm_hideWithSpotify: { description: "Hide stats.fm presence if Spotify is running.", type: OptionType.BOOLEAN, default: false, hidden: true },
    sfm_hideWithExternalRPC: { description: "Hide stats.fm presence if an external RPC is running.", type: OptionType.BOOLEAN, default: false, hidden: true },
    sfm_statusName: { description: "Custom status text.", type: OptionType.STRING, default: "Stats.fm", hidden: true },
    sfm_nameFormat: {
        description: "Name format.",
        type: OptionType.SELECT,
        options: [
            { label: "Use custom status name", value: NameFormat.StatusName, default: true },
            { label: "Use format 'artist - song'", value: NameFormat.ArtistFirst },
            { label: "Use format 'song - artist'", value: NameFormat.SongFirst },
            { label: "Use artist name only", value: NameFormat.ArtistOnly },
            { label: "Use song name only", value: NameFormat.SongOnly },
            { label: "Use album name", value: NameFormat.AlbumName },
        ],
        hidden: true,
    },
    sfm_useListeningStatus: { description: "Show listening status.", type: OptionType.BOOLEAN, default: true, hidden: true },
    sfm_missingArt: {
        description: "Fallback when art is missing.",
        type: OptionType.SELECT,
        options: [
            { label: "Use large Stats.fm logo", value: "StatsFmLogo", default: true },
            { label: "Use generic placeholder", value: "placeholder" },
        ],
        hidden: true,
    },
    sfm_showLogo: { description: "Show Stats.fm logo next to album art.", type: OptionType.BOOLEAN, default: true, hidden: true },
    sfm_alwaysHideArt: { description: "Disable downloading album art.", type: OptionType.BOOLEAN, default: false, hidden: true },
    tosu_serverUrl: { description: "tosu domain URL.", type: OptionType.STRING, default: "", hidden: true },
    tosu_privacyMode: { description: "Privacy Mode", type: OptionType.BOOLEAN, default: false, hidden: true },
    jf_serverUrl: { description: "Jellyfin server URL.", type: OptionType.STRING, default: "", hidden: true },
    jf_apiKey: { description: "Jellyfin API key.", type: OptionType.STRING, default: "", hidden: true },
    jf_userId: { description: "Jellyfin user ID.", type: OptionType.STRING, default: "", hidden: true },
    jf_nameDisplay: {
        description: "Name display format.",
        type: OptionType.SELECT,
        options: [
            { label: "Series/Movie Name", value: "default", default: true },
            { label: "Series - Episode/Track/Movie Name", value: "full" },
            { label: "Custom", value: "custom" },
        ],
        hidden: true,
    },
    jf_customName: { description: "Custom name template.", type: OptionType.STRING, default: "", hidden: true },
    jf_coverType: {
        description: "Cover type for TV shows.",
        type: OptionType.SELECT,
        options: [
            { label: "Series Cover", value: "series", default: true },
            { label: "Episode Cover", value: "episode" },
        ],
        hidden: true,
    },
    jf_episodeFormat: {
        description: "Episode number format.",
        type: OptionType.SELECT,
        options: [
            { label: "S01E01", value: "long", default: true },
            { label: "1x01", value: "short" },
            { label: "Season 1 Episode 1", value: "fulltext" },
        ],
        hidden: true,
    },
    jf_showEpisodeName: { description: "Show episode name after season/episode info.", type: OptionType.BOOLEAN, default: false, hidden: true },
    jf_overrideType: {
        description: "Override rich presence type.",
        type: OptionType.SELECT,
        options: [
            { label: "Off", value: "off", default: true },
            { label: "Listening", value: "2" },
            { label: "Playing", value: "0" },
            { label: "Streaming", value: "1" },
            { label: "Watching", value: "3" },
        ],
        hidden: true,
    },
    jf_showPausedState: { description: "Show presence when media is paused.", type: OptionType.BOOLEAN, default: true, hidden: true },
    jf_privacyMode: { description: "Hide media details.", type: OptionType.BOOLEAN, default: false, hidden: true },
    px_serverUrl: { description: "Plex server URL.", type: OptionType.STRING, default: "", hidden: true },
    px_token: { description: "Plex token.", type: OptionType.STRING, default: "", hidden: true },
    px_username: { description: "Plex username to show sessions for.", type: OptionType.STRING, default: "", hidden: true },
    px_showEpisodeName: { description: "Show episode name after season/episode info.", type: OptionType.BOOLEAN, default: true, hidden: true },
    px_showCover: { description: "Show cover art. Your Plex token is sent to Discord in the image URL.", type: OptionType.BOOLEAN, default: false, hidden: true },
    px_showPausedState: { description: "Show presence when media is paused.", type: OptionType.BOOLEAN, default: true, hidden: true },
    px_privacyMode: { description: "Hide media details.", type: OptionType.BOOLEAN, default: false, hidden: true },
    gr_refreshInterval: { description: "Refresh interval in seconds.", type: OptionType.SLIDER, markers: [1, 2, 2.5, 3, 5, 10, 15], default: 15, hidden: true },
    nd_serverUrl: { description: "Navidrome Server URL (e.g. https://navidrome.example.com)", type: OptionType.STRING, default: "", hidden: true },
    nd_username: { description: "Navidrome Username", type: OptionType.STRING, default: "", hidden: true },
    nd_password: { description: "Navidrome Password", type: OptionType.STRING, default: "", hidden: true },
    nd_clientId: { description: "Optional Discord Application Client ID", type: OptionType.STRING, default: "", hidden: true },
    nd_showSmallImage: { description: "Show Navidrome logo in bottom right of album art.", type: OptionType.BOOLEAN, default: false, hidden: true },
    nd_showAlbum: { description: "Show album name in presence.", type: OptionType.BOOLEAN, default: true, hidden: true },
    nd_albumArtMode: {
        description: "How to fetch album art.",
        type: OptionType.SELECT,
        options: [
            { label: "None", value: "none", default: true },
            { label: "Navidrome Instance (Exposes Server URL to Discord, no auth sent)", value: "instance" },
            { label: "Last.fm API (Sends track metadata to Last.fm)", value: "lastfm" },
        ],
        hidden: true,
    },
    nd_lastfmApiKey: { description: "Optional Last.fm API Key", type: OptionType.STRING, default: "", hidden: true },
    nd_refreshInterval: { description: "Refresh interval in seconds.", type: OptionType.SLIDER, markers: [1, 2, 5, 10, 15], default: 10, hidden: true },
    nd_activityType: {
        type: OptionType.SELECT,
        description: "Which type of activity",
        options: [
            { label: "Listening", value: 2, default: true },
            { label: "Playing (Fixes hidden lines)", value: 0 },
            { label: "Watching", value: 3 },
        ],
        hidden: true,
    },
    nd_nameString: { type: OptionType.STRING, description: "Activity name format string", default: "Navidrome", hidden: true },
    nd_detailsString: { type: OptionType.STRING, description: "Activity details format string", default: "{song}", hidden: true },
    nd_stateString: { type: OptionType.STRING, description: "Activity state format string", default: "{artist}", hidden: true },
    nd_largeTextString: { type: OptionType.STRING, description: "Activity large text format string", default: "{album}", hidden: true },
    nd_statusDisplayType: {
        description: "Show the track / artist name in the member list",
        type: OptionType.SELECT,
        options: [
            { label: "Don't show (shows generic listening message)", value: "off" },
            { label: "Show artist name", value: "artist", default: true },
            { label: "Show track name", value: "track" },
        ],
        hidden: true,
    },
    nd_hideOnPause: { description: "Hide Rich Presence when music is paused", type: OptionType.BOOLEAN, default: true, hidden: true },
});

let pollTimer: number | null = null;
let lastActivitySummary = "";

function sendActivity(name: string, details: string, state: string, type = 2): void {
    const status = stores.status()?.status || "online";
    gateway.send(3, {
        since: null,
        activities: [{ name, type, details, state }],
        status,
        afk: false,
    });
    lastActivitySummary = `${name}: ${details}${state ? ` — ${state}` : ""}`;
}

function clearPresence(): void {
    const status = stores.status()?.status || "online";
    gateway.send(3, { since: null, activities: [], status, afk: false });
    lastActivitySummary = "";
}

async function pollActiveService(notify: boolean): Promise<void> {
    if (!settings.store.servicesEnabled) return;
    if (settings.store.gr_enabled) {
        try {
            const data = await fetch("https://gensokyoradio.net/api/station/playing/").then(r => r.json<any>());
            const title = data?.SONGINFO?.TITLE || "";
            const artist = data?.SONGINFO?.ARTIST || "";
            if (title) {
                sendActivity("Gensokyo Radio", title, artist, 2);
                if (notify) native.showToast?.(`RPC: ${title} — ${artist}`, "success");
                return;
            }
        } catch {
            // ignore transient network errors
        }
    }
    if (settings.store.sfm_enabled && settings.store.sfm_username.trim()) {
        try {
            const user = encodeURIComponent(settings.store.sfm_username.trim());
            const data = await fetch(`https://api.stats.fm/api/v1/users/${user}/streams/current`).then(r => r.json<any>());
            const track = data?.item?.track;
            if (track?.name) {
                const artists = Array.isArray(track.artists) ? track.artists.map((a: any) => a?.name).filter(Boolean).join(", ") : "";
                const name = settings.store.sfm_statusName || "Stats.fm";
                sendActivity(name, track.name, artists, settings.store.sfm_useListeningStatus ? 2 : 0);
                if (notify) native.showToast?.(`RPC: ${track.name} — ${artists}`, "success");
                return;
            }
        } catch {
            // ignore transient network errors
        }
    }
    if (notify) native.showToast?.("RichPresence: no active track from enabled services", "info");
}

definePlugin({
    name: "RichPresence",
    description: "Unified rich presence hub for AudioBookShelf, osu!, stats.fm, Jellyfin, Plex, Navidrome, and Gensokyo Radio.",
    tags: ["Activity"],
    authors: [
        { name: "vMohammad", id: "840854894881538079" },
        { name: "AutumnVN", id: "393694671383166998" },
        { name: "Crxa", id: "711604934201704469" },
        { name: "SerStars", id: "861631850681729045" },
        { name: "ZcraftElite", id: "926788037785047050" },
        { name: "qouesm", id: "130388483494641664" },
        { name: "RyanCaoDev", id: "952235800110694471" },
        { name: "Prince527", id: "364105797162237952" },
        { name: "creations", id: "209830981060788225" },
        { name: "Star123451", id: "1037526188039618560" },
        { name: "dev0xz02", id: "1135547862533550141" },
    ],
    settings,

    start() {
        pollTimer = setInterval(() => {
            void pollActiveService(false);
        }, Math.max(5, Number(settings.store.gr_refreshInterval) || 15) * 1000);
        void pollActiveService(false);
    },

    stop() {
        if (pollTimer !== null) {
            clearInterval(pollTimer);
            pollTimer = null;
        }
        if (lastActivitySummary) clearPresence();
    },

    commands: [
        {
            name: "rpc",
            description: "Inspect, refresh, or clear RichPresence hub status",
            usage: "/rpc [refresh|clear]",
            execute(ctx) {
                const sub = (ctx.args[0] || "").toLowerCase();
                if (sub === "clear") {
                    clearPresence();
                    messages.sendBotMessage(ctx.channelId, "RichPresence: cleared activity.");
                } else if (sub === "refresh") {
                    void pollActiveService(true);
                    messages.sendBotMessage(ctx.channelId, "RichPresence: refreshing enabled services...");
                } else {
                    messages.sendBotMessage(ctx.channelId, lastActivitySummary || "RichPresence: no active broadcast. Enable a service in Settings or run `/rpc refresh`.");
                }
                return { cancel: true };
            },
        },
    ],
});
