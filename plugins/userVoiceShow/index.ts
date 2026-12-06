const { OptionType, definePlugin, definePluginSettings, ui, stores, messages } = equicord;

const settings = definePluginSettings({
    showInUserProfileModal: {
        type: OptionType.BOOLEAN,
        description: "Show a user's Voice Channel indicator in their profile next to the name",
        default: true,
        restartNeeded: true,
    },
    showInMemberList: {
        type: OptionType.BOOLEAN,
        description: "Show a user's Voice Channel indicator in the member and DMs list",
        default: true,
        restartNeeded: true,
    },
    showInMessages: {
        type: OptionType.BOOLEAN,
        description: "Show a user's Voice Channel indicator in messages",
        default: true,
        restartNeeded: true,
    },
});

const cleanups: (() => void)[] = [];

definePlugin({
    name: "UserVoiceShow",
    description: "Shows an indicator when a user is in a Voice Channel",
    tags: ["Voice", "Appearance", "Friends"],
    authors: [
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "LordElias", id: "319460781567639554" },
        { name: "omaw", id: "1155026301791514655" },
    ],
    settings,

    start() {
        if (settings.store.showInMessages) {
            cleanups.push(ui.messageDecorations.add("user-voice-show", { label: "Voice Indicator" }));
        }
        if (settings.store.showInMemberList) {
            cleanups.push(ui.memberList.add("user-voice-show", { label: "Voice Indicator" }));
        }
        if (settings.store.showInUserProfileModal) {
            cleanups.push(ui.profileSections.add("user-voice-show", { label: "Voice Indicator" }));
        }
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "whereis",
            description: "Show which voice channel a user is currently connected to",
            usage: "/whereis <userId>",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /whereis <userId>");
                    return { cancel: true };
                }
                const vs = stores.voiceState(userId);
                if (!vs?.channel_id) {
                    messages.sendBotMessage(ctx.channelId, `User ${userId} is not in a tracked voice channel.`);
                    return { cancel: true };
                }
                const ch = stores.channel(String(vs.channel_id));
                const guild = vs.guild_id ? stores.guild(String(vs.guild_id)) : undefined;
                const chName = ch?.name || vs.channel_id;
                const gName = guild?.name ? ` in ${guild.name}` : "";
                messages.sendBotMessage(ctx.channelId, `User ${userId} is in <#${vs.channel_id}> (${chName})${gName}.`);
                return { cancel: true };
            },
        },
    ],
});
