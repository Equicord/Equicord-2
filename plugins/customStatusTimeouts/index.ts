const { OptionType, definePlugin, definePluginSettings, RestAPI, native } = equicord;

const settings = definePluginSettings({
    showForeverOnTop: {
        type: OptionType.BOOLEAN,
        description: "Show the Forever option at the top of the list instead of the bottom.",
        restartNeeded: true,
        default: true,
    },
    extraSeconds: {
        type: OptionType.STRING,
        description: "Extra seconds to add, separated by a comma (e.g. 5, 10, 30)",
        restartNeeded: true,
        default: "15, 30, 45",
    },
    extraMinutes: {
        type: OptionType.STRING,
        description: "Extra minutes to add, separated by a comma (e.g. 5, 10, 30)",
        restartNeeded: true,
        default: "5, 10, 30",
    },
    extraHours: {
        type: OptionType.STRING,
        description: "Extra hours to add, separated by a comma (e.g. 2, 4, 6, 12)",
        restartNeeded: true,
        default: "2, 4, 6, 12",
    },
    extraDays: {
        type: OptionType.STRING,
        description: "Extra days to add, separated by a comma (e.g. 1, 2)",
        restartNeeded: true,
        default: "1, 2",
    },
});

function parseDurationMs(spec: string): number | null {
    if (spec.toLowerCase() === "forever") return 0;
    const m = spec.match(/^(\d+)(s|m|h|d)$/i);
    if (!m) return null;
    const n = Number(m[1]);
    const mult = m[2].toLowerCase() === "s" ? 1000 : m[2].toLowerCase() === "m" ? 60_000 : m[2].toLowerCase() === "h" ? 3_600_000 : 86_400_000;
    return n * mult;
}

definePlugin({
    name: "CustomStatusTimeouts",
    description: "Adds configurable timeout presets to the status (presence) menu.",
    authors: [
        { name: "Kiri", id: "310525496771346434" },
        { name: "thororen", id: "848339671629299742" },
    ],
    tags: ["Activity", "Utility"],
    settings,

    onBeforeMessageSend(_channelId, message) {
        // Usage: /customstatus <duration|forever> <text>
        const m = message.content?.trim().match(/^\/customstatus\s+(\S+)\s+([\s\S]+)$/i);
        if (!m) return;
        const ms = parseDurationMs(m[1]);
        if (ms === null) {
            native.showToast?.("CustomStatusTimeouts: use e.g. /customstatus 30m Taking a break");
            return { cancel: true };
        }
        const text = m[2].trim();
        const expiresAt = ms === 0 ? null : new Date(Date.now() + ms).toISOString();
        RestAPI.patch({
            url: "/users/@me/settings",
            body: { custom_status: { text, expires_at: expiresAt } },
        })
            .then(() => native.showToast?.(`Custom status set (${m[1]}): ${text}`))
            .catch(() => native.showToast?.("Failed to update custom status."));
        return { cancel: true };
    },
});
