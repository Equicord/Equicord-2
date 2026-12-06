const { definePlugin, RestAPI, native } = equicord;

const channelToGuild = new Map<string, string>();
const guildFeatures = new Map<string, string[]>();

function recordGuild(g: { id?: string; features?: unknown; channels?: { id?: string }[] }): void {
    if (typeof g?.id !== "string") return;
    if (Array.isArray(g.features)) {
        guildFeatures.set(g.id, g.features.map(String));
    }
    if (Array.isArray(g.channels)) {
        for (const ch of g.channels) {
            if (typeof ch?.id === "string") channelToGuild.set(ch.id, g.id);
        }
    }
}

definePlugin({
    name: "PauseInvitesForever",
    description: "Brings back the option to pause invites indefinitely that stupit Discord removed.",
    authors: [
        { name: "Dolfies", id: "852892297661906993" },
        { name: "amia", id: "142007603549962240" },
    ],
    tags: ["Servers"],

    stop() {
        channelToGuild.clear();
        guildFeatures.clear();
    },

    gateway: {
        READY(data: { guilds?: any[] }) {
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) recordGuild(g);
            }
        },
        GUILD_CREATE(g: any) {
            recordGuild(g);
        },
        GUILD_UPDATE(g: any) {
            recordGuild(g);
        },
    },

    onBeforeMessageSend(channelId, message) {
        const raw = message.content?.trim();
        if (!raw) return;
        const pauseMatch = raw.match(/^\/pauseinvites(?:\s+(\d+))?$/i);
        const resumeMatch = raw.match(/^\/resumeinvites(?:\s+(\d+))?$/i);
        if (!pauseMatch && !resumeMatch) return;

        const guildId = (pauseMatch?.[1] ?? resumeMatch?.[1]) ?? channelToGuild.get(channelId);
        if (!guildId) {
            native.showToast?.("PauseInvitesForever: run inside a server channel or pass a guild ID.");
            return { cancel: true };
        }
        const cur = new Set(guildFeatures.get(guildId) ?? []);
        if (pauseMatch) cur.add("INVITES_DISABLED");
        else cur.delete("INVITES_DISABLED");
        const next = [...cur];

        RestAPI.patch({ url: `/guilds/${guildId}`, body: { features: next } })
            .then(() => {
                guildFeatures.set(guildId, next);
                native.showToast?.(pauseMatch ? "Paused invites indefinitely." : "Resumed invites.");
            })
            .catch(() => native.showToast?.("Failed to update guild invite pause state."));
        return { cancel: true };
    },
});
