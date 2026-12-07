const { definePlugin, ui, stores, messages, native } = equicord;

let removeSection: (() => void) | null = null;

function recipientIds(channel: Record<string, any>): string[] {
    if (Array.isArray(channel.recipient_ids)) return channel.recipient_ids.map(String);
    return Array.isArray(channel.recipients) ? channel.recipients.map(recipient => String(recipient.id)) : [];
}

function findMutualGroupDMs(userId: string) {
    return stores.channels()
        .filter(channel => channel.type === 3 && recipientIds(channel).includes(userId))
        .sort((a, b) => String(b.last_message_id ?? b.id).localeCompare(
            String(a.last_message_id ?? a.id), undefined, { numeric: true },
        ));
}

function formatGroupDMLines(gdms: Record<string, any>[]): string[] {
    return gdms.map(channel => {
        const ids = recipientIds(channel);
        const names = ids.map(id => {
            const user = stores.user(id);
            return stores.relationship(id)?.nickname || user?.global_name || user?.username || id;
        });
        return `${channel.name || names.join(", ")} · ${ids.length + 1} members`;
    });
}

definePlugin({
    name: "MutualGroupDMs",
    description: "Shows mutual group dms in profiles",
    tags: ["Friends", "Appearance"],
    authors: [{ name: "amia", id: "142007603549962240" }],

    start() {
        removeSection = ui.profileSections.add("mutual-group-dms", {
            icon: "icons/Friends.svg",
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
                if (user?.bot || userId === stores.me()?.id) return;
                const label = String(user?.global_name || user?.username || userId);
                const gdms = findMutualGroupDMs(userId);
                if (!gdms.length) {
                    native.showToast?.(`No cached mutual Group DMs with ${label}.`, "info");
                    return;
                }
                const lines = formatGroupDMLines(gdms);
                ui.profileSections.update("mutual-group-dms", { tooltip: "View shared group conversations" });
                ui.modals.confirm({
                    title: `Mutual Group DMs with ${label} (${gdms.length})`,
                    body: lines.join("\n"),
                    confirmText: "Open Most Recent Group",
                    onConfirm() {
                        native.openExternal?.(`https://discord.com/channels/@me/${gdms[0].id}`);
                    },
                });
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
