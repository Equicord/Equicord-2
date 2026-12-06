const { definePlugin, ui, stores, messages } = equicord;

let removeSection: (() => void) | null = null;

definePlugin({
    name: "MutualGroupDMs",
    description: "Shows mutual group dms in profiles",
    tags: ["Friends", "Appearance"],
    authors: [{ name: "amia", id: "142007603549962240" }],

    start() {
        removeSection = ui.profileSections.add("mutual-group-dms", {
            label: "Mutual Group DMs",
        });
    },

    stop() {
        removeSection?.();
        removeSection = null;
    },

    commands: [
        {
            name: "mutualgdms",
            description: "List cached Group DMs shared with a user",
            usage: "/mutualgdms <userId>",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || "";
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /mutualgdms <userId>");
                    return { cancel: true };
                }
                const gdms = stores.channels().filter(ch => {
                    if (Number(ch?.type) !== 3) return false;
                    const ids: string[] = Array.isArray(ch.recipient_ids) ? ch.recipient_ids : [];
                    return ids.includes(userId);
                });
                const lines = gdms.map(ch => `• ${ch.name || `Group DM (${ch.id})`} (${(ch.recipient_ids?.length ?? 0) + 1} members)`);
                messages.sendBotMessage(
                    ctx.channelId,
                    lines.length ? `Mutual Group DMs with ${userId}:\n${lines.join("\n")}` : `No cached mutual Group DMs with ${userId}.`,
                );
                return { cancel: true };
            },
        },
    ],
});
