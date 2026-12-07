const { OptionType, definePlugin, definePluginSettings, RestAPI, messages, stores, ui, native } = equicord;

interface InviteCacheEntry {
    code: string;
    expiresAt: number | null;
    maxUses: number | null;
    uses: number | null;
}

const inviteCache = new Map<string, InviteCacheEntry>();
const cleanups: (() => void)[] = [];

const settings = definePluginSettings({
    userOutput: {
        type: OptionType.SELECT,
        description: "User drop output.",
        options: [
            { label: "Mention user", value: "mention", default: true },
            { label: "User ID", value: "id" },
        ],
    },
    channelOutput: {
        type: OptionType.SELECT,
        description: "Channel drop output.",
        options: [
            { label: "#channel mention", value: "mention", default: true },
            { label: "Channel link", value: "link" },
        ],
    },
    inviteExpireAfter: {
        type: OptionType.SELECT,
        description: "Invite expiration.",
        options: [
            { label: "30 minutes", value: 1800 },
            { label: "1 hour", value: 3600 },
            { label: "6 hours", value: 21600 },
            { label: "12 hours", value: 43200 },
            { label: "1 day", value: 86400 },
            { label: "7 days", value: 604800 },
            { label: "Never", value: 0, default: true },
        ],
    },
    inviteMaxUses: {
        type: OptionType.SELECT,
        description: "Invite max uses.",
        options: [
            { label: "No limit", value: 0, default: true },
            { label: "1 use", value: 1 },
            { label: "5 uses", value: 5 },
            { label: "10 uses", value: 10 },
            { label: "25 uses", value: 25 },
            { label: "50 uses", value: 50 },
            { label: "100 uses", value: 100 },
        ],
    },
    inviteTemporaryMembership: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Grant temporary membership.",
    },
    reuseExistingInvites: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Reuse existing invite instead of creating a new one.",
    },
    allowChatBodyDrop: {
        type: OptionType.BOOLEAN,
        default: false,
        restartNeeded: true,
        description: "Allow dropping into the main chat body to insert text.",
    },
});

function isInviteExpired(invite: InviteCacheEntry): boolean {
    const now = Date.now();
    const expired = invite.expiresAt !== null && invite.expiresAt <= now;
    const exhausted = invite.maxUses !== null && invite.uses !== null && invite.uses >= invite.maxUses;
    return expired || exhausted;
}

function isInviteCapableChannel(ch: Record<string, any> | undefined): boolean {
    if (!ch || !ch.guild_id) return false;
    const type = Number(ch.type);
    // Exclude DM (1), Group DM (3), Category (4), and Thread types (10, 11, 12)
    return type !== 1 && type !== 3 && type !== 4 && type !== 10 && type !== 11 && type !== 12;
}

function resolveGuildInviteChannelId(guildId: string, preferredChannelId?: string): string | null {
    if (preferredChannelId) {
        const cur = stores.channel(preferredChannelId);
        if (cur && cur.guild_id === guildId && isInviteCapableChannel(cur)) return String(cur.id);
    }
    const guild = stores.guild(guildId);
    const preferredIds = [guild?.system_channel_id, guild?.rules_channel_id, guild?.public_updates_channel_id]
        .filter((id): id is string => typeof id === "string" && id.length > 0);
    for (const id of preferredIds) {
        const ch = stores.channel(id);
        if (isInviteCapableChannel(ch)) return id;
    }
    const candidates = stores.channels(guildId)
        .filter(isInviteCapableChannel)
        .sort((a, b) => {
            const pa = typeof a.position === "number" ? a.position : 0;
            const pb = typeof b.position === "number" ? b.position : 0;
            if (pa === pb) return String(a.id).localeCompare(String(b.id));
            return pa - pb;
        });
    return candidates[0]?.id ? String(candidates[0].id) : null;
}

function formatUserOutput(userId: string): string {
    return settings.store.userOutput === "id" ? userId : `<@${userId}>`;
}

function formatChannelOutput(channelId: string, guildId?: string): string {
    const ch = stores.channel(channelId);
    const type = Number(ch?.type);
    if (type === 3) return `https://discord.com/channels/@me/${channelId}`;
    if (settings.store.channelOutput === "link") {
        const effectiveGuildId = guildId ?? ch?.guild_id ?? "@me";
        return `https://discord.com/channels/${effectiveGuildId}/${channelId}`;
    }
    return `<#${channelId}>`;
}

async function fetchReusableInvite(cacheKey: string, channelId: string): Promise<string | null> {
    const cached = inviteCache.get(cacheKey);
    if (cached && cached.maxUses === null && !isInviteExpired(cached)) {
        return `https://discord.gg/${cached.code}`;
    }
    const res = await RestAPI.get<any[]>({ url: `/channels/${channelId}/invites` });
    if (!Array.isArray(res.body)) return null;
    const now = Date.now();
    const inv = res.body.find(item => {
        if (!item || typeof item.code !== "string") return false;
        const expiresAt = item.expires_at ? Date.parse(item.expires_at) : null;
        const maxUses = item.max_uses === 0 ? null : (item.max_uses ?? null);
        const uses = item.uses ?? null;
        const notExpired = expiresAt === null || expiresAt > now;
        const usesLeft = maxUses === null || uses === null || uses < maxUses;
        return notExpired && usesLeft;
    });
    if (!inv?.code) return null;
    inviteCache.set(cacheKey, {
        code: inv.code,
        expiresAt: inv.expires_at ? Date.parse(inv.expires_at) : null,
        maxUses: inv.max_uses === 0 ? null : (inv.max_uses ?? null),
        uses: inv.uses ?? null,
    });
    return `https://discord.gg/${inv.code}`;
}

