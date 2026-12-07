import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, RestAPI, native } = equicord;

const settings = definePluginSettings({
    findInServer: {
        description: "Attempt to find emoji of same name in server before using ID in settings (useful if no nitro)",
        type: OptionType.BOOLEAN,
        default: true,
    },
    emojiName: {
        description: "Emoji name (default (from Vencord Server): husk)",
        type: OptionType.STRING,
        default: "husk",
    },
    emojiID: {
        description: "Emoji ID (default (from Vencord Server): 1026532993923293184)",
        type: OptionType.STRING,
        default: "1026532993923293184",
    },
});

function resolveHuskEmoji(channelId: string): { name: string; id: string; } {
    const wantedName = (settings.store.emojiName || "husk").trim();
    const fallbackId = String(settings.store.emojiID || "1026532993923293184").trim();
    if (settings.store.findInServer) {
        const guildId = stores.channel(channelId)?.guild_id;
        const guild = guildId ? stores.guild(guildId) : undefined;
        const emojis: any[] = Array.isArray(guild?.emojis) ? guild.emojis : [];
        const match = emojis.find(e => typeof e?.name === "string" && e.name.toLowerCase() === wantedName.toLowerCase() && e.id);
        if (match) return { name: String(match.name), id: String(match.id) };
    }
    return { name: wantedName, id: fallbackId };
}

let removePopover: (() => void) | null = null;

definePlugin({
    name: "Husk",
    description: "Adds Husk button (check settings to change used emoji)",
    tags: ["Emotes", "Fun"],
    authors: [{ name: "nin0dev", id: "1395533040914141235" }],
    settings,

    start() {
        removePopover = ui.messagePopover.add("husk-react", {
            icon: "icons/ChatSmile.svg",
            tooltip: "React with Husk",
            label: "Husk",
            async onClick(event) {
                const channelId = event.channelId || "";
                const msg = await getContextMessage(event);
                const msgId = msg?.id;
                if (!channelId || !msgId) {
                    native.showToast?.("Husk: no message in context", "warning");
                    return;
                }
                const emoji = resolveHuskEmoji(channelId);
                const encoded = encodeURIComponent(`${emoji.name}:${emoji.id}`);
                void RestAPI.put(`/channels/${channelId}/messages/${msgId}/reactions/${encoded}/@me`)
                    .then(() => native.showToast?.(`Reacted with :${emoji.name}:`, "success"))
                    .catch(() => native.showToast?.("Husk: failed to add reaction", "danger"));
            },
        });
    },

    stop() {
        removePopover?.();
        removePopover = null;
    },

    commands: [
        {
            name: "husk",
            description: "React to a message (or latest message in this channel) with the configured Husk emoji",
            usage: "/husk [messageId]",
            execute(ctx) {
                const msgId = ctx.args[0] || stores.messages(ctx.channelId, 1)[0]?.id;
                if (!msgId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /husk <messageId>");
                    return { cancel: true };
                }
                const emoji = resolveHuskEmoji(ctx.channelId);
                const encoded = encodeURIComponent(`${emoji.name}:${emoji.id}`);
                void RestAPI.put(`/channels/${ctx.channelId}/messages/${msgId}/reactions/${encoded}/@me`).catch(() => {
                    messages.sendBotMessage(ctx.channelId, "Husk: failed to add reaction.");
                });
                return { cancel: true };
            },
        },
    ],
});
