const { OptionType, definePlugin, definePluginSettings, native, stores } = equicord;

const ID_REGEX = /^\d{17,20}$/;

function parseIdList(str: string): string[] {
    if (!str) return [];
    return str.replace(/\s/g, "").split(",").filter(id => ID_REGEX.test(id));
}

let ignoredUsers: string[] = [];
let notifyFor: string[] = [];

const settings = definePluginSettings({
    position: {
        type: OptionType.SELECT,
        description: "The position of the toast notification.",
        options: [
            { label: "Bottom Left", value: "bottom-left", default: true },
            { label: "Top Left", value: "top-left" },
            { label: "Top Right", value: "top-right" },
            { label: "Bottom Right", value: "bottom-right" },
        ],
    },
    timeout: {
        type: OptionType.SLIDER,
        description: "Time in seconds notifications will be shown for.",
        default: 5,
        markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    },
    opacity: {
        type: OptionType.SLIDER,
        description: "The visible opacity of the notification.",
        default: 100,
        markers: [10, 20, 30, 40, 50, 60, 70, 80, 90, 100],
    },
    maxNotifications: {
        type: OptionType.SLIDER,
        description: "Maximum number of notifications displayed at once.",
        default: 3,
        markers: [1, 2, 3, 4, 5],
    },
    disableInStreamerMode: {
        type: OptionType.BOOLEAN,
        description: "Do not show notifications when streamer mode is enabled.",
        default: true,
    },
    respectDoNotDisturb: {
        type: OptionType.BOOLEAN,
        description: "Do not show notifications when your status is Do Not Disturb.",
        default: false,
    },
    directMessages: {
        type: OptionType.BOOLEAN,
        description: "Show notifications for direct messages.",
        default: true,
    },
    groupMessages: {
        type: OptionType.BOOLEAN,
        description: "Show notifications for group messages.",
        default: true,
    },
    friendServerNotifications: {
        type: OptionType.BOOLEAN,
        description: "Show notifications when friends send messages in servers they share with you.",
        default: true,
    },
    ignoreUsers: {
        type: OptionType.STRING,
        description: "A list of user IDs (separate by commas) to ignore displaying notifications for.",
        default: "",
        placeholder: "000000000000000000,111111111111111111,222222222222222222",
        onChange: () => {
            ignoredUsers = parseIdList(settings.store.ignoreUsers);
        },
    },
    notifyFor: {
        type: OptionType.STRING,
        description: "A list of channel IDs (separate by commas) to always receive notifications from.",
        default: "",
        placeholder: "000000000000000000,111111111111111111,222222222222222222",
        onChange: () => {
            notifyFor = parseIdList(settings.store.notifyFor);
        },
    },
    exampleButton: {
        type: OptionType.COMPONENT,
        description: "Show an example toast notification.",
        render: () => ({
            type: "row",
            gap: 8,
            children: [
                {
                    type: "button",
                    id: "toast-example",
                    label: "Show Example Notification",
                    icon: "icons/Bell.svg",
                    variant: "primary",
                    size: "small",
                    action: "example",
                },
            ],
        }),
        onAction: (action) => {
            if (action === "example") {
                native.showToast?.("Example Notification: This is an example toast notification!");
            }
        },
    },
});

interface ChannelInfo {
    id: string;
    name?: string;
    type: number;
    guildId?: string;
    parentId?: string;
}

interface GuildNotifSettings {
    muted: boolean;
    messageNotifications: number;
    channelOverrides: Map<string, { muted: boolean; messageNotifications?: number }>;
}

let selfId: string | null = null;
let selfStatus = "online";
const friends = new Set<string>();
const channels = new Map<string, ChannelInfo>();
const guildSettings = new Map<string, GuildNotifSettings>();
const dmMutedChannels = new Set<string>();

function recordChannel(ch: Record<string, any>, guildId?: string): void {
    if (!ch || typeof ch.id !== "string") return;
    channels.set(ch.id, {
        id: ch.id,
        name: typeof ch.name === "string" ? ch.name : undefined,
        type: typeof ch.type === "number" ? ch.type : 0,
        guildId: typeof ch.guild_id === "string" ? ch.guild_id : guildId,
        parentId: typeof ch.parent_id === "string" ? ch.parent_id : undefined,
    });
}

