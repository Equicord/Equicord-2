const { definePlugin, messages } = equicord;

definePlugin({
    name: "SearchFix",
    description: 'Fixes the annoying "We dropped the magnifying glass!" error.',
    tags: ["Utility"],
    authors: [{ name: "Jaxx", id: "901016640253227059" }],

    onBeforeRestRequest(req) {
        if (req.method !== "GET" || !req.url.includes("/messages/search")) return;
        const m = req.url.match(/[?&]offset=(\d+)/);
        if (!m) return;
        const offset = Number(m[1]);
        if (Number.isFinite(offset) && offset > 5000) {
            return { cancel: true };
        }
    },

    commands: [
        {
            name: "searchfix",
            description: "Check SearchFix status for offsets beyond Discord's 5000-message cap",
            execute(ctx) {
                messages.sendBotMessage(
                    ctx.channelId,
                    "SearchFix active: offsets above Discord's 5000-message limit are guarded to prevent magnifying-glass search errors."
                );
                return { cancel: true };
            },
        },
    ],
});
