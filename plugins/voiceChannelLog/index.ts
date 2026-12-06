const { OptionType, definePlugin, definePluginSettings, storage, native } = equicord;

interface VoiceLogEntry {
    ts: number;
    channelId: string;
    userId: string;
    username: string;
    kind: string;
    detail: string;
}

const STORAGE_KEY = "entries";
const MAX_ENTRIES = 200;

const blockedUsers = new Set<string>();
const userNames = new Map<string, string>();
const channelNames = new Map<string, string>();
const prevStates = new Map<string, { channelId: string | null; mute: boolean; deaf: boolean; video: boolean; stream: boolean }>();

function appendLog(entry: VoiceLogEntry): void {
    const raw = storage.get<unknown>(STORAGE_KEY, []);
    const list: VoiceLogEntry[] = Array.isArray(raw) ? (raw as VoiceLogEntry[]).slice(-(MAX_ENTRIES - 1)) : [];
    list.push(entry);
    storage.set(STORAGE_KEY, list as unknown as Equicord.Json);
}

const settings = definePluginSettings({
    logJoinLeave: {
        type: OptionType.BOOLEAN,
        description: "Log when users join, leave, or move between voice channels.",
        default: true,
    },
    logSoundboard: {
        type: OptionType.BOOLEAN,
        description: "Log when users play soundboard sounds.",
        default: true,
    },
    logMuteDeafen: {
        type: OptionType.BOOLEAN,
        description: "Log when users are server muted or deafened.",
        default: true,
    },
    logVideo: {
        type: OptionType.BOOLEAN,
        description: "Log when users turn their camera on or off.",
        default: true,
    },
    logStream: {
        type: OptionType.BOOLEAN,
        description: "Log when users start or stop screensharing.",
        default: true,
    },
    logActivity: {
        type: OptionType.BOOLEAN,
        description: "Log when users start embedded activities.",
        default: true,
    },
    ignoreBlockedUsers: {
        type: OptionType.BOOLEAN,
        description: "Do not log blocked users.",
        default: false,
    },
    soundboardFileType: {
        type: OptionType.SELECT,
        description: "File format for downloading soundboard sounds.",
        options: [
            { label: ".ogg", value: ".ogg", default: true },
            { label: ".mp3", value: ".mp3" },
            { label: ".wav", value: ".wav" },
        ],
    },
    soundboardVolume: {
        type: OptionType.SLIDER,
        description: "Preview volume for soundboard sounds (0 to disable).",
        default: 0.5,
        markers: [0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1],
    },
});

function recordGuild(g: Record<string, any>): void {
    if (Array.isArray(g?.channels)) {
        for (const ch of g.channels) {
            if (typeof ch?.id === "string" && typeof ch?.name === "string") channelNames.set(ch.id, ch.name);
        }
    }
    if (Array.isArray(g?.members)) {
        for (const m of g.members) {
            if (typeof m?.user?.id === "string") {
                userNames.set(m.user.id, m.nick || m.user.global_name || m.user.username || m.user.id);
            }
        }
    }
    if (Array.isArray(g?.voice_states)) {
        for (const vs of g.voice_states) {
            if (typeof vs?.user_id === "string") {
                prevStates.set(vs.user_id, {
                    channelId: typeof vs.channel_id === "string" ? vs.channel_id : null,
                    mute: Boolean(vs.mute),
                    deaf: Boolean(vs.deaf),
                    video: Boolean(vs.self_video),
                    stream: Boolean(vs.self_stream),
                });
            }
        }
    }
}

