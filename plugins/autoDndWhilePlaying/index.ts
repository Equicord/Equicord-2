const { OptionType, definePlugin, definePluginSettings, RestAPI } = equicord;

const settings = definePluginSettings({
    statusToSet: {
        type: OptionType.SELECT,
        description: "Status to set while playing a game",
        options: [
            { label: "Online", value: "online" },
            { label: "Idle", value: "idle" },
            { label: "Do Not Disturb", value: "dnd", default: true },
            { label: "Invisible", value: "invisible" },
        ],
    },
});

let selfId: string | null = null;
let currentStatus = "online";
let savedStatus: string | null = null;
let playingGame = false;

function hasPlayingActivity(activities: unknown): boolean {
    if (!Array.isArray(activities)) return false;
    return activities.some((a: any) => a && a.type === 0);
}

function updateStatus(next: string): void {
    currentStatus = next;
    RestAPI.patch({ url: "/users/@me/settings", body: { status: next } }).catch(() => {});
}

function handleActivities(activities: unknown): void {
    const nowPlaying = hasPlayingActivity(activities);
    if (nowPlaying === playingGame) return;
    playingGame = nowPlaying;

    if (nowPlaying) {
        if (currentStatus !== settings.store.statusToSet) {
            savedStatus = currentStatus;
            updateStatus(settings.store.statusToSet);
        }
    } else if (savedStatus && savedStatus !== settings.store.statusToSet) {
        const restore = savedStatus;
        savedStatus = null;
        updateStatus(restore);
    }
}

definePlugin({
    name: "AutoDNDWhilePlaying",
    description: "Automatically updates your online status (online, idle, dnd) when launching games",
    authors: [{ name: "thororen", id: "848339671629299742" }],
    tags: ["Activity", "Utility"],
    settings,

    stop() {
        if (savedStatus && playingGame) {
            updateStatus(savedStatus);
        }
        selfId = null;
        savedStatus = null;
        playingGame = false;
    },

    gateway: {
        READY(data: { user?: { id?: string }; sessions?: { status?: string; activities?: unknown }[] }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            if (Array.isArray(data?.sessions) && data.sessions.length > 0) {
                if (typeof data.sessions[0]?.status === "string") currentStatus = data.sessions[0].status;
                handleActivities(data.sessions[0]?.activities);
            }
        },
        SESSIONS_REPLACE(sessions: { status?: string; activities?: unknown }[]) {
            if (!Array.isArray(sessions) || sessions.length === 0) return;
            if (typeof sessions[0]?.status === "string") currentStatus = sessions[0].status;
            handleActivities(sessions[0]?.activities);
        },
        PRESENCE_UPDATE(data: { user?: { id?: string }; status?: string; activities?: unknown }) {
            if (!selfId || data?.user?.id !== selfId) return;
            if (typeof data.status === "string") currentStatus = data.status;
            if (Array.isArray(data.activities)) handleActivities(data.activities);
        },
    },
});
