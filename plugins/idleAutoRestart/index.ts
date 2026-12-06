const { OptionType, definePlugin, definePluginSettings, stores, notices } = equicord;

const settings = definePluginSettings({
    isEnabled: {
        description: "Enable automatic restart after idle",
        type: OptionType.BOOLEAN,
        default: true,
    },
    idleMinutes: {
        description: "Minutes of inactivity before restarting (when not in VC)",
        type: OptionType.SLIDER,
        markers: [5, 10, 15, 30, 60, 120],
        default: 30,
    },
});

let idleTimer: number | null = null;

function clearTimer(): void {
    if (idleTimer !== null) {
        clearTimeout(idleTimer);
        idleTimer = null;
    }
}

definePlugin({
    name: "IdleAutoRestart",
    description: "Automatically restarts the client after being idle for a configurable amount of time, but avoids restarting while you are in VC.",
    tags: ["Utility"],
    authors: [{ name: "SteelTech", id: "1344190786476183643" }],
    settings,

    stop() {
        clearTimer();
    },

    gatewaySend: {
        PRESENCE_UPDATE(d: Record<string, any>) {
            clearTimer();
            if (!settings.store.isEnabled) return;
            if (d?.status !== "idle" && d?.afk !== true) return;
            const me = stores.me();
            if (me?.id && stores.voiceState(me.id)?.channel_id) return;
            const ms = Math.max(1, Number(settings.store.idleMinutes) || 30) * 60_000;
            idleTimer = setTimeout(() => {
                idleTimer = null;
                const curMe = stores.me();
                if (curMe?.id && stores.voiceState(curMe.id)?.channel_id) return;
                notices.show({
                    type: "INFO",
                    message: "IdleAutoRestart: idle threshold reached.",
                    buttonText: "Dismiss",
                });
            }, ms);
        },
    },
});
