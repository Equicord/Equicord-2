const { OptionType, definePlugin, definePluginSettings, storage, native, gateway } = equicord;

const STORAGE_KEY = "lastVoiceSession";

interface SavedSession {
    guildId: string | null;
    channelId: string;
    isDm: boolean;
    savedAt: number;
}

let selfId: string | null = null;
const dmChannels = new Set<string>();
const channelOccupants = new Map<string, Set<string>>();
let rejoinTimer: number | null = null;

const settings = definePluginSettings({
    rejoinDelay: {
        type: OptionType.SLIDER,
        description: "Set Delay before rejoining voice channel.",
        markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
        default: 2,
    },
    rejoinTimeout: {
        type: OptionType.SLIDER,
        description: "Don't attempt to rejoin after this many seconds have passed since disconnecting.",
        markers: [5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55, 60, 65, 70, 75, 80, 85, 90, 95, 100, 105, 110, 115, 120],
        default: 30,
    },
    preventReconnectIfCallEnded: {
        type: OptionType.SELECT,
        description: "Do not reconnect if the call has ended or the voice channel is empty or does not exist.",
        options: [
            { label: "None", value: "none" },
            { label: "DMs only", value: "dms" },
            { label: "Servers only", value: "servers" },
            { label: "DMs and Servers", value: "both", default: true },
        ],
    },
    applyOnlyToDms: {
        type: OptionType.BOOLEAN,
        description: "Only apply to DMs.",
        default: false,
    },
});

function shouldSkipEmpty(session: SavedSession): boolean {
    const mode = settings.store.preventReconnectIfCallEnded;
    if (mode === "none") return false;
    if (mode === "dms" && !session.isDm) return false;
    if (mode === "servers" && session.isDm) return false;
    const occ = channelOccupants.get(session.channelId);
    return !occ || occ.size === 0;
}

definePlugin({
    name: "VoiceRejoin",
    description: "Rejoins DM/Server call automatically when restarting Discord.",
    authors: [
        { name: "omaw", id: "1155026301791514655" },
        { name: "Key", id: "1230319937155760131" },
    ],
    tags: ["Servers", "Utility", "Voice"],
    settings,

    stop() {
        if (rejoinTimer !== null) {
            clearTimeout(rejoinTimer);
            rejoinTimer = null;
        }
        selfId = null;
        dmChannels.clear();
        channelOccupants.clear();
    },

    gateway: {
        READY(data: Record<string, any>) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            dmChannels.clear();
            channelOccupants.clear();
            if (Array.isArray(data?.private_channels)) {
                for (const ch of data.private_channels) {
                    if (typeof ch?.id === "string") dmChannels.add(ch.id);
                }
            }
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (!Array.isArray(g?.voice_states)) continue;
                    for (const vs of g.voice_states) {
                        if (typeof vs?.channel_id === "string" && typeof vs?.user_id === "string") {
                            let s = channelOccupants.get(vs.channel_id);
                            if (!s) {
                                s = new Set();
                                channelOccupants.set(vs.channel_id, s);
                            }
                            s.add(vs.user_id);
                        }
                    }
                }
            }

            const saved = storage.get<SavedSession | null>(STORAGE_KEY, null);
            if (!saved || typeof saved.channelId !== "string") return;
            const ageSec = (Date.now() - saved.savedAt) / 1000;
            if (ageSec > (Number(settings.store.rejoinTimeout) || 30)) {
                storage.delete(STORAGE_KEY);
                return;
            }
            if (settings.store.applyOnlyToDms && !saved.isDm) return;
            if (shouldSkipEmpty(saved)) {
                storage.delete(STORAGE_KEY);
                return;
            }

            const rawDelay = Number(settings.store.rejoinDelay);
            const delayMs = Math.max(0, (Number.isFinite(rawDelay) ? rawDelay : 2) * 1000);
            rejoinTimer = setTimeout(() => {
                rejoinTimer = null;
                storage.delete(STORAGE_KEY);
                gateway.send(4, {
                    guild_id: saved.guildId,
                    channel_id: saved.channelId,
                    self_mute: false,
                    self_deaf: false,
                });
                native.showToast?.(`VoiceRejoin: rejoining voice channel #${saved.channelId}`);
            }, delayMs);
        },
        VOICE_STATE_UPDATE(vs: { user_id?: string; channel_id?: string | null; guild_id?: string | null }) {
            if (typeof vs?.user_id !== "string") return;
            for (const set of channelOccupants.values()) set.delete(vs.user_id);
            if (typeof vs.channel_id === "string") {
                let s = channelOccupants.get(vs.channel_id);
                if (!s) {
                    s = new Set();
                    channelOccupants.set(vs.channel_id, s);
                }
                s.add(vs.user_id);
            }
            if (selfId && vs.user_id === selfId) {
                if (typeof vs.channel_id === "string") {
                    const isDm = !vs.guild_id || dmChannels.has(vs.channel_id);
                    if (!settings.store.applyOnlyToDms || isDm) {
                        const session: SavedSession = {
                            guildId: typeof vs.guild_id === "string" ? vs.guild_id : null,
                            channelId: vs.channel_id,
                            isDm,
                            savedAt: Date.now(),
                        };
                        storage.set(STORAGE_KEY, session as unknown as Equicord.Json);
                    }
                } else {
                    storage.delete(STORAGE_KEY);
                }
            }
        },
    },
});
