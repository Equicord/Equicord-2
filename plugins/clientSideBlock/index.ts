const { OptionType, definePlugin, definePluginSettings, stores } = equicord;

const settings = definePluginSettings({
    hideVc: {
        type: OptionType.BOOLEAN,
        description: "Hide voice channels containing blocked users.",
        default: false,
        restartNeeded: true,
    },
    usersToBlock: {
        type: OptionType.STRING,
        description: "User IDs seperated by a comma and a space",
        restartNeeded: true,
        default: "",
    },
    hideBlockedUsers: {
        type: OptionType.BOOLEAN,
        description: "Should blocked users should also be hidden everywhere",
        default: true,
        restartNeeded: true,
    },
    hideBlockedMessages: {
        type: OptionType.BOOLEAN,
        description: "Should messages from blocked users should be hidden fully (same as the old noblockedmessages plugin)",
        default: true,
        restartNeeded: true,
    },
    hideEmptyRoles: {
        type: OptionType.BOOLEAN,
        description: "Should role headers be hidden if all of their members are blocked",
        restartNeeded: true,
        default: true,
    },
    blockedReplyDisplay: {
        type: OptionType.SELECT,
        description: "What should display instead of the message when someone replies to someone you have hidden",
        restartNeeded: true,
        options: [
            { value: "displayText", label: "Display text saying a hidden message was replied to", default: true },
            { value: "hideReply", label: "Literally nothing" },
        ],
    },
    guildBlackList: {
        type: OptionType.STRING,
        description: "Guild ids to disable functionality in",
        restartNeeded: true,
        default: "",
    },
    guildWhiteList: {
        type: OptionType.STRING,
        description: "Guild ids to enable functionality in",
        restartNeeded: true,
        default: "",
    },
});

const discordBlocked = new Set<string>();

function parseIds(raw: string): string[] {
    return String(raw ?? "").split(/[,\s]+/).map(s => s.trim()).filter(Boolean);
}

function hydrateBlocked(): void {
    discordBlocked.clear();
    for (const rel of stores.blocked()) {
        const id = rel?.id ?? rel?.user_id ?? rel?.user?.id;
        if (typeof id === "string") discordBlocked.add(id);
    }
}

function isGuildDisabled(guildId?: string): boolean {
    if (!guildId) return false;
    const bl = parseIds(settings.store.guildBlackList);
    if (bl.includes(guildId)) return true;
    const wl = parseIds(settings.store.guildWhiteList);
    if (wl.length > 0 && !wl.includes(guildId)) return true;
    return false;
}

function isLocallyBlocked(userId?: string, guildId?: string): boolean {
    if (!userId || isGuildDisabled(guildId)) return false;
    if (settings.store.hideBlockedUsers) {
        if (discordBlocked.has(userId) || stores.relationship(userId)?.type === 2) return true;
    }
    return parseIds(settings.store.usersToBlock).includes(userId);
}

function resolveGuildId(data: Record<string, any> | undefined): string | undefined {
    if (typeof data?.guild_id === "string") return data.guild_id;
    if (typeof data?.channel_id === "string") {
        const ch = stores.channel(data.channel_id);
        if (typeof ch?.guild_id === "string") return ch.guild_id;
    }
    return undefined;
}

function handleMessageEvent(msg: Record<string, any>) {
    if (!msg) return;
    const guildId = resolveGuildId(msg);
    if (settings.store.hideBlockedMessages && isLocallyBlocked(msg?.author?.id, guildId)) {
        return false;
    }
    const refAuthorId = msg?.referenced_message?.author?.id;
    if (refAuthorId && isLocallyBlocked(refAuthorId, guildId)) {
        if (settings.store.blockedReplyDisplay === "hideReply") {
            delete msg.referenced_message;
            delete msg.message_reference;
        } else {
            msg.referenced_message = {
                ...msg.referenced_message,
                content: "↓ Replying to blocked message",
            };
        }
        return msg;
    }
}

definePlugin({
    name: "ClientSideBlock",
    description: "Allows you to locally hide almost all content from any user",
    authors: [
        { name: "Samwich", id: "976176454511509554" },
        { name: "KamiRu", id: "819191621676695563" },
    ],
    tags: ["Utility"],
    settings,

    start() {
        hydrateBlocked();
    },

    stop() {
        discordBlocked.clear();
    },

    gateway: {
        READY(data: { relationships?: { id?: string; type?: number; }[]; }) {
            discordBlocked.clear();
            if (Array.isArray(data?.relationships)) {
                for (const r of data.relationships) {
                    if (r?.type === 2 && typeof r.id === "string") discordBlocked.add(r.id);
                }
            }
        },
        RELATIONSHIP_ADD(r: { id?: string; type?: number; }) {
            if (typeof r?.id === "string") {
                if (r.type === 2) discordBlocked.add(r.id);
                else discordBlocked.delete(r.id);
            }
        },
        RELATIONSHIP_REMOVE(r: { id?: string; }) {
            if (typeof r?.id === "string") discordBlocked.delete(r.id);
        },
    },

    gatewayBefore: {
        READY(data: Record<string, any>) {
            if (!data) return;
            let changed = false;
            if (Array.isArray(data.relationships)) {
                discordBlocked.clear();
                for (const r of data.relationships) {
                    if (r?.type === 2 && typeof r.id === "string") discordBlocked.add(r.id);
                }
            }
            if (Array.isArray(data.private_channels)) {
                const filtered = data.private_channels.filter((ch: any) => {
                    if (ch?.type === 1 && Array.isArray(ch.recipients) && ch.recipients.length === 1) {
                        return !isLocallyBlocked(ch.recipients[0]?.id);
                    }
                    return true;
                });
                if (filtered.length !== data.private_channels.length) {
                    data.private_channels = filtered;
                    changed = true;
                }
            }
            if (settings.store.hideVc && Array.isArray(data.guilds)) {
                for (const g of data.guilds) {
                    if (Array.isArray(g?.voice_states)) {
                        const filtered = g.voice_states.filter((vs: any) => !isLocallyBlocked(vs?.user_id, g.id));
                        if (filtered.length !== g.voice_states.length) {
                            g.voice_states = filtered;
                            changed = true;
                        }
                    }
                }
            }
            if (changed) return data;
        },
        CHANNEL_CREATE(ch: Record<string, any>) {
            if (ch?.type === 1 && Array.isArray(ch.recipients) && ch.recipients.length === 1) {
                if (isLocallyBlocked(ch.recipients[0]?.id)) return false;
            }
        },
        MESSAGE_CREATE(msg: Record<string, any>) {
            return handleMessageEvent(msg);
        },
        MESSAGE_UPDATE(msg: Record<string, any>) {
            return handleMessageEvent(msg);
        },
        TYPING_START(data: Record<string, any>) {
            if (isLocallyBlocked(data?.user_id, resolveGuildId(data))) return false;
        },
        MESSAGE_REACTION_ADD(data: Record<string, any>) {
            if (isLocallyBlocked(data?.user_id, resolveGuildId(data))) return false;
        },
        VOICE_STATE_UPDATE(data: Record<string, any>) {
            if (settings.store.hideVc && isLocallyBlocked(data?.user_id, resolveGuildId(data))) {
                return false;
            }
        },
    },
});
