const { OptionType, definePlugin, definePluginSettings, ui, gateway, stores, messages, RestAPI } = equicord;

const settings = definePluginSettings({
    showChatButton: { type: OptionType.BOOLEAN, default: true, description: "Whether you want to display the chat button", restartNeeded: true },
    showMuteButton: { type: OptionType.BOOLEAN, default: true, description: "Whether you want to display the mute button", restartNeeded: true },
    showDeafenButton: { type: OptionType.BOOLEAN, default: true, description: "Whether you want to display the deafen button", restartNeeded: true },
    muteSoundboard: { type: OptionType.BOOLEAN, default: true, description: "Toggles their soundboard upon clicking deafen button." },
    disableVideo: { type: OptionType.BOOLEAN, default: true, description: "Toggles their video upon clicking deafen button." },
    useServer: { type: OptionType.BOOLEAN, description: "Use server mute/deafen instead of local when you have permission.", default: false },
    serverSelf: { type: OptionType.BOOLEAN, description: "Deafen / Mute yourself on the server when using mute/deafen.", default: false },
    showButtonsSelf: {
        type: OptionType.SELECT,
        description: "Whether you want to display buttons for your own user. Same functionality as other button(s) except it'll open DMs panel and mute/deafen for yourself upon clicking button(s).",
        restartNeeded: true,
        options: [
            { label: "Display", value: "display", default: true },
            { label: "Hide", value: "hide" },
            { label: "Disable", value: "disable" },
        ],
    },
    whichNameToShow: {
        type: OptionType.SELECT,
        description: "Choose whether to show nickname or username in tooltip.",
        options: [
            { label: "Both", value: "both", default: true },
            { label: "Global Name", value: "global" },
            { label: "Username", value: "username" },
        ],
    },
    buttonPosition: {
        type: OptionType.SELECT,
        description: "Choose where to place voice buttons in the voice user row.",
        options: [
            { label: "Left", value: "left", default: true },
            { label: "Right", value: "right" },
        ],
    },
});

let removeSlot: (() => void) | null = null;

definePlugin({
    name: "VoiceButtons",
    description: "Quickly DM, mute, or deafen any user right from the voice-call panel.",
    tags: ["Servers", "Utility", "Voice"],
    authors: [
        { name: "nicola02nb", id: "257900031351193600" },
        { name: "omaw", id: "1155026301791514655" },
    ],
    settings,

    start() {
        removeSlot = ui.memberList.add("voice-buttons", {
            label: "Voice Quick Buttons",
            position: settings.store.buttonPosition,
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },

    commands: [
        {
            name: "vcmute",
            description: "Toggle self-mute/deafen or server-mute a user in voice chat",
            usage: "/vcmute [self|deaf|userId]",
            execute(ctx) {
                const target = (ctx.args[0] || "self").replace(/\D/g, "") || ctx.args[0] || "self";
                const me = stores.me();
                const myVs = me?.id ? stores.voiceState(me.id) : undefined;
                if (target === "self" || target === "deaf") {
                    if (!myVs?.channel_id) {
                        messages.sendBotMessage(ctx.channelId, "VoiceButtons: you are not currently in a voice channel.");
                        return { cancel: true };
                    }
                    const nextDeaf = target === "deaf" ? !myVs.self_deaf : Boolean(myVs.self_deaf);
                    const nextMute = target === "deaf" ? nextDeaf : !myVs.self_mute;
                    gateway.send(4, {
                        guild_id: myVs.guild_id ?? null,
                        channel_id: myVs.channel_id,
                        self_mute: nextMute,
                        self_deaf: nextDeaf,
                    });
                    return { cancel: true };
                }
                const gid = myVs?.guild_id || stores.channel(ctx.channelId)?.guild_id;
                if (gid && settings.store.useServer) {
                    void RestAPI.patch({ url: `/guilds/${gid}/members/${target}`, body: { mute: true } });
                }
                return { cancel: true };
            },
        },
    ],
});
