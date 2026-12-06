const { OptionType, definePlugin, definePluginSettings, native, storage } = equicord;

const VOICE_KEY = "selectedVoice";

let selfId: string | null = null;
const userChannels = new Map<string, string>();
const userMute = new Map<string, boolean>();
const userDeaf = new Map<string, boolean>();
const userNames = new Map<string, string>();
const channelNames = new Map<string, string>();

function cleanName(name: string): string {
    if (!settings.store.latinOnly) return name;
    return name.replace(/[^\p{Script=Latin}\d\s._-]/gu, "").trim() || name;
}

function formatTemplate(template: string, user: string, channel: string): string {
    return template
        .replace(/\{\{USER\}\}/gi, cleanName(user))
        .replace(/\{\{DISPLAY_NAME\}\}/gi, cleanName(user))
        .replace(/\{\{NICKNAME\}\}/gi, cleanName(user))
        .replace(/\{\{CHANNEL\}\}/gi, cleanName(channel))
        .trim();
}

function narrate(text: string): void {
    if (!text) return;
    const voice = storage.get<string>(VOICE_KEY, "");
    native.speak?.(text, Number(settings.store.rate) || 1, Number(settings.store.volume) || 1, voice);
}

const settings = definePluginSettings({
    voice: {
        type: OptionType.COMPONENT,
        description: "Choose a narrator voice (OS voice name, leave empty for system default)",
        render: (): Equicord.UiNode => {
            const voice = storage.get<string>(VOICE_KEY, "");
            return {
                type: "card",
                gap: 8,
                padding: 10,
                bordered: true,
                children: [
                    { type: "heading", title: "Narrator Voice", description: "System TTS voice name (e.g. Samantha, Alex, Daniel — blank uses system default)." },
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            { type: "input", id: "vcn-voice", value: voice, placeholder: "System Default", action: "setVoice" },
                            { type: "button", id: "vcn-test", label: "Test Voice", variant: "primary", size: "small", action: "test" },
                        ],
                    },
                ],
            };
        },
        onAction: (action, value) => {
            if (action === "setVoice") {
                storage.set(VOICE_KEY, (value ?? "").trim());
            } else if (action === "test") {
                narrate(formatTemplate(settings.store.joinMessage, "Equicord", "General"));
            }
        },
    },
    volume: {
        type: OptionType.SLIDER,
        description: "Narrator Volume",
        default: 1,
        markers: [0, 0.25, 0.5, 0.75, 1],
    },
    rate: {
        type: OptionType.SLIDER,
        description: "Narrator Speed",
        default: 1,
        markers: [0.1, 0.5, 1, 2, 5, 10],
    },
    sayOwnName: {
        description: "Say own name",
        type: OptionType.BOOLEAN,
        default: false,
    },
    latinOnly: {
        description: "Strip non latin characters from names before saying them",
        type: OptionType.BOOLEAN,
        default: false,
    },
    joinMessage: {
        type: OptionType.STRING,
        description: "Join Message",
        default: "{{USER}} joined",
    },
    leaveMessage: {
        type: OptionType.STRING,
        description: "Leave Message",
        default: "{{USER}} left",
    },
    moveMessage: {
        type: OptionType.STRING,
        description: "Move Message",
        default: "{{USER}} moved to {{CHANNEL}}",
    },
    muteMessage: {
        type: OptionType.STRING,
        description: "Mute Message (only self for now)",
        default: "{{USER}} muted",
    },
    unmuteMessage: {
        type: OptionType.STRING,
        description: "Unmute Message (only self for now)",
        default: "{{USER}} unmuted",
    },
    deafenMessage: {
        type: OptionType.STRING,
        description: "Deafen Message (only self for now)",
        default: "{{USER}} deafened",
    },
    undeafenMessage: {
        type: OptionType.STRING,
        description: "Undeafen Message (only self for now)",
        default: "{{USER}} undeafened",
    },
});

