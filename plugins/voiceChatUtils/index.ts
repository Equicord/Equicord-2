const { OptionType, definePlugin, definePluginSettings, RestAPI, native } = equicord;

const settings = definePluginSettings({
    waitAfter: {
        type: OptionType.SLIDER,
        description: "Amount of API actions to perform before waiting (to avoid rate limits)",
        default: 5,
        markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20],
    },
    waitSeconds: {
        type: OptionType.SLIDER,
        description: "Time to wait between each action (in seconds)",
        default: 2,
        markers: [1, 1.5, 2, 2.5, 3, 3.5, 4, 4.5, 5, 5.5, 6, 6.5, 7, 7.5, 8, 8.5, 9, 9.5, 10],
    },
});

let selfId: string | null = null;
const userVoice = new Map<string, { guildId: string; channelId: string }>();

async function runBulkPatch(guildId: string, userIds: string[], body: Record<string, Equicord.Json>, label: string): Promise<void> {
    const batch = Math.max(1, Math.round(Number(settings.store.waitAfter) || 5));
    const waitMs = Math.max(0, (Number(settings.store.waitSeconds) || 2) * 1000);
    let count = 0;
    for (const uid of userIds) {
        await RestAPI.patch({ url: `/guilds/${guildId}/members/${uid}`, body }).catch(() => {});
        count++;
        if (count % batch === 0 && count < userIds.length && waitMs > 0) {
            await new Promise(resolve => setTimeout(resolve, waitMs));
        }
    }
    native.showToast?.(`VoiceChatUtilities: ${label} ${count} user(s).`);
}

definePlugin({
    name: "VoiceChatUtilities",
    description: "This plugin allows you to perform multiple actions on an entire channel (move, mute, disconnect, etc.) (originally by dutake)",
    authors: [
        { name: "D3SOX", id: "201052085641281538" },
        { name: "nickwoah", id: "644298972420374528" },
    ],
    tags: ["Chat", "Servers", "Voice"],
    settings,

    stop() {
        selfId = null;
        userVoice.clear();
    },

    gateway: {
        READY(data: { user?: { id?: string }; guilds?: { id?: string; voice_states?: { user_id?: string; channel_id?: string }[] }[] }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            userVoice.clear();
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (typeof g?.id !== "string" || !Array.isArray(g.voice_states)) continue;
                    for (const vs of g.voice_states) {
                        if (typeof vs?.user_id === "string" && typeof vs?.channel_id === "string") {
                            userVoice.set(vs.user_id, { guildId: g.id, channelId: vs.channel_id });
                        }
                    }
                }
            }
        },
        VOICE_STATE_UPDATE(vs: { user_id?: string; guild_id?: string; channel_id?: string | null }) {
            if (typeof vs?.user_id !== "string") return;
            if (typeof vs.channel_id === "string" && typeof vs.guild_id === "string") {
                userVoice.set(vs.user_id, { guildId: vs.guild_id, channelId: vs.channel_id });
            } else {
                userVoice.delete(vs.user_id);
            }
        },
    },

    onBeforeMessageSend(_channelId, message) {
        const raw = message.content?.trim();
        if (!raw || !raw.startsWith("/vc")) return;
        const m = raw.match(/^\/(vcmove|vcmuteall|vcunmuteall|vcdeafenall|vcundeafenall|vcdisconnectall)(?:\s+(\d+))?$/i);
        if (!m) return;

        const selfState = selfId ? userVoice.get(selfId) : undefined;
        if (!selfState) {
            native.showToast?.("VoiceChatUtilities: join a server voice channel first.");
            return { cancel: true };
        }
        const targets: string[] = [];
        for (const [uid, st] of userVoice) {
            if (st.guildId === selfState.guildId && st.channelId === selfState.channelId) {
                targets.push(uid);
            }
        }
        const cmd = m[1].toLowerCase();
        if (cmd === "vcmove") {
            const dest = m[2];
            if (!dest) {
                native.showToast?.("VoiceChatUtilities: usage /vcmove <targetChannelId>");
                return { cancel: true };
            }
            runBulkPatch(selfState.guildId, targets, { channel_id: dest }, "moved");
        } else if (cmd === "vcmuteall") {
            runBulkPatch(selfState.guildId, targets, { mute: true }, "muted");
        } else if (cmd === "vcunmuteall") {
            runBulkPatch(selfState.guildId, targets, { mute: false }, "unmuted");
        } else if (cmd === "vcdeafenall") {
            runBulkPatch(selfState.guildId, targets, { deaf: true }, "deafened");
        } else if (cmd === "vcundeafenall") {
            runBulkPatch(selfState.guildId, targets, { deaf: false }, "undeafened");
        } else if (cmd === "vcdisconnectall") {
            runBulkPatch(selfState.guildId, targets, { channel_id: null }, "disconnected");
        }
        return { cancel: true };
    },
});
