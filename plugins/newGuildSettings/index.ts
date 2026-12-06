const { OptionType, definePlugin, definePluginSettings, RestAPI } = equicord;

const settings = definePluginSettings({
    guild: {
        description: "Mute Guild automatically",
        type: OptionType.BOOLEAN,
        default: true,
    },
    messages: {
        description: "Server Notification Settings",
        type: OptionType.SELECT,
        options: [
            { label: "All messages", value: 0 },
            { label: "Only @mentions", value: 1 },
            { label: "Nothing", value: 2 },
            { label: "Server default", value: 3, default: true },
        ],
    },
    everyone: {
        description: "Suppress @everyone and @here",
        type: OptionType.BOOLEAN,
        default: true,
    },
    role: {
        description: "Suppress All Role @mentions",
        type: OptionType.BOOLEAN,
        default: true,
    },
    highlights: {
        description: "Suppress Highlights automatically",
        type: OptionType.BOOLEAN,
        default: true,
    },
    events: {
        description: "Mute New Events automatically",
        type: OptionType.BOOLEAN,
        default: true,
    },
    showAllChannels: {
        description: "Show all channels automatically",
        type: OptionType.BOOLEAN,
        default: true,
    },
    mobilePush: {
        description: "Mute Mobile Push Notifications automatically",
        type: OptionType.BOOLEAN,
        default: true,
    },
    voiceChannels: {
        description: "Hide names in Voice channels automatically",
        type: OptionType.BOOLEAN,
        default: false,
    },
});

const knownGuilds = new Set<string>();
let readyReceived = false;
let selfId: string | null = null;

function applyDefaultSettings(guildId: string | null | undefined): void {
    if (!guildId || guildId === "@me" || guildId === "null") return;

    const body: Record<string, Equicord.Json> = {
        muted: settings.store.guild,
        mobile_push: !settings.store.mobilePush,
        suppress_everyone: settings.store.everyone,
        suppress_roles: settings.store.role,
        mute_scheduled_events: settings.store.events,
        notify_highlights: settings.store.highlights ? 1 : 0,
    };

    if (settings.store.messages !== 3) {
        body.message_notifications = settings.store.messages;
    }

    if (settings.store.showAllChannels) {
        // Discord user_guild_settings flag: OPT_IN_CHANNELS_ON (1 << 14) shows all channels.
        body.flags = 1 << 14;
    }

    RestAPI.patch({ url: `/users/@me/guilds/${guildId}/settings`, body }).catch(() => {});
}

definePlugin({
    name: "NewGuildSettings",
    description: "Automatically mute new servers and change various other settings upon joining",
    authors: [
        { name: "Glitchy", id: "269567451199569920" },
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "carince", id: "818323528755314698" },
        { name: "Mopi", id: "1022189106614243350" },
        { name: "GabiRP", id: "507955112027750401" },
    ],
    tags: ["Servers", "Customisation"],
    settings,

    start() {
        knownGuilds.clear();
        readyReceived = false;
        selfId = null;
    },

    stop() {
        knownGuilds.clear();
        readyReceived = false;
        selfId = null;
    },

    gateway: {
        READY(data: { user?: { id?: string }; guilds?: { id?: string }[] }) {
            readyReceived = true;
            knownGuilds.clear();
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (typeof g?.id === "string") knownGuilds.add(g.id);
                }
            }
        },
        GUILD_CREATE(data: { id?: string }) {
            const id = data?.id;
            if (typeof id !== "string" || !id) return;
            const isNew = readyReceived && !knownGuilds.has(id);
            knownGuilds.add(id);
            if (isNew) {
                applyDefaultSettings(id);
            }
        },
        GUILD_DELETE(data: { id?: string; unavailable?: boolean }) {
            if (typeof data?.id === "string" && !data.unavailable) {
                knownGuilds.delete(data.id);
            }
        },
        GUILD_JOIN_REQUEST_UPDATE(data: { guild_id?: string; status?: string; request?: { user_id?: string } }) {
            if (
                data?.status === "APPROVED" &&
                typeof data.guild_id === "string" &&
                selfId &&
                data.request?.user_id === selfId
            ) {
                knownGuilds.add(data.guild_id);
                applyDefaultSettings(data.guild_id);
            }
        },
    },
});
