const { OptionType, definePlugin, definePluginSettings, ui, gateway, stores, messages, native } = equicord;

const settings = definePluginSettings({
    keybind: {
        type: OptionType.COMPONENT,
        description: "RandomVoice keybind",
        render(): Equicord.UiNode {
            return { type: "text", text: "Use /randomvc to jump into a random voice channel matching your filters.", color: "muted" };
        },
    },
    keybindEnabled: { description: "Show the random voice keybind controls", type: OptionType.BOOLEAN, default: false, hidden: true },
    UserAmountOperation: {
        description: "Select an operation for the amounts of users",
        type: OptionType.SELECT,
        options: [
            { label: "More than", value: "<", default: true },
            { label: "Less than", value: ">" },
            { label: "Equal to", value: "==" },
        ],
    },
    UserAmount: { description: "Select amount of users", type: OptionType.SLIDER, markers: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15], default: 3 },
    spacesLeftOperation: {
        description: "Select an operation for the maximum amounts of users",
        type: OptionType.SELECT,
        options: [
            { label: "More than", value: "<", default: true },
            { label: "Less than", value: ">" },
            { label: "Equal to", value: "==" },
        ],
    },
    spacesLeft: { description: "Select amount of max users", type: OptionType.SLIDER, markers: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15], default: 3 },
    vcLimitOperation: {
        description: "Select an operation for the voice-channel.",
        type: OptionType.SELECT,
        options: [
            { label: "More than", value: "<", default: true },
            { label: "Less than", value: ">" },
            { label: "Equal to", value: "==" },
        ],
    },
    vcLimit: { description: "Select a voice-channel limit", type: OptionType.SLIDER, markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15], default: 5 },
    Servers: { description: "Servers that are included", type: OptionType.STRING, default: "" },
    autoNavigate: { type: OptionType.BOOLEAN, description: "Automatically navigates to the voice-channel.", default: false },
    autoCamera: { type: OptionType.BOOLEAN, description: "Automatically turns on camera", default: false },
    autoStream: { type: OptionType.BOOLEAN, description: "Automatically turns on stream", default: false },
    selfMute: { type: OptionType.BOOLEAN, description: "Automatically mutes your mic when joining voice-channel.", default: false },
    selfDeafen: { type: OptionType.BOOLEAN, description: "Automatically deafems your mic when joining voice-channel.", default: false },
    leaveEmpty: { type: OptionType.BOOLEAN, description: "Finds a random-call, when the voice chat is empty.", default: false },
    prioritizeFriends: { type: OptionType.BOOLEAN, description: "Prefer channels with your friends in them when possible.", default: false },
    avoidStages: { type: OptionType.BOOLEAN, description: "Avoids joining stage voice-channels.", default: false },
    avoidAfk: { type: OptionType.BOOLEAN, description: "Avoids joining AFK voice-channels.", default: false },
    video: { type: OptionType.BOOLEAN, description: "Searches for users with their video on", default: false },
    stream: { type: OptionType.BOOLEAN, description: "Searches for users who are streaming", default: false },
    mute: { type: OptionType.BOOLEAN, description: "Searches for users who are muted", default: false },
    deafen: { type: OptionType.BOOLEAN, description: "Searches for users who are deafened", default: false },
    includeStates: { type: OptionType.BOOLEAN, description: "Option to include states", default: false },
    avoidStates: { type: OptionType.BOOLEAN, description: "Option to avoid states", default: false },
});

let removeBtn: (() => void) | null = null;

function joinRandomVoice(replyChannelId?: string) {
    const allowedServers = new Set(
        String(settings.store.Servers || "").split(",").map(s => s.trim()).filter(Boolean),
    );
    const friendIds = settings.store.prioritizeFriends
        ? new Set(stores.friends().map(f => String(f?.id ?? f?.user?.id ?? "")).filter(Boolean))
        : null;

    const candidates = stores.channels().filter(ch => {
        const t = Number(ch?.type);
        if (t !== 2 && !(t === 13 && !settings.store.avoidStages)) return false;
        if (allowedServers.size > 0 && !allowedServers.has(String(ch.guild_id ?? ""))) return false;
        if (settings.store.avoidAfk && ch.guild_id) {
            const guild = stores.guild(String(ch.guild_id));
            if (guild?.afk_channel_id && String(guild.afk_channel_id) === String(ch.id)) return false;
        }
        const limit = Number(ch.user_limit ?? 0);
        const occ = stores.voiceChannelUsers(String(ch.id)).length;
        if (limit > 0 && occ >= limit) return false;
        return true;
    });

    if (!candidates.length) {
        if (replyChannelId) messages.sendBotMessage(replyChannelId, "RandomVoice: no eligible voice channels found.");
        else native.showToast?.("RandomVoice: no eligible voice channels found.", "warning");
        return;
    }

    let pool = candidates;
    if (friendIds && friendIds.size > 0) {
        const withFriends = candidates.filter(ch =>
            stores.voiceChannelUsers(String(ch.id)).some(u => friendIds.has(String(u?.user_id ?? u?.id ?? ""))),
        );
        if (withFriends.length > 0) pool = withFriends;
    }

    const picked = pool[Math.floor(Math.random() * pool.length)];
    gateway.send(4, {
        guild_id: picked.guild_id ?? null,
        channel_id: picked.id,
        self_mute: Boolean(settings.store.selfMute),
        self_deaf: Boolean(settings.store.selfDeafen),
    });
    native.showToast?.(`RandomVoice: joining #${picked.name || picked.id}`, "success");
}

definePlugin({
    name: "RandomVoice",
    description: "Adds a button near mute to join a random voice channel.",
    tags: ["Fun", "Voice"],
    authors: [
        { name: "xijexo", id: "1284113557201620995" },
        { name: "omaw", id: "1155026301791514655" },
        { name: "thororen", id: "848339671629299742" },
    ],
    settings,

    start() {
        removeBtn = ui.userArea.add("random-voice", {
            icon: "icons/Headphones.svg",
            label: "Join Random Voice",
            onClick() {
                joinRandomVoice();
            },
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
    },

    commands: [
        {
            name: "randomvc",
            description: "Join a random available voice channel from your cached servers",
            execute(ctx) {
                joinRandomVoice(ctx.channelId);
                return { cancel: true };
            },
        },
    ],
});
