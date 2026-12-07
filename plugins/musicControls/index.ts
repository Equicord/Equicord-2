const { OptionType, definePlugin, definePluginSettings, storage, native, ui, stores } = equicord;

const CACHE_KEY = "lyricsCache";

const settings = definePluginSettings({
    hoverControls: {
        description: "Show controls on hover",
        type: OptionType.BOOLEAN,
        default: false,
    },
    showMusicNoteOnNoLyrics: {
        description: "Show a music note icon when no lyrics are found",
        type: OptionType.BOOLEAN,
        default: true,
    },
    lyricsPosition: {
        description: "Position of the lyrics",
        type: OptionType.SELECT,
        options: [
            { value: "above", label: "Above Player(s)" },
            { value: "below", label: "Below  Player(s)", default: true },
        ],
    },
    translateTo: {
        description: "Translate lyrics to - Changing this will clear existing translations",
        type: OptionType.SELECT,
        options: [
            { label: "English", value: "en", default: true },
            { label: "Spanish", value: "es" },
            { label: "French", value: "fr" },
            { label: "German", value: "de" },
            { label: "Japanese", value: "ja" },
            { label: "Korean", value: "ko" },
        ],
    },
    lyricsConversion: {
        description: "Automatically translate or romanize lyrics",
        type: OptionType.SELECT,
        options: [
            { value: "None", label: "None", default: true },
            { value: "Translated", label: "Translate" },
            { value: "Romanized", label: "Romanize" },
        ],
    },
    showFailedToasts: {
        description: "Hide toasts when lyrics fail to fetch",
        type: OptionType.BOOLEAN,
        default: true,
    },
    lyricDelay: {
        description: "Lyric offset in milliseconds",
        type: OptionType.SLIDER,
        default: 0,
        markers: [-2500, -2000, -1500, -1000, -500, 0, 500, 1000, 1500, 2000, 2500],
    },
    purgeLyricsCache: {
        description: "Purge the lyrics cache",
        type: OptionType.COMPONENT,
        render(): Equicord.UiNode {
            return { type: "button", id: "mc-purge", label: "Purge Cache", variant: "danger", action: "purge" };
        },
        onAction(action: string) {
            if (action === "purge") {
                storage.set(CACHE_KEY, {});
                native.showToast?.("Lyrics cache purged");
            }
        },
    },
    spotifySectionTitle: {
        type: OptionType.COMPONENT,
        description: "Spotify section header",
        render(): Equicord.UiNode {
            return { type: "heading", title: "Spotify" };
        },
    },
    showSpotifyControls: {
        description: "Show Spotify Controls",
        type: OptionType.BOOLEAN,
        default: false,
    },
    showSpotifyLyrics: {
        description: "Show Spotify Lyrics",
        type: OptionType.BOOLEAN,
        default: false,
    },
    useSpotifyUris: {
        type: OptionType.BOOLEAN,
        description: "Open Spotify URIs instead of Spotify URLs. Will only work if you have Spotify installed and might not work on all platforms",
        default: false,
    },
    previousButtonRestartsTrack: {
        type: OptionType.BOOLEAN,
        description: "Restart currently playing track when pressing the previous button if playtime is >3s",
        default: true,
    },
    tdalSectionTitle: {
        type: OptionType.COMPONENT,
        description: "Tidal section header",
        render(): Equicord.UiNode {
            return { type: "heading", title: "Tidal" };
        },
    },
    installTidalWithWS: {
        type: OptionType.COMPONENT,
        description: "Tidal WebSocket installation instructions",
        render(): Equicord.UiNode {
            return {
                type: "text",
                text: "Install TidaLuna and enable @vmohammad/api to connect Tidal controls.",
                size: 12,
                color: "muted",
            };
        },
    },
    showTidalControls: {
        description: "Show Tidal Player",
        type: OptionType.BOOLEAN,
        default: false,
    },
    showTidalLyrics: {
        description: "Show Tidal Controls",
        type: OptionType.BOOLEAN,
        default: false,
    },
    websocketURL: {
        type: OptionType.STRING,
        description: "Default is ws://localhost:24123",
        default: "ws://localhost:24123",
        restartNeeded: true,
    },
});

let removeSlot: (() => void) | null = null;

function refreshMusicLabel(): void {
    if (!removeSlot) return;
    const status = stores.status();
    const activities = Array.isArray(status?.activities) ? status.activities : [];
    const track = activities.find(
        a => Number(a?.type) === 2 || /spotify|tidal|music/i.test(String(a?.name ?? "")),
    );
    const label = track ? `♪ ${String(track.details || track.name || "Playing")}` : "Music";
    ui.userArea.update("music-controls", { label });
}

definePlugin({
    name: "MusicControls",
    description: "Music Controls and Lyrics for multiple services ",
    tags: ["Media", "Activity"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "afn", id: "420043923822608384" },
        { name: "KraXen72", id: "379304073515499530" },
        { name: "Av32000", id: "593436735380127770" },
        { name: "nin0dev", id: "1395533040914141235" },
        { name: "thororen", id: "848339671629299742" },
        { name: "vMohammad", id: "840854894881538079" },
        { name: "Joona", id: "297410829589020673" },
    ],
    settings,

    start() {
        removeSlot = ui.userArea.add("music-controls", {
            icon: "icons/RecordPlayer.svg",
            label: "Music Controls",
            onClick() {
                const status = stores.status();
                const activities = Array.isArray(status?.activities) ? status.activities : [];
                const track = activities.find(
                    a => Number(a?.type) === 2 || /spotify|tidal|music/i.test(String(a?.name ?? "")),
                );
                const cache = storage.get<Record<string, any>>(CACHE_KEY, {}) ?? {};
                const cacheCount = Object.keys(cache).length;

                if (track) {
                    const title = String(track.details || track.name || "Unknown Track");
                    const artist = String(track.state || "Unknown Artist");
                    const album = track.assets?.large_text ? `\nAlbum: ${track.assets.large_text}` : "";
                    const syncId = track.sync_id ? String(track.sync_id) : "";
                    const trackLink = syncId
                        ? (settings.store.useSpotifyUris
                            ? `spotify://track/${syncId}`
                            : `https://open.spotify.com/track/${syncId}`)
                        : "";
                    const body = `Service: ${track.name || "Music"}\nTrack: ${title}\nArtist: ${artist}${album}`
                        + (trackLink ? `\nLink: ${trackLink}` : "")
                        + `\nCached lyrics entries: ${cacheCount}`;
                    ui.modals.confirm({
                        title: "Now Playing — Music Controls",
                        body,
                        confirmText: trackLink ? "Copy & Open Track" : "Copy Track Info",
                        onConfirm() {
                            const copyVal = trackLink || `${title} — ${artist}`;
                            native.copyToClipboard?.(copyVal);
                            if (trackLink) native.openExternal?.(trackLink);
                            native.showToast?.(`Copied: ${copyVal}`, "success");
                        },
                    });
                    return;
                }

                const lines = [
                    "No active listening presence detected.",
                    `Spotify controls: ${settings.store.showSpotifyControls ? "On" : "Off"} | Lyrics: ${settings.store.showSpotifyLyrics ? "On" : "Off"}`,
                    `Tidal controls: ${settings.store.showTidalControls ? "On" : "Off"} | WS: ${settings.store.websocketURL}`,
                    `Lyrics cache entries: ${cacheCount}`,
                ];
                ui.modals.alert("Music Controls", lines.join("\n"));
            },
        });
        refreshMusicLabel();
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },

    gateway: {
        READY() { refreshMusicLabel(); },
        PRESENCE_UPDATE() { refreshMusicLabel(); },
    },
});
