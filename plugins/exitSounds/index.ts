const { OptionType, definePlugin, definePluginSettings, storage, RestAPI, native } = equicord;

const GUILD_KEY = "soundGuildId";
const SOUND_KEY = "soundId";

let selfId: string | null = null;
let currentVoiceChannel: string | null = null;

function playConfiguredExitSound(channelId: string): void {
    const soundId = storage.get<string>(SOUND_KEY, "").trim();
    if (!soundId) return;
    const guildId = storage.get<string>(GUILD_KEY, "").trim();
    const body: Record<string, string> = { sound_id: soundId };
    if (guildId) body.source_guild_id = guildId;

    RestAPI.post({
        url: `/channels/${channelId}/send-soundboard-sound`,
        body,
    }).catch(() => {});
    native.playAudio?.(`https://cdn.discordapp.com/soundboard-sounds/${soundId}`, 0.7);
}

const settings = definePluginSettings({
    soundGuildId: {
        type: OptionType.COMPONENT,
        description: "Select the server containing the sound.",
        render: (): Equicord.UiNode => ({
            type: "row",
            gap: 8,
            children: [
                { type: "text", text: "Sound Guild ID", size: 13, weight: 600, color: "muted", width: 136 },
                {
                    type: "input",
                    id: "exit-guild-id",
                    value: storage.get<string>(GUILD_KEY, ""),
                    placeholder: "Server ID (optional for default sounds)",
                    action: "setGuild",
                },
            ],
        }),
        onAction: (action, value) => {
            if (action === "setGuild") storage.set(GUILD_KEY, (value ?? "").trim());
        },
    },
    soundId: {
        type: OptionType.COMPONENT,
        description: "Enter the ID of the sound you want to play.",
        render: (): Equicord.UiNode => ({
            type: "row",
            gap: 8,
            children: [
                { type: "text", text: "Soundboard ID", size: 13, weight: 600, color: "muted", width: 136 },
                {
                    type: "input",
                    id: "exit-sound-id",
                    value: storage.get<string>(SOUND_KEY, ""),
                    placeholder: "Soundboard sound ID",
                    action: "setSound",
                },
                { type: "button", id: "exit-preview", label: "Preview", variant: "secondary", size: "small", action: "preview" },
            ],
        }),
        onAction: (action, value) => {
            if (action === "setSound") {
                storage.set(SOUND_KEY, (value ?? "").trim());
            } else if (action === "preview") {
                const id = storage.get<string>(SOUND_KEY, "").trim();
                if (id) native.playAudio?.(`https://cdn.discordapp.com/soundboard-sounds/${id}`, 0.7);
            }
        },
    },
});

definePlugin({
    name: "ExitSounds",
    description: "Play soundboard sounds when you disconnect from voice.",
    authors: [{ name: "prism", id: "390884143749136386" }],
    tags: ["Fun", "Voice"],
    settings,

    stop() {
        selfId = null;
        currentVoiceChannel = null;
    },

    gateway: {
        READY(data: { user?: { id?: string } }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
        },
        VOICE_STATE_UPDATE(vs: { user_id?: string; channel_id?: string | null }) {
            if (!selfId || vs?.user_id !== selfId) return;
            const next = typeof vs.channel_id === "string" ? vs.channel_id : null;
            if (currentVoiceChannel && !next) {
                playConfiguredExitSound(currentVoiceChannel);
            }
            currentVoiceChannel = next;
        },
    },
});