function recordGuild(g: Record<string, any>): void {
    if (Array.isArray(g?.channels)) {
        for (const ch of g.channels) {
            if (typeof ch?.id === "string" && typeof ch?.name === "string") channelNames.set(ch.id, ch.name);
        }
    }
    if (Array.isArray(g?.members)) {
        for (const m of g.members) {
            if (typeof m?.user?.id === "string") {
                userNames.set(m.user.id, m.nick || m.user.global_name || m.user.username || m.user.id);
            }
        }
    }
    if (Array.isArray(g?.voice_states)) {
        for (const vs of g.voice_states) {
            if (typeof vs?.user_id === "string" && typeof vs?.channel_id === "string") {
                userChannels.set(vs.user_id, vs.channel_id);
                userMute.set(vs.user_id, Boolean(vs.self_mute || vs.mute));
                userDeaf.set(vs.user_id, Boolean(vs.self_deaf || vs.deaf));
            }
        }
    }
}

definePlugin({
    name: "VcNarrator",
    description: "Announces when users join, leave, or move voice channels via narrator",
    authors: [{ name: "V", id: "343383572805058560" }],
    tags: ["Voice", "Accessibility"],
    settings,

    stop() {
        selfId = null;
        userChannels.clear();
        userMute.clear();
        userDeaf.clear();
        userNames.clear();
        channelNames.clear();
    },

    gateway: {
        READY(data: Record<string, any>) {
            if (typeof data?.user?.id === "string") {
                const uid: string = data.user.id;
                selfId = uid;
                userNames.set(uid, data.user.global_name || data.user.username || "You");
            }
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) recordGuild(g);
            }
        },
        GUILD_CREATE(g: Record<string, any>) {
            recordGuild(g);
        },
        VOICE_STATE_UPDATE(vs: Record<string, any>) {
            const uid = vs?.user_id;
            if (typeof uid !== "string") return;
            if (vs.member?.user) {
                userNames.set(uid, vs.member.nick || vs.member.user.global_name || vs.member.user.username || uid);
            }
            const prevCh = userChannels.get(uid) ?? null;
            const nextCh: string | null = typeof vs.channel_id === "string" ? vs.channel_id : null;
            const prevMute = userMute.get(uid) ?? false;
            const prevDeaf = userDeaf.get(uid) ?? false;
            const nextMute = Boolean(vs.self_mute || vs.mute);
            const nextDeaf = Boolean(vs.self_deaf || vs.deaf);

            if (nextCh) userChannels.set(uid, nextCh);
            else userChannels.delete(uid);
            userMute.set(uid, nextMute);
            userDeaf.set(uid, nextDeaf);

            const myCh = selfId ? (userChannels.get(selfId) ?? null) : null;
            const isSelf = uid === selfId;
            const displayName = isSelf && !settings.store.sayOwnName ? "You" : (userNames.get(uid) ?? "Someone");

            if (isSelf) {
                if (prevCh === nextCh && nextCh) {
                    if (nextDeaf !== prevDeaf) {
                        narrate(formatTemplate(nextDeaf ? settings.store.deafenMessage : settings.store.undeafenMessage, displayName, channelNames.get(nextCh) ?? "voice"));
                    } else if (nextMute !== prevMute) {
                        narrate(formatTemplate(nextMute ? settings.store.muteMessage : settings.store.unmuteMessage, displayName, channelNames.get(nextCh) ?? "voice"));
                    }
                } else if (nextCh && !prevCh) {
                    narrate(formatTemplate(settings.store.joinMessage, displayName, channelNames.get(nextCh) ?? "voice"));
                } else if (!nextCh && prevCh) {
                    narrate(formatTemplate(settings.store.leaveMessage, displayName, channelNames.get(prevCh) ?? "voice"));
                } else if (nextCh && prevCh && nextCh !== prevCh) {
                    narrate(formatTemplate(settings.store.moveMessage, displayName, channelNames.get(nextCh) ?? "voice"));
                }
                return;
            }

            // Only narrate other users entering/leaving/moving relative to our current voice channel.
            if (!myCh) return;
            if (nextCh === myCh && prevCh !== myCh) {
                narrate(formatTemplate(settings.store.joinMessage, displayName, channelNames.get(myCh) ?? "voice"));
            } else if (prevCh === myCh && !nextCh) {
                narrate(formatTemplate(settings.store.leaveMessage, displayName, channelNames.get(myCh) ?? "voice"));
            } else if (prevCh === myCh && nextCh && nextCh !== myCh) {
                narrate(formatTemplate(settings.store.moveMessage, displayName, channelNames.get(nextCh) ?? "voice"));
            }
        },
    },
});
