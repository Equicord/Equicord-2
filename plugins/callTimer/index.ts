const { OptionType, definePlugin, definePluginSettings, native, stores, ui } = equicord;

const settings = definePluginSettings({
    format: {
        type: OptionType.SELECT,
        description: "Compact or human readable format:",
        options: [
            { label: "30:23:00:42", value: "stopwatch", default: true },
            { label: "30d 23h 00m 42s", value: "human" },
        ],
    },
    allCallTimers: {
        type: OptionType.BOOLEAN,
        description: "Add call timer to all users in a server voice channel",
        restartNeeded: true,
        default: false,
    },
    showWithoutHover: {
        type: OptionType.BOOLEAN,
        description: "Always show the timer without needing to hover",
        restartNeeded: true,
        default: false,
    },
    showRoleColor: {
        type: OptionType.BOOLEAN,
        description: "Show the user's role color (if this plugin in enabled)",
        restartNeeded: false,
        default: false,
    },
    trackSelf: {
        type: OptionType.BOOLEAN,
        description: "Also track yourself",
        restartNeeded: false,
        default: false,
    },
    showSeconds: {
        type: OptionType.BOOLEAN,
        description: "Show seconds in the timer",
        restartNeeded: false,
        default: false,
    },
    watchLargeGuilds: {
        type: OptionType.BOOLEAN,
        description: "Track users in large guilds. This may cause lag if you're in a lot of large guilds with active voice users. Tested with up to 2000 active voice users with no issues.",
        restartNeeded: true,
        default: false,
    },
    showInHoverCard: {
        type: OptionType.BOOLEAN,
        description: "Show how long a user has been connected when hovering over them in a voice channel",
        default: true,
        restartNeeded: true,
    },
});

const USER_AREA_ID = "call-timer";

interface UserJoinData {
    channelId: string;
    guildId: string | null;
    startedAt: number;
}

let selfId: string | null = null;
const joinTimes = new Map<string, UserJoinData>();
let tickTimer: number | undefined;
let userAreaRegistered = false;
const cleanups: (() => void)[] = [];

function getSelfId(): string | null {
    return selfId ?? (typeof stores.me()?.id === "string" ? stores.me()!.id : null);
}

function formatDuration(ms: number, includeSeconds = true): string {
    const totalSec = Math.max(0, Math.floor(ms / 1000));
    const days = Math.floor(totalSec / 86400);
    const hours = Math.floor((totalSec % 86400) / 3600);
    const mins = Math.floor((totalSec % 3600) / 60);
    const secs = totalSec % 60;
    const pad = (n: number) => String(n).padStart(2, "0");

    if (settings.store.format === "human") {
        const parts: string[] = [];
        if (days > 0) parts.push(`${days}d`);
        if (hours > 0 || days > 0) parts.push(`${hours}h`);
        parts.push(`${mins}m`);
        if (includeSeconds || totalSec < 60) parts.push(`${secs}s`);
        return parts.join(" ");
    }

    if (!includeSeconds && totalSec >= 60) {
        if (days > 0) return `${days}:${pad(hours)}:${pad(mins)}`;
        if (hours > 0) return `${pad(hours)}:${pad(mins)}`;
        return `${mins}m`;
    }

    if (days > 0) return `${days}:${pad(hours)}:${pad(mins)}:${pad(secs)}`;
    if (hours > 0) return `${pad(hours)}:${pad(mins)}:${pad(secs)}`;
    return `${pad(mins)}:${pad(secs)}`;
}

function showChannelTimers(): void {
    const myId = getSelfId();
    const myJoin = myId ? joinTimes.get(myId) : undefined;
    if (!myJoin) {
        native.showToast?.("Not currently in a voice channel.", "info");
        return;
    }

    const ch = stores.channel(myJoin.channelId);
    const chName = ch?.name ? `#${ch.name}` : `Voice Channel ${myJoin.channelId}`;
    const now = Date.now();
    const lines: string[] = [`Your connection: ${formatDuration(now - myJoin.startedAt, true)}`];

    if (settings.store.allCallTimers) {
        const peers: string[] = [];
        for (const [uid, data] of joinTimes) {
            if (data.channelId !== myJoin.channelId) continue;
            if (uid === myId && !settings.store.trackSelf) continue;
            const user = stores.user(uid);
            const name = user?.global_name || user?.username || uid;
            peers.push(`• ${name}: ${formatDuration(now - data.startedAt, settings.store.showSeconds)}`);
        }
        if (peers.length) {
            lines.push("", ...peers);
        }
    }

    ui.modals.alert(`Call Timer — ${chName}`, lines.join("\n"));
}

function syncUserArea(): void {
    const myId = getSelfId();
    const myJoin = myId ? joinTimes.get(myId) : undefined;

    if (!myJoin) {
        if (userAreaRegistered) {
            ui.userArea.remove(USER_AREA_ID);
            userAreaRegistered = false;
        }
        if (tickTimer !== undefined) {
            clearInterval(tickTimer);
            tickTimer = undefined;
        }
        return;
    }

    const label = formatDuration(Date.now() - myJoin.startedAt, true);
    if (!userAreaRegistered) {
        ui.userArea.add(USER_AREA_ID, {
            icon: "icons/Timer.svg",
            label,
            showLabel: true,
            tooltip: "Voice call duration — click for channel timers",
            color: "positive",
            active: true,
            onClick() {
                showChannelTimers();
            },
        });
        userAreaRegistered = true;
    } else {
        ui.userArea.update(USER_AREA_ID, {
            label,
            showLabel: true,
            color: "positive",
            active: true,
        });
    }

    if (tickTimer === undefined) {
        tickTimer = setInterval(() => syncUserArea(), 1000);
    }
}

