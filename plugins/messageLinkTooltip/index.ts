import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, messages, userSettings, native, styles } = equicord;

const STYLE_ID = "message-link-tooltip";
const STYLE_CSS = `
.c98-message-link-tooltip {
    width: max-content;
    max-width: 80vw;
}
`;

let removeSlot: (() => void) | null = null;
let removeStyle: (() => void) | null = null;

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
        default: "auto",
        options: [
            { label: "Same as message", value: "auto", default: true },
            { label: "Compact", value: "compact" },
            { label: "Cozy", value: "cozy" },
        ],
        onChange(value) {
            if (removeSlot) ui.messageAccessories.update("message-link-tooltip", { display: value });
        },
    },
});

const LINK_RE = /https?:\/\/(?:\w+\.)?discord(?:app)?\.com\/channels\/(?:@me|\d{17,20})\/(\d{17,20})\/(\d{17,20})/i;

function isCompactDisplay(): boolean {
    if (settings.store.display === "compact") return true;
    if (settings.store.display === "cozy") return false;
    return Boolean(userSettings.get("messageDisplayCompact", false));
}

function summarize(message: Record<string, any>): string {
    const author = message.author?.global_name || message.author?.username || "Unknown author";
    const content = message.content || (Array.isArray(message.attachments) && message.attachments.length
        ? `[${message.attachments.length} attachment(s)]`
        : "(no text)");
    return isCompactDisplay() ? `${author}: ${content}` : `${author}\n\n${content}`;
}

definePlugin({
    name: "MessageLinkTooltip",
    description: "Adds a tooltip with a message preview when hovering over message links, replies, and forwarded messages.",
    tags: ["Appearance", "Chat"],
    authors: [{ name: "Kyuuhachi", id: "236588665420251137" }],
    settings,

    start() {
        removeStyle = styles.register(STYLE_ID, STYLE_CSS);
        removeSlot = ui.messageAccessories.add("message-link-tooltip", {
            icon: "icons/Link.svg",
            label: "Message Link Tooltip",
            tooltip: "Preview linked, replied, or forwarded message",
            display: settings.store.display,
            async onClick(event) {
                const msg = await getContextMessage(event);
                if (!msg) {
                    native.showToast?.("No message data available.", "info");
                    return;
                }

                const link = settings.store.onLink ? String(msg.content ?? "").match(LINK_RE) : null;
                const reference = msg.message_reference;
                const isForward = reference?.type === 1 || (Array.isArray(msg.message_snapshots) && msg.message_snapshots.length > 0);
                let preview: Record<string, any> | undefined;

                if (link) {
                    preview = await getContextMessage({ channelId: link[1], messageId: link[2] });
                }
                if (!preview && isForward && settings.store.onForward) {
                    if (reference?.channel_id && reference?.message_id) {
                        preview = await getContextMessage({
                            channelId: reference.channel_id,
                            messageId: reference.message_id,
                        });
                    }
                    preview ??= msg.message_snapshots?.[0]?.message;
                }
                if (!preview && !isForward && settings.store.onReply && reference?.message_id) {
                    preview = msg.referenced_message ?? await getContextMessage({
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
        removeStyle?.();
        removeStyle = null;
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
