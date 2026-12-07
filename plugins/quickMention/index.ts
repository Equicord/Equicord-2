import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, ui, stores, messages, native } = equicord;

let removePopover: (() => void) | null = null;

definePlugin({
    name: "QuickMention",
    description: "Adds a quick mention button to the message actions bar",
    tags: ["Chat", "Shortcuts"],
    authors: [{ name: "kemo", id: "715746190813298788" }],

    start() {
        removePopover = ui.messagePopover.add("quick-mention", {
            icon: "icons/At.svg",
            tooltip: "Copy Mention",
            label: "Mention",
            async onClick(event) {
                const msg = await getContextMessage(event);
                const authorId = msg?.author?.id;
                if (!authorId) {
                    native.showToast?.("QuickMention: could not load the selected message’s author", "warning");
                    return;
                }
                const mention = `<@${authorId}>`;
                if (native.copyToClipboard?.(mention)) {
                    native.showToast?.(`Copied mention ${mention}`, "success");
                }
            },
        });
    },

    stop() {
        removePopover?.();
        removePopover = null;
    },

    commands: [
        {
            name: "qmention",
            description: "Copy the mention for the author of a message (or latest message in this channel)",
            usage: "/qmention [messageId]",
            execute(ctx) {
                const msgId = ctx.args[0];
                const msg = msgId
                    ? stores.message(ctx.channelId, msgId)
                    : stores.messages(ctx.channelId, 1)[0];
                const authorId = msg?.author?.id;
                if (!authorId) {
                    messages.sendBotMessage(ctx.channelId, "QuickMention: no cached message author found.");
                    return { cancel: true };
                }
                const mention = `<@${authorId}>`;
                native.copyToClipboard?.(mention);
                messages.sendBotMessage(ctx.channelId, `Copied mention: ${mention}`);
                return { cancel: true };
            },
        },
    ],
});