function recordGuildSettings(entry: Record<string, any>): void {
    if (!entry) return;
    if (entry.guild_id == null) {
        if (Array.isArray(entry.channel_overrides)) {
            for (const ov of entry.channel_overrides) {
                if (typeof ov?.channel_id !== "string") continue;
                if (ov.muted) dmMutedChannels.add(ov.channel_id);
                else dmMutedChannels.delete(ov.channel_id);
            }
        }
        return;
    }
    const overrides = new Map<string, { muted: boolean; messageNotifications?: number }>();
    if (Array.isArray(entry.channel_overrides)) {
        for (const ov of entry.channel_overrides) {
            if (typeof ov?.channel_id !== "string") continue;
            overrides.set(ov.channel_id, {
                muted: Boolean(ov.muted),
                messageNotifications: typeof ov.message_notifications === "number" ? ov.message_notifications : undefined,
            });
        }
    }
    guildSettings.set(String(entry.guild_id), {
        muted: Boolean(entry.muted),
        messageNotifications: typeof entry.message_notifications === "number" ? entry.message_notifications : 2,
        channelOverrides: overrides,
    });
}

function isFriend(userId: string): boolean {
    if (friends.has(userId)) return true;
    return stores.relationship(userId)?.type === 1;
}

function shouldNotifyForGuildMessage(msg: Record<string, any>, ch: ChannelInfo, currentSelfId: string): boolean {
    if (notifyFor.includes(ch.id)) return true;
    if (settings.store.friendServerNotifications && isFriend(msg.author?.id)) return true;

    const gs = ch.guildId ? guildSettings.get(ch.guildId) : undefined;
    if (!gs) return false;
    if (gs.muted) return false;
    if (gs.channelOverrides.get(ch.id)?.muted) return false;
    if (ch.parentId && gs.channelOverrides.get(ch.parentId)?.muted) return false;

    const overrideLevel = gs.channelOverrides.get(ch.id)?.messageNotifications;
    const level = overrideLevel !== undefined ? overrideLevel : gs.messageNotifications;
    if (level === 2) return false; // NO_MESSAGES
    if (level === 0) return true; // ALL_MESSAGES
    const content = typeof msg.content === "string" ? msg.content : "";
    if (content.includes(`<@${currentSelfId}>`) || content.includes(`<@!${currentSelfId}>`)) return true;
    return Array.isArray(msg.mentions) && msg.mentions.some((m: any) => m?.id === currentSelfId);
}

