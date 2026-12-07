import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, messages, native } = equicord;

const settings = definePluginSettings({
    onLink: {
        description: "Show tooltip when hovering over message links",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
    onReply: {
        description: "Show tooltip when hovering over message replies",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
    onForward: {
        description: "Show tooltip when hovering over forwarded messages",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
    display: {
        description: "Display style",
        type: OptionType.SELECT,
        options: [
            { label: "Same as message", value: "auto", default: true },
            { label: "Compact", value: "compact" },
            { label: "Cozy", value: "cozy" },
        ],
    },
});

const LINK_RE = /https:\/\/(?:(?:canary|ptb)\.)?discord(?:app)?\.com\/channels\/(?:@me|\d+)\/(\d+)\/(\d+)/i;
let removeSlot: (() => void) | null = null;

function summarize(message: Record<string, any>): string {
    const author = message.author?.global_name || message.author?.username || "Unknown author";
    const content = message.content || "(no text)";
    return settings.store.display === "cozy" ? `${author}\n\n${content}` : `${author}: ${content}`;
}

definePlugin({
    name: "MessageLinkTooltip",
    description: "Adds a tooltip with a message preview when hovering over message links, replies, and forwarded messages.",
    tags: ["Appearance", "Chat"],
    authors: [{ name: "Kyuuhachi", id: "236588665420251137" }],
    settings,

    start() {
        removeSlot = ui.messageAccessories.add("message-link-tooltip", {
            icon: "icons/Link.svg",
            label: "Message Link Tooltip",
            display: settings.store.display,
            async onClick(event) {
                const msg = await getContextMessage(event);
                const link = settings.store.onLink ? String(msg?.content ?? "").match(LINK_RE) : null;
                const reference = msg?.message_reference;
                let preview = settings.store.onForward ? msg?.message_snapshots?.[0]?.message : undefined;
                if (link) {
                    preview = await getContextMessage({ channelId: link[1], messageId: link[2] });
                } else if (!preview && settings.store.onReply && reference?.message_id) {
                    preview = msg?.referenced_message ?? await getContextMessage({
                        channelId: reference.channel_id || event.channelId,
                        messageId: reference.message_id,
                    });
                }
                if (preview) ui.modals.alert("Linked Message Preview", summarize(preview));
                else native.showToast?.("No linked message preview available.", "info");
            },
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },

    commands: [
        {
            name: "peeklink",
            description: "Preview a Discord message link without navigating to it",
            usage: "/peeklink <discordMessageUrl>",
            execute(ctx) {
                const m = ctx.rawArgs.match(LINK_RE);
                if (!m) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /peeklink <https://discord.com/channels/...>");
                    return { cancel: true };
                }
                void getContextMessage({ channelId: m[1], messageId: m[2] }).then(message => {
                    messages.sendBotMessage(ctx.channelId, message ? summarize(message) : "Could not load the linked message.");
                });
                return { cancel: true };
            },
        },
    ],
});
