const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, RestAPI } = equicord;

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
let removeSlot: (() => void) | null = null;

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
                const [, cid, mid] = m;
                const cached = stores.message(cid, mid);
                if (cached) {
                    const who = cached.author?.username || "Unknown";
                    messages.sendBotMessage(ctx.channelId, `${who}: ${cached.content || "(no text)"}`);
                    return { cancel: true };
                }
                void RestAPI.get<any[]>({ url: `/channels/${cid}/messages`, query: { around: mid, limit: 1 } })
                    .then(res => {
                        const msg = Array.isArray(res.body) ? res.body.find(x => String(x?.id) === mid) ?? res.body[0] : undefined;
                        if (!msg) {
                            messages.sendBotMessage(ctx.channelId, "MessageLinkTooltip: message not found.");
                            return;
                        }
                        messages.sendBotMessage(ctx.channelId, `${msg.author?.username || "Unknown"}: ${msg.content || "(no text)"}`);
                    })
                    .catch(() => {
                        messages.sendBotMessage(ctx.channelId, "MessageLinkTooltip: failed to fetch linked message.");
                    });
                return { cancel: true };
            },
        },
    ],
});
