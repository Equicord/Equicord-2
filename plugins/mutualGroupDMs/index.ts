const { definePlugin, ui, stores, messages, native } = equicord;

let removeSection: (() => void) | null = null;

function findMutualGroupDMs(userId: string) {
    return stores.channels().filter(ch => {
        if (Number(ch?.type) !== 3) return false;
        const ids: string[] = Array.isArray(ch.recipient_ids) ? ch.recipient_ids.map(String) : [];
        return ids.includes(userId);
    });
}

function formatGroupDMLines(gdms: Record<string, any>[]): string[] {
    return gdms.map(ch => `• ${ch.name || `Group DM (${ch.id})`} (${(ch.recipient_ids?.length ?? 0) + 1} members)`);
}

definePlugin({
    name: "MutualGroupDMs",
    description: "Shows mutual group dms in profiles",
    tags: ["Friends", "Appearance"],
    authors: [{ name: "amia", id: "142007603549962240" }],

    start() {
        removeSection = ui.profileSections.add("mutual-group-dms", {
            label: "Mutual Group DMs",
            onClick(event) {
                const userId = event.userId
                    || (event.channelId && event.messageId
                        ? String(stores.message(event.channelId, event.messageId)?.author?.id ?? "")
                        : "");
                if (!userId) {
                    native.showToast?.("MutualGroupDMs: no user selected.", "warning");
                    return;
                }
                const user = stores.user(userId);
                const label = String(user?.global_name || user?.username || userId);
                const gdms = findMutualGroupDMs(userId);
                if (!gdms.length) {
                    native.showToast?.(`No cached mutual Group DMs with ${label}.`, "info");
                    return;
                }
                const lines = formatGroupDMLines(gdms);
                ui.modals.alert(`Mutual Group DMs with ${label} (${gdms.length})`, lines.join("\n"));
            },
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
                const lines = formatGroupDMLines(findMutualGroupDMs(userId));
                messages.sendBotMessage(
                    ctx.channelId,
                    lines.length ? `Mutual Group DMs with ${userId}:\n${lines.join("\n")}` : `No cached mutual Group DMs with ${userId}.`,
                );
                return { cancel: true };
            },
        },
    ],
});
