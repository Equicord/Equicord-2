const { definePlugin } = equicord;

// Stops Discord from automatically bumping a channel's notification setting to "All Messages"
// (message_notifications: 0) on channel override PATCHes when the user only opened/interacted with it.
definePlugin({
    name: "StopAutoUnread",
    description: 'Stops Discord from automatically bumping a channels notification setting to "All Messages"',
    authors: [{ name: "sobakintech", id: "745203026335236178" }],
    tags: ["Notifications"],

    onBeforeRestRequest(req) {
        if (req.method !== "PATCH" || !req.body || typeof req.body !== "object") return;
        if (!/^\/users\/@me\/guilds\/(?:\d+|@me)\/settings(?:\?|$)/.test(req.url)) return;
        const overrides = req.body.channel_overrides;
        if (!overrides || typeof overrides !== "object") return;
        let stripped = false;
        for (const chId of Object.keys(overrides)) {
            const ov = overrides[chId];
            if (ov && typeof ov === "object" && ov.message_notifications === 0 && Object.keys(ov).length === 1) {
                delete overrides[chId];
                stripped = true;
            }
        }
        if (stripped && Object.keys(overrides).length === 0 && Object.keys(req.body).length === 1) {
            return { cancel: true };
        }
    },
});
