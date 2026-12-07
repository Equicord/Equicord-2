const { definePlugin, stores } = equicord;

definePlugin({
    name: "DisableCallIdle",
    description: "Disables automatically getting kicked from a DM voice call after 3 minutes and being moved to an AFK voice channel.",
    tags: ["Voice", "Utility"],
    authors: [{ name: "Nuckyz", id: "235834946571337729" }],

    gatewaySendBefore: {
        PRESENCE_UPDATE(d: Record<string, any>) {
            if (!d || typeof d !== "object") return;
            const me = stores.me();
            const inVoice = me?.id ? Boolean(stores.voiceState(me.id)?.channel_id) : false;
            if (inVoice && (d.afk === true || d.status === "idle")) {
                d.afk = false;
                if (d.status === "idle") d.status = "online";
                d.since = null;
                return d;
            }
        },
    },
});
