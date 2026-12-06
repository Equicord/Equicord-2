const { definePlugin, native } = equicord;

interface SpotifyTrackInfo {
    syncId: string;
    details?: string;
    state?: string;
    album?: string;
}

let selfId: string | null = null;
let currentTrack: SpotifyTrackInfo | null = null;

function extractSpotify(activities: unknown): SpotifyTrackInfo | null {
    if (!Array.isArray(activities)) return null;
    for (const act of activities) {
        if (act && act.type === 2 && (act.name === "Spotify" || act.id === "spotify:1") && typeof act.sync_id === "string") {
            return {
                syncId: act.sync_id,
                details: typeof act.details === "string" ? act.details : undefined,
                state: typeof act.state === "string" ? act.state : undefined,
                album: typeof act.assets?.large_text === "string" ? act.assets.large_text : undefined,
            };
        }
    }
    return null;
}

definePlugin({
    name: "SpotifyShareCommands",
    description: "Share your current Spotify track, album or artist via slash command (/track, /album, /artist)",
    authors: [{ name: "katlyn", id: "250322741406859265" }],
    tags: ["Media", "Commands"],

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
        SESSIONS_REPLACE(sessions: { activities?: unknown }[]) {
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
            if (selfId && data?.user?.id === selfId) {
                currentTrack = extractSpotify(data.activities);
            }
        },
    },

    onBeforeMessageSend(_channelId, message) {
        const raw = message.content?.trim();
        if (!raw) return;
        const m = raw.match(/^\/(track|album|artist)(?:\s+([\s\S]*))?$/i);
        if (!m) return;

        if (!currentTrack) {
            native.showToast?.("You're not listening to any music on Spotify.");
            return { cancel: true };
        }

        const cmd = m[1].toLowerCase();
        const prefix = (m[2] ?? "").trim();
        let share = `https://open.spotify.com/track/${currentTrack.syncId}`;
        if (cmd === "album") {
            share = currentTrack.album
                ? `https://open.spotify.com/search/${encodeURIComponent(currentTrack.album)}`
                : share;
        } else if (cmd === "artist") {
            const artist = currentTrack.state?.split(";")[0]?.trim();
            share = artist ? `https://open.spotify.com/search/${encodeURIComponent(artist)}` : share;
        }

        message.content = prefix ? `${prefix} ${share}` : share;
    },
});
