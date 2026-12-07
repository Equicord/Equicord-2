const { definePlugin, messages, stores } = equicord;

interface SpotifyTrackInfo {
    syncId: string | null;
    details?: string;
    state?: string;
    album?: string;
}

let selfId: string | null = null;
let currentTrack: SpotifyTrackInfo | null = null;

function extractSpotify(activities: unknown): SpotifyTrackInfo | null {
    if (!Array.isArray(activities)) return null;
    for (const act of activities) {
        if (act && act.type === 2 && (act.name === "Spotify" || act.id === "spotify:1")) {
            return {
                syncId: typeof act.sync_id === "string" && act.sync_id ? act.sync_id : null,
                details: typeof act.details === "string" ? act.details : undefined,
                state: typeof act.state === "string" ? act.state : undefined,
                album: typeof act.assets?.large_text === "string" ? act.assets.large_text : undefined,
            };
        }
    }
    return null;
}

function getActiveTrack(): SpotifyTrackInfo | null {
    if (currentTrack) return currentTrack;
    const fromStore = extractSpotify(stores.status()?.activities);
    if (fromStore) currentTrack = fromStore;
    return fromStore;
}

function makeCommand(name: string, formatUrl: (track: SpotifyTrackInfo & { syncId: string }) => string): Equicord.SlashCommand {
    return {
        name,
        description: `Share your current Spotify ${name} in chat`,
        usage: "[message]",
        execute(ctx) {
            const track = getActiveTrack();
            if (!track) {
                messages.sendBotMessage(ctx.channelId, {
                    content: "You're not listening to any music.",
                });
                return { cancel: true };
            }

            if (track.syncId == null) {
                messages.sendBotMessage(ctx.channelId, {
                    content: "Failed to find the track on spotify.",
                });
                return { cancel: true };
            }

            const data = formatUrl(track as SpotifyTrackInfo & { syncId: string });
            const prefix = ctx.rawArgs.trim();
            return { content: prefix ? `${prefix} ${data}` : data };
        },
    };
}

definePlugin({
    name: "SpotifyShareCommands",
    description: "Share your current Spotify track, album or artist via slash command (/track, /album, /artist)",
    authors: [{ name: "katlyn", id: "250322741406859265" }],
    tags: ["Media", "Commands"],

    start() {
        selfId = stores.me()?.id ?? null;
        currentTrack = extractSpotify(stores.status()?.activities);
    },

    stop() {
        selfId = null;
        currentTrack = null;
    },

    gateway: {
        READY(data: { user?: { id?: string }; sessions?: { activities?: unknown }[] }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            if (Array.isArray(data?.sessions)) {
                for (const s of data.sessions) {
                    const found = extractSpotify(s?.activities);
                    if (found) {
                        currentTrack = found;
                        return;
                    }
                }
            }
        },
        SESSIONS_REPLACE(data: { activities?: unknown }[] | { sessions?: { activities?: unknown }[] }) {
            const sessions = Array.isArray(data) ? data : data?.sessions;
            if (!Array.isArray(sessions)) return;
            for (const s of sessions) {
                const found = extractSpotify(s?.activities);
                if (found) {
                    currentTrack = found;
                    return;
                }
            }
            currentTrack = null;
        },
        PRESENCE_UPDATE(data: { user?: { id?: string }; activities?: unknown }) {
            const me = selfId ?? stores.me()?.id ?? null;
            if (me && data?.user?.id === me) {
                currentTrack = extractSpotify(data.activities);
            }
        },
    },

    commands: [
        makeCommand("track", track => `https://open.spotify.com/track/${track.syncId}`),
        makeCommand("album", track =>
            track.album
                ? `https://open.spotify.com/search/${encodeURIComponent(track.album)}`
                : `https://open.spotify.com/track/${track.syncId}`),
        makeCommand("artist", track => {
            const artist = track.state?.split(";")[0]?.trim();
            return artist
                ? `https://open.spotify.com/search/${encodeURIComponent(artist)}`
                : `https://open.spotify.com/track/${track.syncId}`;
        }),
    ],
});
