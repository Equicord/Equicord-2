const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, RestAPI, native } = equicord;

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

const LINK_RE = /discord(?:app)?\.com\/channels\/[^/\s]+\/(\d+)\/(\d+)/;
const DISPLAY_MODES = ["auto", "compact", "cozy"] as const;
let removeSlot: (() => void) | null = null;

function previewLinkedMessage(cid: string, mid: string, onDone: (summary: string, ok: boolean) => void) {
    const cached = stores.message(cid, mid);
    if (cached) {
        const who = cached.author?.username || "Unknown";
        onDone(`${who}: ${cached.content || "(no text)"}`, true);
        return;
    }
    void RestAPI.get<any[]>({ url: `/channels/${cid}/messages`, query: { around: mid, limit: 1 } })
        .then(res => {
            const msg = Array.isArray(res.body) ? res.body.find(x => String(x?.id) === mid) ?? res.body[0] : undefined;
            if (!msg) {
                onDone("MessageLinkTooltip: message not found.", false);
                return;
            }
            onDone(`${msg.author?.username || "Unknown"}: ${msg.content || "(no text)"}`, true);
        })
        .catch(() => {
            onDone("MessageLinkTooltip: failed to fetch linked message.", false);
        });
}

definePlugin({
    name: "MessageLinkTooltip",
    description: "Adds a tooltip with a message preview when hovering over message links, replies, and forwarded messages.",
    tags: ["Appearance", "Chat"],
    authors: [{ name: "Kyuuhachi", id: "236588665420251137" }],
    settings,

    start() {
        removeSlot = ui.messageAccessories.add("message-link-tooltip", {
            label: "Message Link Tooltip",
            display: settings.store.display,
            onClick(event) {
                const msg = event.channelId && event.messageId
                    ? stores.message(event.channelId, event.messageId)
                    : undefined;
                let targetCid: string | undefined;
                let targetMid: string | undefined;

                const linkMatch = msg?.content ? String(msg.content).match(LINK_RE) : null;
                if (linkMatch) {
                    targetCid = linkMatch[1];
                    targetMid = linkMatch[2];
                } else if (msg?.message_reference?.channel_id && msg?.message_reference?.message_id) {
                    targetCid = String(msg.message_reference.channel_id);
                    targetMid = String(msg.message_reference.message_id);
                }

                if (targetCid && targetMid) {
                    previewLinkedMessage(targetCid, targetMid, (text, ok) => {
                        if (ok) ui.modals.alert("Linked Message Preview", text);
                        else native.showToast?.(text, "warning");
                    });
                    return;
                }

                const idx = DISPLAY_MODES.indexOf(settings.store.display as (typeof DISPLAY_MODES)[number]);
                const next = DISPLAY_MODES[(idx + 1) % DISPLAY_MODES.length];
                settings.store.display = next;
                native.showToast?.(`MessageLinkTooltip display style: ${next}`, "info");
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
                previewLinkedMessage(m[1], m[2], text => {
                    messages.sendBotMessage(ctx.channelId, text);
                });
                return { cancel: true };
            },
        },
    ],
});
