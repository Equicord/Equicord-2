const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    messages: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Display custom name format in messages.",
    },
    replies: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Display custom name format in replies.",
    },
    mentions: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Display custom name format in mentions.",
    },
    typingIndicator: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Display the first available name listed in your custom name format in the typing indicator.",
    },
    memberList: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Display the first available name listed in your custom name format in the members list, DMs list, friends list, and Active Now.",
    },
    searchAutocomplete: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Display the first available name listed in your custom name format in mention and search autocomplete.",
    },
    profilePopout: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Display the first available name listed in your custom name format in profile popouts.",
    },
    voiceChannels: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Display the first available name listed in your custom name format in voice channels.",
    },
    reactions: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Display the first available name listed in your custom name format in reaction tooltips, and the full name in reaction popouts.",
    },
    styleDirectMessagesList: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show display name effects on unselected entries without requiring hover. Selected and hovered entries are still styled when disabled.",
    },
    styleDirectMessagesMessages: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show display name effects on message authors without requiring hover. Hovered names are still styled when disabled.",
    },
    styleFriendsList: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show display name effects without requiring hover. Hovered entries are still styled when disabled.",
    },
    styleActiveNow: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show display name effects without requiring hover. Hovered entries are still styled when disabled.",
    },
    discriminators: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Append discriminators to usernames for bots.",
    },
    hideDefaultAtSign: {
        type: OptionType.BOOLEAN,
        default: false,
        description: 'Hide the default "@" symbol before the name in mentions and replies. Only applied if either feature is enabled.',
    },
    truncateAllNamesWithStreamerMode: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Truncate all names, not just usernames, while in Streamer Mode.",
    },
    removeDuplicates: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "If any of the names are equivalent, remove them, leaving only the unique names.",
    },
    ignoreFonts: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "For the non-primary names, use Discord's default fonts regardless of the user's custom nitro font.",
    },
    ignoreEffects: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "For non-primary names, use only the primary role color and omit display name effects.",
    },
    animateEffects: {
        type: OptionType.BOOLEAN,
        default: false,
        description: 'Animate role gradients and display name effects on non-primary names. This is disabled by "Ignore Effects" and reduced motion.',
    },
    alwaysAnimateEffects: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Force display name effects to animate when they would already be visible, even without hover.",
    },
    gradientGlow: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Add a glow to animated user gradients the same way server role gradients glow.",
    },
    nameSeparator: {
        type: OptionType.STRING,
        description: "The separator to use between names. The default is a single space.",
        default: " ",
    },
    friendNameOnlyInDirectMessages: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Only display friend names when in DMs, and not in servers.",
    },
    customNameOnlyInDirectMessages: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Only display custom names when in DMs, and not in servers.",
    },
    includedNames: {
        type: OptionType.STRING,
        description: "The order to display usernames, display names, nicknames, friend names, and custom names. Use placeholders: {user}, {display}, {nick}, {friend}, {custom}.",
        default: "{custom, friend, nick} [{display}] (@{user})",
    },
    customNameColor: {
        type: OptionType.STRING,
        description: "Color for custom names when not first displayed.",
        default: "Role-25",
    },
    friendNameColor: {
        type: OptionType.STRING,
        description: "Color for friend nicknames when not first displayed.",
        default: "Role-25",
    },
    nicknameColor: {
        type: OptionType.STRING,
        description: "Color for server nicknames when not first displayed.",
        default: "Role-25",
    },
    displayNameColor: {
        type: OptionType.STRING,
        description: "Color for display names when not first displayed.",
        default: "Role-25",
    },
    usernameColor: {
        type: OptionType.STRING,
        description: "Color for usernames when not first displayed.",
        default: "Role-25",
    },
    triggerNameRerender: {
        type: OptionType.BOOLEAN,
        description: "Trigger a name rerender by toggling this setting.",
        default: false,
        hidden: true,
    },
});

const TEMPLATE_ITEM_RE = /([^ {]*)\{([^}]+)\}([^ ]*)/g;

function formatAuthorName(author: Record<string, any>, nick?: string | null): string | null {
    if (!author || typeof author.username !== "string") return null;
    const isBot = Boolean(author.bot);
    const disc = author.discriminator && author.discriminator !== "0" ? `#${author.discriminator}` : "";
    const userVal = settings.store.discriminators && isBot && disc ? `${author.username}${disc}` : author.username;
    const displayVal = typeof author.global_name === "string" && author.global_name ? author.global_name : null;
    const nickVal = typeof nick === "string" && nick ? nick : null;

    const values: Record<string, string | null> = {
        custom: null,
        friend: null,
        nick: nickVal,
        display: displayVal,
        user: userVal,
    };

    const template = settings.store.includedNames || "{custom, friend, nick} [{display}] (@{user})";
    const used = new Set<string>();
    const parts: string[] = [];

    TEMPLATE_ITEM_RE.lastIndex = 0;
    let m: RegExpExecArray | null;
    while ((m = TEMPLATE_ITEM_RE.exec(template)) !== null) {
        const [, prefix, keysRaw, suffix] = m;
        const keys = keysRaw.split(",").map(s => s.trim().toLowerCase());
        let picked: string | null = null;
        for (const k of keys) {
            const candidate = values[k];
            if (!candidate) continue;
            if (settings.store.removeDuplicates && used.has(candidate.toLowerCase())) continue;
            picked = candidate;
            break;
        }
        if (picked) {
            used.add(picked.toLowerCase());
            parts.push(`${prefix}${picked}${suffix}`);
        }
    }

    if (parts.length === 0) return null;
    const sep = settings.store.nameSeparator ?? " ";
    return parts.join(sep);
}

function rewriteMessageNames(msg: Record<string, any>): boolean {
    if (!msg || typeof msg !== "object") return false;
    let changed = false;

    if (settings.store.messages && msg.author) {
        const nick = typeof msg.member?.nick === "string" ? msg.member.nick : null;
        const formatted = formatAuthorName(msg.author, nick);
        if (formatted) {
            if (msg.member && typeof msg.member === "object") {
                if (msg.member.nick !== formatted) {
                    msg.member.nick = formatted;
                    changed = true;
                }
            } else if (msg.author.global_name !== formatted) {
                msg.author.global_name = formatted;
                changed = true;
            }
        }
    }

    if (settings.store.replies && msg.referenced_message?.author) {
        const refNick = typeof msg.referenced_message.member?.nick === "string" ? msg.referenced_message.member.nick : null;
        const formatted = formatAuthorName(msg.referenced_message.author, refNick);
        if (formatted && msg.referenced_message.author.global_name !== formatted) {
            msg.referenced_message.author.global_name = formatted;
            changed = true;
        }
    }

    return changed;
}

definePlugin({
    name: "ShowMeYourName",
    description: "Display any permutation of custom nicknames, friend nicknames, server nicknames, display names, and usernames in chat.",
    authors: [
        { name: "Etorix", id: "94597845868355584" },
        { name: "rini", id: "0" },
        { name: "TheKodeToad", id: "706152404072267788" },
        { name: "sadan", id: "521819891141967883" },
        { name: "prism", id: "390884143749136386" },
        { name: "penguinwokrs", id: "385266832136863746" },
    ],
    tags: ["Appearance", "Customisation"],
    settings,

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (rewriteMessageNames(msg)) return msg;
        },
        MESSAGE_UPDATE(msg: Record<string, any>) {
            if (rewriteMessageNames(msg)) return msg;
        },
    },
});
