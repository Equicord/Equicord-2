const { OptionType, definePlugin, definePluginSettings, gateway, stores, ui, notices, native } = equicord;

const NOTIFICATION_AUDIO_URL = "https://raw.githubusercontent.com/Equicord/Equibored/main/sounds/waitForSlot/notification.mp3";

function joinVoice(channel: Record<string, any>) {
    const me = stores.me();
    const current = me?.id ? stores.voiceState(me.id) : undefined;
    gateway.send(4, {
        guild_id: channel.guild_id,
        channel_id: channel.id,
        self_mute: Boolean(current?.self_mute),
        self_deaf: Boolean(current?.self_deaf),
    });
}

let waitingChannelId: string | null = null;
let removeMenu: (() => void) | null = null;

const settings = definePluginSettings({
    autoJoin: {
        type: OptionType.BOOLEAN,
        description: "Join the channel immediately instead of showing a notice.",
        default: false,
    },
    notificationSound: {
        type: OptionType.BOOLEAN,
        description: "Play a sound when a slot becomes available.",
        default: true,
    },
});

definePlugin({
    name: "WaitForSlot",
    description: "Automatically join a full voice channel when a slot opens.",
    tags: ["Servers", "Utility", "Voice"],
    authors: [
        { name: "omaw", id: "1155026301791514655" },
        { name: "prism", id: "390884143749136386" },
    ],
    settings,

    start() {
        removeMenu = ui.contextMenus.add("channel-context", {
            icon: "icons/Hourglass.svg",
            id: "vc-wait-for-slot",
            label: "Join Queue",
            onClick(event) {
                const channelId = event.channelId;
                const ch = channelId && stores.channel(channelId);
                if (!channelId || !ch || Number(ch.type) !== 2 || !ch.guild_id) {
                    native.showToast?.("Right-click a server voice channel to join its queue.", "warning");
                    return;
                }
                const chName = ch.name || channelId;
                if (waitingChannelId === channelId) {
                    waitingChannelId = null;
                    native.showToast?.(`WaitForSlot: left queue for ${chName}.`, "info");
                    return;
                }
                const limit = Number(ch.user_limit ?? 0);
                const occupants = stores.voiceChannelUsers(channelId);
                if (!limit || occupants.length < limit) {
                    native.showToast?.(`There is already room in ${chName}.`, "info");
                    return;
                }
                waitingChannelId = channelId;
                native.showToast?.(
                    `WaitForSlot: queued for ${chName} (${occupants.length}/${limit} users). Click again to cancel.`,
                    "success",
                );
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
        waitingChannelId = null;
    },

    gateway: {
        VOICE_STATE_UPDATE() {
            if (!waitingChannelId) return;
            const ch = stores.channel(waitingChannelId);
            if (!ch) {
                waitingChannelId = null;
                return;
            }
            const limit = Number(ch.user_limit ?? 0);
            const occupants = stores.voiceChannelUsers(waitingChannelId);
            if (limit > 0 && occupants.length >= limit) return;

            const targetId = waitingChannelId;
            waitingChannelId = null;
            if (settings.store.notificationSound) native.playAudio?.(NOTIFICATION_AUDIO_URL);
            if (settings.store.autoJoin) {
                joinVoice(ch);
                native.showToast?.(`WaitForSlot: slot opened in ${ch.name || targetId}, joining!`);
            } else {
                notices.show({
                    type: "INFO",
                    message: `A slot opened in ${ch.name || targetId}!`,
                    buttonText: "Join",
                    onOkClick() {
                        joinVoice(ch);
                        native.showToast?.(`WaitForSlot: joining ${ch.name || targetId}!`, "success");
                    },
                });
                native.showToast?.(`WaitForSlot: a slot opened in ${ch.name || targetId}!`);
            }
        },
    },

    commands: [
        {
            name: "waitforslot",
            description: "Wait for a free slot in a full voice channel (usage: /waitforslot <channelId|cancel>)",
            usage: "/waitforslot <channelId|cancel>",
            execute(ctx) {
                const arg = (ctx.args[0] ?? "").replace(/[<#>]/g, "").trim();
                if (!arg || arg.toLowerCase() === "cancel" || arg.toLowerCase() === "stop") {
                    waitingChannelId = null;
                    return { reply: "WaitForSlot: left voice queue." };
                }
                if (!/^\d{17,20}$/.test(arg)) return { reply: "Usage: /waitforslot <channelId|cancel>" };
                const channel = stores.channel(arg);
                if (!channel || Number(channel.type) !== 2 || !channel.guild_id) return { reply: "Select a server voice channel." };
                const limit = Number(channel.user_limit);
                if (!limit || stores.voiceChannelUsers(arg).length < limit) return { reply: "That voice channel already has space." };
                waitingChannelId = arg;
                return { reply: `WaitForSlot: waiting for an open slot in voice channel ${arg}.` };
            },
        },
    ],
});