definePlugin({
    name: "ToastNotifications",
    description: "Show a pop-up toast notification, configurable for DMs, group, friends, or guild channels.",
    authors: [
        { name: "Skully", id: "150298098516754432" },
        { name: "Ethan", id: "721717126523781240" },
        { name: "Buzzy", id: "1273353654644117585" },
    ],
    tags: ["Appearance", "Customisation", "Notifications"],
    settings,

    start() {
        ignoredUsers = parseIdList(settings.store.ignoreUsers);
        notifyFor = parseIdList(settings.store.notifyFor);
        const me = stores.me();
        if (typeof me?.id === "string") selfId = me.id;
        const st = stores.status();
        if (typeof st?.status === "string" && st.status) selfStatus = st.status;
        for (const f of stores.friends()) {
            const id = f?.id ?? f?.user?.id;
            if (typeof id === "string") friends.add(id);
        }
        for (const ch of stores.channels()) {
            recordChannel(ch);
        }
    },

    stop() {
        ignoredUsers = [];
        notifyFor = [];
        selfId = null;
        selfStatus = "online";
        friends.clear();
        channels.clear();
        guildSettings.clear();
        dmMutedChannels.clear();
    },

    gateway: {
        READY(data: Record<string, any>) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            if (Array.isArray(data?.sessions) && typeof data.sessions[0]?.status === "string") {
                selfStatus = data.sessions[0].status;
            }
            friends.clear();
            if (Array.isArray(data?.relationships)) {
                for (const rel of data.relationships) {
                    const id = rel?.id ?? rel?.user?.id;
                    if (typeof id === "string" && rel.type === 1) friends.add(id);
                }
            }
            if (Array.isArray(data?.private_channels)) {
                for (const ch of data.private_channels) recordChannel(ch);
            }
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (Array.isArray(g?.channels)) {
                        for (const ch of g.channels) recordChannel(ch, g.id);
                    }
                }
            }
            const ugs = data?.user_guild_settings?.entries ?? data?.user_guild_settings;
            if (Array.isArray(ugs)) {
                for (const entry of ugs) recordGuildSettings(entry);
            }
        },
        SESSIONS_REPLACE(data: { status?: string }[]) {
            if (Array.isArray(data) && typeof data[0]?.status === "string") selfStatus = data[0].status;
        },
        PRESENCE_UPDATE(data: { user?: { id?: string }; status?: string }) {
            if (selfId && data?.user?.id === selfId && typeof data.status === "string") selfStatus = data.status;
        },
        RELATIONSHIP_ADD(rel: { id?: string; type?: number; user?: { id?: string } }) {
            const id = rel?.id ?? rel?.user?.id;
            if (typeof id !== "string") return;
            if (rel.type === 1) friends.add(id);
            else friends.delete(id);
        },
        RELATIONSHIP_REMOVE(rel: { id?: string; user?: { id?: string } }) {
            const id = rel?.id ?? rel?.user?.id;
            if (typeof id === "string") friends.delete(id);
        },
        CHANNEL_CREATE(ch: Record<string, any>) {
            recordChannel(ch);
        },
        CHANNEL_UPDATE(ch: Record<string, any>) {
            recordChannel(ch);
        },
        GUILD_CREATE(g: { id?: string; channels?: Record<string, any>[] }) {
            if (Array.isArray(g?.channels)) {
                for (const ch of g.channels) recordChannel(ch, g.id);
            }
        },
        USER_GUILD_SETTINGS_UPDATE(entry: Record<string, any>) {
            recordGuildSettings(entry);
        },
        MESSAGE_CREATE(msg: Record<string, any>) {
            const currentSelfId = selfId ?? (typeof stores.me()?.id === "string" ? stores.me()!.id : null);
            if (!currentSelfId || !msg?.channel_id || !msg?.author?.id) return;
            if (msg.author.id === currentSelfId) return;
            if (ignoredUsers.includes(msg.author.id)) return;
            const currentStatus = selfStatus || stores.status()?.status || "online";
            if (settings.store.respectDoNotDisturb && currentStatus === "dnd") return;

            const cachedStoreCh = stores.channel(msg.channel_id);
            const ch: ChannelInfo = channels.get(msg.channel_id) ?? (cachedStoreCh
                ? {
                    id: msg.channel_id,
                    name: typeof cachedStoreCh.name === "string" ? cachedStoreCh.name : undefined,
                    type: typeof cachedStoreCh.type === "number" ? cachedStoreCh.type : (msg.guild_id ? 0 : 1),
                    guildId: typeof cachedStoreCh.guild_id === "string" ? cachedStoreCh.guild_id : (typeof msg.guild_id === "string" ? msg.guild_id : undefined),
                    parentId: typeof cachedStoreCh.parent_id === "string" ? cachedStoreCh.parent_id : undefined,
                }
                : {
                    id: msg.channel_id,
                    type: msg.guild_id ? 0 : 1,
                    guildId: typeof msg.guild_id === "string" ? msg.guild_id : undefined,
                });

            if (ch.guildId) {
                if (!shouldNotifyForGuildMessage(msg, ch, currentSelfId)) return;
            } else {
                const isGroup = ch.type === 3;
                if (!isGroup && !settings.store.directMessages) return;
                if (isGroup && !settings.store.groupMessages) return;
                if (dmMutedChannels.has(ch.id)) return;
            }

            const author = msg.author.global_name || msg.author.username || "Unknown";
            const place = ch.name ? ` in #${ch.name}` : "";
            let body = typeof msg.content === "string" ? msg.content.slice(0, 160) : "";
            if (!body) {
                if (Array.isArray(msg.attachments) && msg.attachments.length > 0) body = "[Attachment]";
                else if (Array.isArray(msg.sticker_items) && msg.sticker_items.length > 0) body = "[Sticker]";
                else if (Array.isArray(msg.embeds) && msg.embeds.length > 0) body = "[Embed]";
            }
            native.showToast?.(`${author}${place}: ${body}`);
        },
    },
});