function seedVoiceStates(guildId: string | null, voiceStates: any[] | undefined): void {
    if (!Array.isArray(voiceStates)) return;
    const now = Date.now();
    for (const vs of voiceStates) {
        const uid = vs?.user_id;
        const cid = vs?.channel_id;
        if (typeof uid !== "string" || typeof cid !== "string") continue;
        const existing = joinTimes.get(uid);
        if (!existing || existing.channelId !== cid) {
            joinTimes.set(uid, { channelId: cid, guildId: guildId ?? (typeof vs.guild_id === "string" ? vs.guild_id : null), startedAt: now });
        }
    }
    syncUserArea();
}

definePlugin({
    name: "CallTimer",
    description: "Add call timers for all users in voice channels and in the connection status.",
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "MaxHerbold", id: "1189527130611138663" },
        { name: "D3SOX", id: "201052085641281538" },
    ],
    tags: ["Voice", "Utility"],
    settings,

    start() {
        const me = stores.me();
        selfId = typeof me?.id === "string" ? me.id : null;
        if (selfId) {
            const myVs = stores.voiceState(selfId);
            if (typeof myVs?.channel_id === "string") {
                joinTimes.set(selfId, {
                    channelId: myVs.channel_id,
                    guildId: typeof myVs.guild_id === "string" ? myVs.guild_id : null,
                    startedAt: Date.now(),
                });
                for (const peer of stores.voiceChannelUsers(myVs.channel_id)) {
                    if (typeof peer?.user_id === "string" && !joinTimes.has(peer.user_id)) {
                        joinTimes.set(peer.user_id, {
                            channelId: myVs.channel_id,
                            guildId: typeof peer.guild_id === "string" ? peer.guild_id : null,
                            startedAt: Date.now(),
                        });
                    }
                }
            }
        }
        syncUserArea();

        cleanups.push(
            ui.contextMenus.add("user-context", {
                id: "call-timer-inspect",
                label: "Call Timer",
                icon: "icons/Timer.svg",
                onClick(event) {
                    const uid = event.userId;
                    if (!uid) return;
                    const user = stores.user(uid);
                    const name = user?.global_name || user?.username || uid;
                    const data = joinTimes.get(uid);
                    if (!data) {
                        native.showToast?.(`${name} is not tracked in a voice channel.`, "info");
                        return;
                    }
                    const elapsed = formatDuration(Date.now() - data.startedAt, settings.store.showSeconds);
                    native.showToast?.(`${name} has been in voice for ${elapsed}.`, "info");
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
        if (tickTimer !== undefined) {
            clearInterval(tickTimer);
            tickTimer = undefined;
        }
        if (userAreaRegistered) {
            ui.userArea.remove(USER_AREA_ID);
            userAreaRegistered = false;
        }
        selfId = null;
        joinTimes.clear();
    },

    gateway: {
        READY(data: { user?: { id?: string; }; guilds?: { id?: string; voice_states?: any[]; }[]; }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    seedVoiceStates(typeof g?.id === "string" ? g.id : null, g?.voice_states);
                }
            }
        },
        GUILD_CREATE(g: { id?: string; voice_states?: any[]; }) {
            seedVoiceStates(typeof g?.id === "string" ? g.id : null, g?.voice_states);
        },
        PASSIVE_UPDATE_V1(data: { guild_id?: string; voice_states?: any[]; }) {
            if (settings.store.watchLargeGuilds || !Array.isArray(data?.voice_states)) return;
            const guildId = typeof data.guild_id === "string" ? data.guild_id : null;
            const activeIds = new Set<string>(
                data.voice_states
                    .filter(vs => typeof vs?.user_id === "string" && typeof vs?.channel_id === "string")
                    .map(vs => vs.user_id),
            );
            for (const [uid, info] of joinTimes) {
                if (guildId && info.guildId === guildId && !activeIds.has(uid)) {
                    joinTimes.delete(uid);
                }
            }
            seedVoiceStates(guildId, data.voice_states);
        },
        VOICE_STATE_UPDATE(vs: { user_id?: string; channel_id?: string | null; guild_id?: string | null; }) {
            const uid = vs?.user_id;
            if (typeof uid !== "string") return;
            const nextCh = typeof vs.channel_id === "string" ? vs.channel_id : null;
            const guildId = typeof vs.guild_id === "string" ? vs.guild_id : null;
            const prev = joinTimes.get(uid);
            const myId = getSelfId();

            if (nextCh && (!prev || prev.channelId !== nextCh)) {
                joinTimes.set(uid, { channelId: nextCh, guildId, startedAt: Date.now() });
            } else if (!nextCh && prev) {
                joinTimes.delete(uid);
                if (uid === myId) {
                    native.showToast?.(`Call ended — duration: ${formatDuration(Date.now() - prev.startedAt, true)}`);
                }
            }
            if (uid === myId) syncUserArea();
        },
    },
});
