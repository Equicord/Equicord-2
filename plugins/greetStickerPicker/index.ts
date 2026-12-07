const { OptionType, RestAPI, definePlugin, definePluginSettings, native, stores, ui } = equicord;

const settings = definePluginSettings({
    greetMode: {
        type: OptionType.SELECT,
        options: [
            { label: "Greet (you can only greet 3 times)", value: "Greet", default: true },
            { label: "Normal Message (you can greet spam)", value: "Message" },
        ],
        description: "Choose the greet mode",
    },
    multiGreetChoices: {
        type: OptionType.STRING,
        description: "Sticker IDs to use when sending from a message's context menu. Separate multiple IDs with commas.",
        default: "749054660769218631",
    },
    unholyMultiGreetEnabled: {
        type: OptionType.BOOLEAN,
        description: "Allow up to three stickers in normal message mode",
        default: false,
    },
});

let removeMenu: (() => void) | undefined;
let active = false;

function sendStickers(channelId: string, rawIds: string, replyId?: string) {
    const ids = [...new Set(rawIds.split(/[\s,]+/).filter(Boolean))];
    const normalMessage = settings.store.greetMode === "Message"
        || (settings.store.unholyMultiGreetEnabled && ids.length > 1);
    const limit = settings.store.unholyMultiGreetEnabled && normalMessage ? 3 : 1;
    if (!ids.length || ids.length > limit || ids.some(id => !/^\d{17,20}$/.test(id))) {
        native.showToast?.(`Choose ${limit === 1 ? "one valid sticker ID" : "up to three valid sticker IDs"}.`, "warning");
        return;
    }
    const guildId = stores.channel(channelId)?.guild_id;
    const messageReference = replyId
        ? {
            type: 0,
            channel_id: channelId,
            message_id: replyId,
            ...(guildId ? { guild_id: guildId } : {}),
        }
        : undefined;
    const body = {
        ...(normalMessage ? { content: "", tts: false } : {}),
        sticker_ids: ids,
        ...(messageReference ? { message_reference: messageReference, allowed_mentions: { parse: [], replied_user: true } } : {}),
    };
    void RestAPI.post({
        url: `/channels/${channelId}/${normalMessage ? "messages" : "greet"}`,
        body,
    }).catch(() => {
        if (active) native.showToast?.("Discord could not send the selected greet sticker.", "warning");
    });
}

definePlugin({
    name: "GreetStickerPicker",
    description: "Allows you to use any greet sticker instead of only the random one by right-clicking the 'Wave to say hi!' button",
    tags: ["Emotes", "Customisation"],
    authors: [{ name: "V", id: "343383572805058560" }],
    settings,

    start() {
        active = true;
        removeMenu = ui.contextMenus.add("message", {
            id: "greet-with-sticker",
            label: "Reply with greet sticker",
            icon: "icons/Sticker.svg",
            onClick(event) {
                const { channelId, messageId } = event;
                if (!channelId || !messageId) return;
                const choices = settings.store.multiGreetChoices;
                ui.modals.confirm({
                    title: "Reply with greet sticker",
                    body: `Send your configured sticker reply?\n${choices}`,
                    confirmText: "Send sticker",
                    onConfirm() { if (active) sendStickers(channelId, choices, messageId); },
                });
            },
        });
    },

    stop() {
        active = false;
        removeMenu?.();
        removeMenu = undefined;
    },

    commands: [{
        name: "greetsticker",
        usage: "/greetsticker <sticker ID> [sticker IDs]",
        description: "Greet this channel with a selected Discord sticker",
        execute(ctx) {
            sendStickers(ctx.channelId, ctx.rawArgs.trim() || settings.store.multiGreetChoices);
            return { cancel: true };
        },
    }],
});
