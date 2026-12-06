const { OptionType, definePlugin, definePluginSettings, native } = equicord;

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

let selfId: string | null = null;
const joinTimes = new Map<string, { channelId: string; startedAt: number }>();

function formatDuration(ms: number): string {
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
        if (settings.store.showSeconds || totalSec < 60) parts.push(`${secs}s`);
        return parts.join(" ");
    }

    if (days > 0) return `${days}:${pad(hours)}:${pad(mins)}:${pad(secs)}`;
    if (hours > 0) return `${pad(hours)}:${pad(mins)}:${pad(secs)}`;
    return `${pad(mins)}:${pad(secs)}`;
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

    stop() {
        selfId = null;
        joinTimes.clear();
    },

    gateway: {
        READY(data: { user?: { id?: string } }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
        },
        VOICE_STATE_UPDATE(vs: { user_id?: string; channel_id?: string | null }) {
            const uid = vs?.user_id;
            if (typeof uid !== "string") return;
            const nextCh = typeof vs.channel_id === "string" ? vs.channel_id : null;
            const prev = joinTimes.get(uid);

            if (nextCh && (!prev || prev.channelId !== nextCh)) {
                joinTimes.set(uid, { channelId: nextCh, startedAt: Date.now() });
            } else if (!nextCh && prev) {
                joinTimes.delete(uid);
                if (uid === selfId) {
                    native.showToast?.(`Call ended — duration: ${formatDuration(Date.now() - prev.startedAt)}`);
                }
            }
        },
    },
});
