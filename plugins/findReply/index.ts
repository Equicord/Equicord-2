import { getContextMessage } from "../viewRaw/messageContext";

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

function findEarliestReply(channelId: string, targetId: string, target = stores.message(channelId, targetId)): Record<string, any> | undefined {
    const all = stores.messages(channelId, 200);
    const targetAuthor = target?.author?.id;

    for (const msg of all) {
        if (!msg?.id || msg.id.length < targetId.length || (msg.id.length === targetId.length && msg.id <= targetId)) continue;
        if (msg.message_reference?.message_id === targetId) return msg;
        if (settings.store.includePings && targetAuthor && Array.isArray(msg.mentions)) {
            if (msg.mentions.some((u: any) => u?.id === targetAuthor)) return msg;
        }
        if (settings.store.includeAuthor && targetAuthor) {
            const ref = msg.referenced_message ?? all.find(candidate => candidate.id === msg.message_reference?.message_id);
            if (ref?.author?.id === targetAuthor) return msg;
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
            icon: "icons/ChatArrowRight.svg",
            tooltip: "Find Reply",
            label: "Find Reply",
            hideButtonIfNoReply: settings.store.hideButtonIfNoReply,
            async onClick(event) {
                if (!event.channelId || !event.messageId) {
                    native.showToast?.("FindReply: hover a message first or use /findreply <id>", "info");
                    return;
                }
                const target = await getContextMessage(event);
                const reference = target?.message_reference;
                const reply = (target ? findEarliestReply(event.channelId, event.messageId, target) : undefined)
                    ?? target?.referenced_message ?? (reference?.message_id
                        ? await getContextMessage({ channelId: reference.channel_id || event.channelId, messageId: reference.message_id })
                        : undefined);
                if (!reply?.id) {
                    native.showToast?.("FindReply: no cached reply found", "info");
                    return;
                }
                const guildId = event.guildId || stores.channel(event.channelId)?.guild_id || "@me";
                const url = `https://discord.com/channels/${reply.guild_id || guildId}/${reply.channel_id || event.channelId}/${reply.id}`;
                native.copyToClipboard?.(url);
                ui.modals.alert(
                    "Message Reply",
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
