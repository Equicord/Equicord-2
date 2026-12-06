const { OptionType, definePlugin, definePluginSettings, gateway, stores, ui, native } = equicord;

interface FollowedUser {
    userId: string;
    lastChannelId: string | null;
}

let followed: FollowedUser | null = null;

const settings = definePluginSettings({
    onlyWhenInVoice: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Only follow the user when you are in a voice channel",
    },
    leaveWhenUserLeaves: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Leave the voice channel when the user leaves. (That can cause you to sometimes enter infinite leave/join loop)",
    },
});

function isFriend(userId: string): boolean {
    const rel = stores.relationship(userId);
    return rel?.type === 1;
}

definePlugin({
    name: "FollowVoiceUser",
    description: "Follow a friend in voice chat.",
    tags: ["Voice"],
    authors: [{ name: "TheArmagan", id: "707309693449535599" }],
    settings,

    start() {
        ui.contextMenus.add("user-context", {
            id: "fvu-follow-user",
            label: "Follow User",
        });
    },

    stop() {
        followed = null;
    },

    gateway: {
        VOICE_STATE_UPDATE(vs: { user_id?: string; channel_id?: string | null; guild_id?: string | null }) {
            if (!followed || vs?.user_id !== followed.userId) return;
            if (!isFriend(followed.userId)) return;
            const me = stores.me();
            const myState = me?.id ? stores.voiceState(me.id) : undefined;
            if (settings.store.onlyWhenInVoice && !myState?.channel_id) return;

            if (vs.channel_id && vs.channel_id !== followed.lastChannelId) {
                followed.lastChannelId = vs.channel_id;
                gateway.send(4, {
                    guild_id: vs.guild_id ?? null,
                    channel_id: vs.channel_id,
                    self_mute: Boolean(myState?.self_mute),
                    self_deaf: Boolean(myState?.self_deaf),
                });
                native.showToast?.(`FollowVoiceUser: following into <#${vs.channel_id}>`);
            } else if (!vs.channel_id && settings.store.leaveWhenUserLeaves && myState?.channel_id) {
                followed.lastChannelId = null;
                gateway.send(4, {
                    guild_id: myState.guild_id ?? null,
                    channel_id: null,
                    self_mute: Boolean(myState.self_mute),
                    self_deaf: Boolean(myState.self_deaf),
                });
            }
        },
    },

    commands: [
        {
            name: "follow",
            description: "Follow a friend across voice channels (usage: /follow <userId> or /follow stop)",
            usage: "/follow <userId|stop>",
            execute(ctx) {
                const arg = (ctx.args[0] ?? "").replace(/[<@!>]/g, "").trim();
                if (!arg || arg.toLowerCase() === "stop" || arg.toLowerCase() === "off") {
                    followed = null;
                    return { reply: "FollowVoiceUser: stopped following." };
                }
                if (!/^\d{17,20}$/.test(arg)) return { reply: "Usage: /follow <userId|@user|stop>" };
                followed = { userId: arg, lastChannelId: null };
                return { reply: `FollowVoiceUser: now following user ${arg}.` };
            },
        },
    ],
});
