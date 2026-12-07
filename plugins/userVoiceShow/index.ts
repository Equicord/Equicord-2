import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, gateway, native } = equicord;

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

async function handleVoiceIndicatorClick(event: Equicord.UiClickEvent): Promise<void> {
    let userId = event.userId;
    let fallbackAuthorName: string | undefined;
    if (!userId && event.messageId) {
        const msg = await getContextMessage(event);
        userId = msg?.author?.id;
        fallbackAuthorName = msg?.author?.global_name || msg?.author?.username;
    }
    if (!userId) {
        native.showToast?.("UserVoiceShow: no user selected.", "warning");
        return;
    }
    const user = stores.user(userId);
    const displayName = user?.global_name || user?.username || fallbackAuthorName || userId;
    const vs = stores.voiceState(userId);
    if (!vs?.channel_id) {
        native.showToast?.(`${displayName} is not currently in a tracked voice channel.`, "info");
        return;
    }
    const channelId = String(vs.channel_id);
    const ch = stores.channel(channelId);
    const guild = vs.guild_id ? stores.guild(String(vs.guild_id)) : undefined;
    const occupants = stores.voiceChannelUsers(channelId);
    const occupantNames = occupants
        .slice(0, 13)
        .map(o => {
            const uid = String(o?.user_id ?? o?.id ?? "");
            const u = uid ? stores.user(uid) : undefined;
            return u?.global_name || u?.username || uid;
        })
        .filter(Boolean);
    const overflow = occupants.length > 13 ? ` +${occupants.length - 13} more` : "";
    const flags: string[] = [];
    if (vs.self_mute || vs.mute) flags.push("Muted");
    if (vs.self_deaf || vs.deaf) flags.push("Deafened");
    if (vs.self_stream) flags.push("Streaming");
    if (vs.self_video) flags.push("Camera On");
    const chName = ch?.name || channelId;
    const lines = [
        `Channel: ${chName}${guild?.name ? ` (${guild.name})` : ""}`,
        `Participants (${occupants.length}): ${occupantNames.length ? `${occupantNames.join(", ")}${overflow}` : occupants.length}`,
        ...(flags.length ? [`Status: ${flags.join(", ")}`] : []),
    ];
    ui.modals.confirm({
        title: `${displayName} — Voice Channel`,
        body: lines.join("\n"),
        confirmText: "Join Voice Channel",
        onConfirm() {
            const myId = stores.me()?.id;
            const myVs = myId ? stores.voiceState(myId) : undefined;
            gateway.send(4, {
                guild_id: vs.guild_id ?? null,
                channel_id: channelId,
                self_mute: Boolean(myVs?.self_mute),
                self_deaf: Boolean(myVs?.self_deaf),
            });
            native.showToast?.(`Joining ${chName}…`, "success");
        },
    });
}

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
        const meta: Equicord.UiSlotMeta = {
            icon: "icons/VoiceNormal.svg",
            label: "Voice Channel",
            tooltip: "View or join user's Voice Channel",
            iconOnly: true,
            onClick: handleVoiceIndicatorClick,
        };
        if (settings.store.showInMessages) {
            cleanups.push(ui.messageDecorations.add("user-voice-show", meta));
        }
        if (settings.store.showInMemberList) {
            cleanups.push(ui.memberList.add("user-voice-show", meta));
        }
        if (settings.store.showInUserProfileModal) {
            cleanups.push(ui.nicknameIcons.add("user-voice-show", meta));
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