async function createOrReuseInvite(channelId: string, cacheKey: string): Promise<string | null> {
    if (settings.store.reuseExistingInvites) {
        return await fetchReusableInvite(cacheKey, channelId);
    }
    const maxAge = Number(settings.store.inviteExpireAfter) || 0;
    const maxUses = Number(settings.store.inviteMaxUses) || 0;
    const res = await RestAPI.post<{ code?: string }>({
        url: `/channels/${channelId}/invites`,
        body: {
            max_age: maxAge,
            max_uses: maxUses,
            temporary: Boolean(settings.store.inviteTemporaryMembership),
            unique: true,
        },
    });
    const code = res?.body?.code;
    if (!code) return null;
    inviteCache.set(cacheKey, {
        code,
        expiresAt: maxAge > 0 ? Date.now() + maxAge * 1000 : null,
        maxUses: maxUses === 0 ? null : maxUses,
        uses: 0,
    });
    return `https://discord.gg/${code}`;
}

definePlugin({
    name: "Dragify",
    description: "Drop users, channels, or servers into chat to insert mentions or invites.",
    tags: ["Chat", "Servers", "Utility", "Voice"],
    authors: [{ name: "justjxke", id: "852558183087472640" }],
    settings,

    start() {
        cleanups.push(
            ui.contextMenus.add("user-context", {
                id: "dragify-copy-user",
                label: "Dragify: Copy User",
                icon: "icons/Drag.svg",
                onClick(event) {
                    if (!event.userId) return;
                    const text = formatUserOutput(event.userId);
                    native.copyToClipboard?.(text);
                    native.showToast?.(`Copied ${text}`, "success");
                },
            }),
            ui.contextMenus.add("channel-context", {
                id: "dragify-copy-channel",
                label: "Dragify: Copy Channel",
                icon: "icons/Drag.svg",
                onClick(event) {
                    if (!event.channelId) return;
                    const text = formatChannelOutput(event.channelId, event.guildId);
                    native.copyToClipboard?.(text);
                    native.showToast?.(`Copied ${text}`, "success");
                },
            }),
            ui.contextMenus.add("guild-context", {
                id: "dragify-copy-invite",
                label: "Dragify: Copy Server Invite",
                icon: "icons/LinkPlus.svg",
                async onClick(event) {
                    const guildId = event.guildId;
                    if (!guildId) return;
                    const inviteChannelId = resolveGuildInviteChannelId(guildId, event.channelId);
                    if (!inviteChannelId) {
                        native.showToast?.("No channel available for invites.", "critical");
                        return;
                    }
                    try {
                        const url = await createOrReuseInvite(inviteChannelId, guildId);
                        if (!url) {
                            native.showToast?.(settings.store.reuseExistingInvites ? "No reusable invite available." : "Unable to create invite.", "critical");
                            return;
                        }
                        native.copyToClipboard?.(url);
                        native.showToast?.(`Copied invite: ${url}`, "success");
                    } catch {
                        native.showToast?.("Unable to create invite.", "critical");
                    }
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
        inviteCache.clear();
    },

    commands: [
        {
            name: "draginvite",
            description: "Create or reuse a channel/server invite using Dragify settings (usage: /draginvite [channelId|guildId])",
            usage: "/draginvite [channelId|guildId]",
            execute(ctx) {
                const rawTarget = ctx.args[0] || ctx.channelId;
                const isGuild = Boolean(stores.guild(rawTarget) && !stores.channel(rawTarget));
                const targetChannel = isGuild
                    ? resolveGuildInviteChannelId(rawTarget, ctx.channelId)
                    : rawTarget;
                if (!targetChannel) {
                    messages.sendBotMessage(ctx.channelId, "No channel available for invites.");
                    return { cancel: true };
                }
                const cacheKey = isGuild ? rawTarget : (stores.channel(targetChannel)?.guild_id ?? targetChannel);
                void createOrReuseInvite(targetChannel, cacheKey)
                    .then(url => {
                        if (url) {
                            native.copyToClipboard?.(url);
                            messages.sendBotMessage(ctx.channelId, `Created invite: ${url}`);
                        } else {
                            messages.sendBotMessage(
                                ctx.channelId,
                                settings.store.reuseExistingInvites ? "No reusable invite available." : "Invite created.",
                            );
                        }
                    })
                    .catch(() => {
                        messages.sendBotMessage(ctx.channelId, "Failed to create invite.");
                    });
                return { cancel: true };
            },
        },
    ],
});