definePlugin({
    name: "VoiceChannelLog",
    description: "Logs voice channel activity including joins, leaves, soundboard, mute, camera, screenshare, and more.",
    authors: [
        { name: "Sqaaakoi", id: "259558259491340288" },
        { name: "thororen", id: "848339671629299742" },
        { name: "verticalsync.", id: "1280505961546649633" },
        { name: "Moxxie", id: "712653921692155965" },
        { name: "fres", id: "843448897737064448" },
        { name: "Amy", id: "603229858612510720" },
    ],
    tags: ["Servers", "Utility", "Voice"],
    settings,

    stop() {
        blockedUsers.clear();
        userNames.clear();
        channelNames.clear();
        prevStates.clear();
    },

    gateway: {
        READY(data: Record<string, any>) {
            blockedUsers.clear();
            if (Array.isArray(data?.relationships)) {
                for (const r of data.relationships) {
                    if (r?.type === 2 && typeof r.id === "string") blockedUsers.add(r.id);
                }
            }
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) recordGuild(g);
            }
        },
        GUILD_CREATE(g: Record<string, any>) {
            recordGuild(g);
        },
        VOICE_STATE_UPDATE(vs: Record<string, any>) {
            const uid = vs?.user_id;
            if (typeof uid !== "string") return;
            if (settings.store.ignoreBlockedUsers && blockedUsers.has(uid)) return;
            if (vs.member?.user) {
                userNames.set(uid, vs.member.nick || vs.member.user.global_name || vs.member.user.username || uid);
            }
            const username = userNames.get(uid) ?? uid;
            const prev = prevStates.get(uid) ?? { channelId: null, mute: false, deaf: false, video: false, stream: false };
            const next = {
                channelId: typeof vs.channel_id === "string" ? vs.channel_id : null,
                mute: Boolean(vs.mute),
                deaf: Boolean(vs.deaf),
                video: Boolean(vs.self_video),
                stream: Boolean(vs.self_stream),
            };
            prevStates.set(uid, next);
            const now = Date.now();

            if (settings.store.logJoinLeave && prev.channelId !== next.channelId) {
                if (!prev.channelId && next.channelId) {
                    appendLog({ ts: now, channelId: next.channelId, userId: uid, username, kind: "join", detail: `joined #${channelNames.get(next.channelId) ?? next.channelId}` });
                } else if (prev.channelId && !next.channelId) {
                    appendLog({ ts: now, channelId: prev.channelId, userId: uid, username, kind: "leave", detail: `left #${channelNames.get(prev.channelId) ?? prev.channelId}` });
                } else if (prev.channelId && next.channelId) {
                    appendLog({ ts: now, channelId: next.channelId, userId: uid, username, kind: "move", detail: `moved to #${channelNames.get(next.channelId) ?? next.channelId}` });
                }
            }
            if (next.channelId) {
                if (settings.store.logMuteDeafen && prev.mute !== next.mute) {
                    appendLog({ ts: now, channelId: next.channelId, userId: uid, username, kind: "mute", detail: next.mute ? "was server muted" : "was server unmuted" });
                }
                if (settings.store.logMuteDeafen && prev.deaf !== next.deaf) {
                    appendLog({ ts: now, channelId: next.channelId, userId: uid, username, kind: "deaf", detail: next.deaf ? "was server deafened" : "was server undeafened" });
                }
                if (settings.store.logVideo && prev.video !== next.video) {
                    appendLog({ ts: now, channelId: next.channelId, userId: uid, username, kind: "video", detail: next.video ? "turned camera on" : "turned camera off" });
                }
                if (settings.store.logStream && prev.stream !== next.stream) {
                    appendLog({ ts: now, channelId: next.channelId, userId: uid, username, kind: "stream", detail: next.stream ? "started streaming" : "stopped streaming" });
                }
            }
        },
        VOICE_CHANNEL_EFFECT_SEND(data: { user_id?: string; channel_id?: string; sound_id?: string }) {
            if (!settings.store.logSoundboard || !data?.sound_id || !data?.channel_id || !data?.user_id) return;
            if (settings.store.ignoreBlockedUsers && blockedUsers.has(data.user_id)) return;
            appendLog({
                ts: Date.now(),
                channelId: data.channel_id,
                userId: data.user_id,
                username: userNames.get(data.user_id) ?? data.user_id,
                kind: "soundboard",
                detail: `played sound ${data.sound_id}`,
            });
            const vol = Number(settings.store.soundboardVolume) || 0;
            if (vol > 0) {
                native.playAudio?.(`https://cdn.discordapp.com/soundboard-sounds/${data.sound_id}`, vol);
            }
        },
    },
});
