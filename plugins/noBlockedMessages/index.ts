const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    alsoHideIgnoredUsers: {
        type: OptionType.BOOLEAN,
        description: "Also hide messages from ignored users.",
        default: true,
    },
    disableNotifications: {
        type: OptionType.BOOLEAN,
        description: "Hide new message notifications for blocked users. Always true if \"Default Hide Users\" is enabled below and the user triggering the notification is not exempted in \"Override Users\".",
        default: false,
    },
    allowAutoModMessages: {
        type: OptionType.BOOLEAN,
        description: "Allow messages sent by AutoMod to bypass filtering.",
        default: true,
    },
    hideBlockedUserReplies: {
        type: OptionType.BOOLEAN,
        description: "Hide replies to blocked users.",
        default: false,
    },
    defaultHideUsers: {
        type: OptionType.BOOLEAN,
        description: "If enabled, messages from blocked users will be completely hidden and any messages from user IDs in the override list will be collapsed (default Discord behavior) instead. If disabled, messages from blocked users will be collapsed and any messages from user IDs in the override list will be completely hidden instead.",
        default: true,
    },
    overrideUsers: {
        type: OptionType.STRING,
        description: "Comma separated list of user IDs which will be hidden or collapsed instead of the default behavior selected above.",
        default: "",
    },
});

const blockedUsers = new Set<string>();
const ignoredUsers = new Set<string>();
const messageAuthors = new Map<string, string>();
const MAX_CACHED_MESSAGES = 1000;

interface RelationshipEntry {
    id?: string;
    type?: number;
    user_ignored?: boolean;
    user?: { id?: string };
}

function recordRelationship(rel: RelationshipEntry): void {
    const id = rel.id ?? rel.user?.id;
    if (typeof id !== "string" || !id) return;
    if (rel.type === 2) blockedUsers.add(id);
    else blockedUsers.delete(id);
    if (rel.user_ignored) ignoredUsers.add(id);
    else ignoredUsers.delete(id);
}

function cacheMessageAuthor(id: unknown, authorId: unknown): void {
    if (typeof id !== "string" || typeof authorId !== "string") return;
    if (messageAuthors.size >= MAX_CACHED_MESSAGES) {
        const first = messageAuthors.keys().next().value;
        if (first !== undefined) messageAuthors.delete(first);
    }
    messageAuthors.set(id, authorId);
}

function parseOverrideUsers(): Set<string> {
    const set = new Set<string>();
    for (const part of settings.store.overrideUsers.split(",")) {
        const id = part.trim();
        if (id) set.add(id);
    }
    return set;
}

function keepSuppressedMessage(userId: string): boolean {
    const overrides = parseOverrideUsers();
    return settings.store.defaultHideUsers ? overrides.has(userId) : !overrides.has(userId);
}

function isUserSuppressed(userId: string | undefined): boolean {
    if (!userId) return false;
    if (blockedUsers.has(userId)) return true;
    if (settings.store.alsoHideIgnoredUsers && ignoredUsers.has(userId)) return true;
    return false;
}

function evaluateMessage(msg: Record<string, any>): { suppressed: boolean; hide: boolean } {
    const authorId: string | undefined = msg.author?.id;
    const interactionUserId: string | undefined = msg.interaction?.user?.id ?? msg.interaction_metadata?.user?.id;

    let prefixCmdAuthorId: string | undefined;
    if (msg.author?.bot && msg.message_reference?.message_id) {
        prefixCmdAuthorId = msg.referenced_message?.author?.id ?? messageAuthors.get(msg.message_reference.message_id);
    }

    const suppressed =
        isUserSuppressed(authorId) ||
        isUserSuppressed(interactionUserId) ||
        isUserSuppressed(prefixCmdAuthorId);

    const hide =
        (isUserSuppressed(authorId) && !keepSuppressedMessage(authorId!)) ||
        (isUserSuppressed(interactionUserId) && !keepSuppressedMessage(interactionUserId!)) ||
        (isUserSuppressed(prefixCmdAuthorId) && !keepSuppressedMessage(prefixCmdAuthorId!));

    return { suppressed, hide };
}

function shouldHideMessage(msg: Record<string, any>): boolean {
    if (!msg || !msg.author?.id) return false;
    if (msg.type === 24 && settings.store.allowAutoModMessages) return false;

    const own = evaluateMessage(msg);
    if (own.suppressed) return own.hide || settings.store.disableNotifications;

    if (settings.store.hideBlockedUserReplies) {
        const refMsg = msg.referenced_message;
        if (refMsg && typeof refMsg === "object") {
            const refEval = evaluateMessage(refMsg);
            if (refEval.suppressed) return refEval.hide || settings.store.disableNotifications;
        } else if (msg.message_reference?.message_id) {
            const refAuthorId = messageAuthors.get(msg.message_reference.message_id);
            if (isUserSuppressed(refAuthorId)) {
                return !keepSuppressedMessage(refAuthorId!) || settings.store.disableNotifications;
            }
        }
    }

    return false;
}

definePlugin({
    name: "NoBlockedMessages",
    description: "Hide all blocked/ignored messages from chat completely.",
    authors: [
        { name: "rushii", id: "295190422244950017" },
        { name: "Samu", id: "702973430449832038" },
        { name: "jamesbt365", id: "158567567487795200" },
        { name: "Elvyra", id: "708275751816003615" },
        { name: "Etorix", id: "94597845868355584" },
    ],
    tags: ["Accessibility", "Chat"],
    settings,

    start() {
        blockedUsers.clear();
        ignoredUsers.clear();
        messageAuthors.clear();
    },

    stop() {
        blockedUsers.clear();
        ignoredUsers.clear();
        messageAuthors.clear();
    },

    gateway: {
        READY(data: { relationships?: RelationshipEntry[] }) {
            blockedUsers.clear();
            ignoredUsers.clear();
            if (Array.isArray(data?.relationships)) {
                for (const rel of data.relationships) recordRelationship(rel);
            }
        },
        RELATIONSHIP_ADD(data: RelationshipEntry) {
            if (data) recordRelationship(data);
        },
        RELATIONSHIP_UPDATE(data: RelationshipEntry) {
            if (data) recordRelationship(data);
        },
        RELATIONSHIP_REMOVE(data: RelationshipEntry) {
            const id = data?.id ?? data?.user?.id;
            if (typeof id === "string") {
                blockedUsers.delete(id);
                ignoredUsers.delete(id);
            }
        },
    },

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (!data) return;
            cacheMessageAuthor(data.id, data.author?.id);
            if (shouldHideMessage(data)) return false;
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            if (!data) return;
            if (shouldHideMessage(data)) return false;
        },
    },
});
