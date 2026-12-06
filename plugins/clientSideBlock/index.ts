const { OptionType, definePlugin, definePluginSettings } = equicord;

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
    return raw.split(/[,\s]+/).map(s => s.trim()).filter(Boolean);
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
    if (settings.store.hideBlockedUsers && discordBlocked.has(userId)) return true;
    return parseIds(settings.store.usersToBlock).includes(userId);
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

    stop() {
        discordBlocked.clear();
    },

    gateway: {
        READY(data: { relationships?: { id?: string; type?: number }[] }) {
            discordBlocked.clear();
            if (Array.isArray(data?.relationships)) {
                for (const r of data.relationships) {
                    if (r?.type === 2 && typeof r.id === "string") discordBlocked.add(r.id);
                }
            }
        },
        RELATIONSHIP_ADD(r: { id?: string; type?: number }) {
            if (typeof r?.id === "string") {
                if (r.type === 2) discordBlocked.add(r.id);
                else discordBlocked.delete(r.id);
            }
        },
        RELATIONSHIP_REMOVE(r: { id?: string }) {
            if (typeof r?.id === "string") discordBlocked.delete(r.id);
        },
    },

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            const guildId = typeof msg?.guild_id === "string" ? msg.guild_id : undefined;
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
                        content: "Reply to a hidden user",
                    };
                }
                return msg;
            }
        },
        TYPING_START(data: { user_id?: string; guild_id?: string }) {
            if (isLocallyBlocked(data?.user_id, data?.guild_id)) return false;
        },
        MESSAGE_REACTION_ADD(data: { user_id?: string; guild_id?: string }) {
            if (isLocallyBlocked(data?.user_id, data?.guild_id)) return false;
        },
    },
});
