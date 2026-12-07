const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const settings = definePluginSettings({
    includePings: {
        type: OptionType.BOOLEAN,
        description: "Will also search for messages that @ the author directly",
        default: false,
        restartNeeded: false,
    },
    includeAuthor: {
        type: OptionType.BOOLEAN,
        description: "Will also search for messages that reply to the author in general, not just that exact message",
        default: false,
        restartNeeded: false,
    },
    hideButtonIfNoReply: {
        type: OptionType.BOOLEAN,
        description: "Hides the button if there are no replies to the message",
        default: true,
        restartNeeded: true,
    },
});

function findEarliestReply(channelId: string, targetId: string): Record<string, any> | undefined {
    const all = stores.messages(channelId, 200);
    const target = stores.message(channelId, targetId);
    const targetAuthor = target?.author?.id;
    let passedTarget = false;

    for (const msg of all) {
        if (!msg) continue;
        if (msg.id === targetId) {
            passedTarget = true;
            continue;
        }
        if (!passedTarget && target) continue;
        if (msg.message_reference?.message_id === targetId) return msg;
        if (settings.store.includePings && targetAuthor && Array.isArray(msg.mentions)) {
            if (msg.mentions.some((u: any) => u?.id === targetAuthor)) return msg;
        }
        if (settings.store.includeAuthor && targetAuthor && msg.referenced_message?.author?.id === targetAuthor) {
            return msg;
        }
    }
    return undefined;
}

let removePopover: (() => void) | null = null;

definePlugin({
    name: "FindReply",
    description: "Jumps to the earliest reply to a message in a channel (lets you follow past conversations more easily).",
    tags: ["Chat", "Shortcuts"],
    authors: [{ name: "newwares", id: "421405303951851520" }],
    settings,

    start() {
        removePopover = ui.messagePopover.add("find-reply", {
            label: "Find Reply",
            hideButtonIfNoReply: settings.store.hideButtonIfNoReply,
            onClick(event) {
                if (!event.channelId || !event.messageId) {
                    native.showToast?.("FindReply: hover a message first or use /findreply <id>", "info");
                    return;
                }
                const reply = findEarliestReply(event.channelId, event.messageId);
                if (!reply?.id) {
                    native.showToast?.("FindReply: no cached reply found", "info");
                    return;
                }
                const guildId = event.guildId || stores.channel(event.channelId)?.guild_id || "@me";
                const url = `https://discord.com/channels/${guildId}/${event.channelId}/${reply.id}`;
                native.copyToClipboard?.(url);
                ui.modals.alert(
                    "Earliest Reply (Link Copied)",
                    `${reply.author?.username || "User"}: ${reply.content || "(attachment)"}\n\n${url}`,
                );
            },
        });
    },

    stop() {
        removePopover?.();
        removePopover = null;
    },

    commands: [
        {
            name: "findreply",
            description: "Find the earliest cached reply to a message in this channel",
            usage: "/findreply <messageId>",
            execute(ctx) {
                const targetId = (ctx.args[0] || "").trim();
                if (!targetId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /findreply <messageId>");
                    return { cancel: true };
                }
                const reply = findEarliestReply(ctx.channelId, targetId);
                if (!reply?.id) {
                    messages.sendBotMessage(ctx.channelId, `No cached reply found for message ${targetId}.`);
                    return { cancel: true };
                }
                const guildId = stores.channel(ctx.channelId)?.guild_id || "@me";
                const url = `https://discord.com/channels/${guildId}/${ctx.channelId}/${reply.id}`;
                native.copyToClipboard?.(url);
                messages.sendBotMessage(ctx.channelId, `Earliest reply to ${targetId}: ${url}`);
                return { cancel: true };
            },
        },
    ],
});
