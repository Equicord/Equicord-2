const { OptionType, definePlugin, definePluginSettings, RestAPI } = equicord;

const settings = definePluginSettings({
    statusToSet: {
        type: OptionType.SELECT,
        description: "Status to set while in a voice channel.",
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
let inVoice = false;

function applyStatus(next: string): void {
    currentStatus = next;
    RestAPI.patch({ url: "/users/@me/settings", body: { status: next } }).catch(() => {});
}

definePlugin({
    name: "StatusWhileActive",
    description: "Automatically updates your online status when in a voice channel.",
    authors: [{ name: "smuki", id: "691517398523576331" }],
    tags: ["Activity", "Customisation", "Voice"],
    settings,

    stop() {
        if (savedStatus && inVoice) {
            applyStatus(savedStatus);
        }
        selfId = null;
        savedStatus = null;
        inVoice = false;
    },

    gateway: {
        READY(data: { user?: { id?: string }; sessions?: { status?: string }[] }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            if (Array.isArray(data?.sessions) && typeof data.sessions[0]?.status === "string") {
                currentStatus = data.sessions[0].status;
            }
        },
        SESSIONS_REPLACE(data: { status?: string }[]) {
            if (Array.isArray(data) && typeof data[0]?.status === "string") {
                currentStatus = data[0].status;
            }
        },
        PRESENCE_UPDATE(data: { user?: { id?: string }; status?: string }) {
            if (selfId && data?.user?.id === selfId && typeof data.status === "string") {
                currentStatus = data.status;
            }
        },
        VOICE_STATE_UPDATE(vs: { user_id?: string; channel_id?: string | null }) {
            if (!selfId || vs?.user_id !== selfId) return;
            const nowInVoice = Boolean(vs.channel_id);
            if (nowInVoice === inVoice) return;
            inVoice = nowInVoice;

            if (nowInVoice) {
                if (currentStatus !== settings.store.statusToSet) {
                    savedStatus = currentStatus;
                    applyStatus(settings.store.statusToSet);
                }
            } else if (savedStatus && savedStatus !== settings.store.statusToSet) {
                const restore = savedStatus;
                savedStatus = null;
                applyStatus(restore);
            }
        },
    },
});
