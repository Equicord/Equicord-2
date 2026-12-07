const { OptionType, definePlugin, definePluginSettings, dataStore, stores, ui, messages, native } = equicord;

const CUSTOM_NICKNAMES_KEY = "SMYNCustomNicknames";
let customNicknames: Record<string, string> = {};
let removeUserMenu: (() => void) | null = null;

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
        description: "Append discriminators to usernames for bots. Discriminators were deprecated for users, but are still used for bots. By default, a bot's username is equivalent to a user's global name, therefore multiple bots can have the same username. Appending discriminators makes them unique again.",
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
        description: "The order to display usernames, display names, nicknames, friend names, and custom names. Use the following placeholders: {user}, {display}, {nick}, {friend}, {custom}. You can provide multiple name options to use as fallbacks if one is unavailable by separating them with commas as such: {custom, friend, nick}. You can have up to three prefixes and three suffixes per name.",
        default: "{custom, friend, nick} [{display}] (@{user})",
    },
    customNameColor: {
        type: OptionType.STRING,
        description: 'The color to use for the custom name you assigned a user if it\'s not the first displayed. Accepts any valid CSS input. Use "Role" to follow the user\'s top role colors, nitro effect colors, or IRCColors color if enabled. Use "Role+-#" to adjust the brightness by that percentage (ex: "Role+15")',
        default: "Role-25",
    },
    friendNameColor: {
        type: OptionType.STRING,
        description: 'The color to use for a friend\'s nickname if it\'s not the first displayed. Accepts any valid CSS input. Use "Role" to follow the user\'s top role colors, nitro effect colors, or IRCColors color if enabled. Use "Role+-#" to adjust the brightness by that percentage (ex: "Role+15")',
        default: "Role-25",
    },
    nicknameColor: {
        type: OptionType.STRING,
        description: 'The color to use for the nickname if it\'s not the first displayed. Accepts any valid CSS input. Use "Role" to follow the user\'s top role colors, nitro effect colors, or IRCColors color if enabled. Use "Role+-#" to adjust the brightness by that percentage (ex: "Role+15")',
        default: "Role-25",
    },
    displayNameColor: {
        type: OptionType.STRING,
        description: 'The color to use for the display name if it\'s not the first displayed. Accepts any valid CSS input. Use "Role" to follow the user\'s top role colors, nitro effect colors, or IRCColors color if enabled. Use "Role+-#" to adjust the brightness by that percentage (ex: "Role+15")',
        default: "Role-25",
    },
    usernameColor: {
        type: OptionType.STRING,
        description: 'The color to use for the username if it\'s not the first displayed. Accepts any valid CSS input. Use "Role" to follow the user\'s top role colors, nitro effect colors, or IRCColors color if enabled. Use "Role+-#" to adjust the brightness by that percentage (ex: "Role+15")',
        default: "Role-25",
    },
    triggerNameRerender: {
        type: OptionType.BOOLEAN,
        description: "Trigger a name rerender by toggling this setting.",
        default: false,
        hidden: true,
    },
});

const TEMPLATE_PATTERN = /(?:\{(?:custom|friend|nick|display|user)(?:,\s*(?:custom|friend|nick|display|user))*\})/iu;

interface RenderedPart {
    prefix: string;
    name: string;
    type: string;
    suffix: string;
}

function splitTemplate(template: string): string[] {
    return template.trim().split(/(?<!,\s*)\s+/).filter(Boolean);
}

function parseTemplateItem(entry: string) {
    const [prefix, suffix] = entry.split(TEMPLATE_PATTERN);
    const body = entry.slice(prefix?.length ?? 0, suffix ? entry.length - suffix.length : entry.length);
    const keys = body.trim().replace(/[{}]/g, "").split(/,\s*/).map(s => s.trim().toLowerCase()).filter(Boolean);
    return {
        prefix: prefix ? prefix.trim() : "",
        suffix: suffix ? suffix.trim() : "",
        keys,
    };
}

function formatAuthorName(author: Record<string, any>, nick: string | null, inGuild: boolean): string | null {
    if (!author || typeof author.username !== "string") return null;
    const userId = String(author.id ?? "");
    const isBot = Boolean(author.bot);
    const hasBotDisc = isBot && author.discriminator && !isNaN(Number(author.discriminator)) && Number(author.discriminator) !== 0;
    const userVal = settings.store.discriminators && hasBotDisc ? `${author.username}#${author.discriminator}` : author.username;
    const displayVal = settings.store.discriminators && hasBotDisc
        ? author.username
        : (typeof author.global_name === "string" && author.global_name ? author.global_name : null);
    const nickVal = typeof nick === "string" && nick ? nick : null;

    const rel = userId ? stores.relationship(userId) : undefined;
    const rawFriend = typeof rel?.nickname === "string" && rel.nickname ? rel.nickname : null;
    const friendVal = (inGuild && settings.store.friendNameOnlyInDirectMessages) ? null : rawFriend;

    const rawCustom = userId && customNicknames[userId] ? customNicknames[userId] : null;
    const customVal = (inGuild && settings.store.customNameOnlyInDirectMessages) ? null : rawCustom;

    const values: Record<string, string | null> = {
        custom: customVal,
        friend: friendVal,
        nick: nickVal,
        display: displayVal,
        user: userVal,
    };

    const template = settings.store.includedNames || "{custom, friend, nick} [{display}] (@{user})";
    const items = splitTemplate(template);
    const outputs: (RenderedPart | null)[] = [];

    for (const item of items) {
        const { prefix, suffix, keys } = parseTemplateItem(item);
        let chosenName: string | null = null;
        let chosenType = "";
        for (const k of keys) {
            if (!(k in values)) continue;
            if (values[k]) {
                chosenName = values[k];
                chosenType = k;
                break;
            }
        }
        if (chosenName) {
            outputs.push({ prefix, name: chosenName, type: chosenType, suffix });
        }
    }

    if (!outputs.length) return null;

    if (settings.store.removeDuplicates) {
        const uniqueCount = new Set(outputs.filter(Boolean).map(p => p!.name.toLowerCase())).size;
        const prioritizeUsername = uniqueCount > 1;
        for (let i = outputs.length - 1; i > 0; i--) {
            const later = outputs[i];
            if (!later) continue;
            for (let j = i - 1; j >= 0; j--) {
                const earlier = outputs[j];
                if (!earlier) continue;
                if (later.name.toLowerCase() === earlier.name.toLowerCase()) {
                    if (later.type === "user" && prioritizeUsername) {
                        outputs[j] = null;
                    } else {
                        outputs[i] = null;
                        break;
                    }
                }
            }
        }
    }

    const remaining = outputs.filter((p): p is RenderedPart => p !== null);
    if (!remaining.length) return null;

    const sep = settings.store.nameSeparator ?? " ";
    const [first, ...rest] = remaining;
    return [first.name, ...rest.map(p => `${p.prefix}${p.name}${p.suffix}`)].join(sep);
}

function rewriteMessageNames(msg: Record<string, any>): boolean {
    if (!msg || typeof msg !== "object") return false;
    const inGuild = Boolean(msg.guild_id);
    let changed = false;

    if (settings.store.messages && msg.author) {
        const nick = typeof msg.member?.nick === "string" ? msg.member.nick : null;
        const formatted = formatAuthorName(msg.author, nick, inGuild);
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
        const refMsg = msg.referenced_message;
        const refNick = typeof refMsg.member?.nick === "string" ? refMsg.member.nick : null;
        const formatted = formatAuthorName(refMsg.author, refNick, Boolean(refMsg.guild_id ?? msg.guild_id));
        if (formatted) {
            if (refMsg.member && typeof refMsg.member === "object") {
                if (refMsg.member.nick !== formatted) {
                    refMsg.member.nick = formatted;
                    changed = true;
                }
            } else if (refMsg.author.global_name !== formatted) {
                refMsg.author.global_name = formatted;
                changed = true;
            }
        }
    }

    return changed;
}

async function saveCustomNickname(userId: string, nickname: string): Promise<void> {
    const trimmed = nickname.trim().slice(0, 32).trim();
    if (trimmed) customNicknames[userId] = trimmed;
    else delete customNicknames[userId];
    await dataStore.set(CUSTOM_NICKNAMES_KEY, customNicknames);
    settings.store.triggerNameRerender = !settings.store.triggerNameRerender;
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

    async start() {
        const saved = await dataStore.get<Record<string, string>>(CUSTOM_NICKNAMES_KEY);
        customNicknames = saved && typeof saved === "object" ? { ...saved } : {};
        removeUserMenu = ui.contextMenus.add("user-context", {
            id: "smyn-custom-nickname",
            icon: "icons/Pencil.svg",
            label: "Add / Change SMYN Nickname",
            onClick(event) {
                const userId = event.userId;
                const meId = stores.me()?.id;
                if (!userId || userId === meId) {
                    native.showToast?.("ShowMeYourName: select another user first.", "info");
                    return;
                }
                const existing = customNicknames[userId];
                const user = stores.user(userId);
                const label = user?.global_name || user?.username || userId;
                if (existing) {
                    ui.modals.confirm({
                        title: `SMYN Nickname — ${label}`,
                        body: `Current custom nickname: "${existing}"\n\nUse /smyn ${userId} <new nickname> to change it, or confirm below to reset it.`,
                        confirmText: "Reset SMYN Nickname",
                        onConfirm() {
                            void saveCustomNickname(userId, "").then(() => {
                                native.showToast?.(`Reset SMYN nickname for ${label}.`, "success");
                            });
                        },
                    });
                } else {
                    ui.modals.alert(
                        `Add SMYN Nickname — ${label}`,
                        `Run /smyn ${userId} <nickname> to assign a custom SMYN nickname (max 32 characters).`,
                    );
                }
            },
        });
    },

    stop() {
        removeUserMenu?.();
        removeUserMenu = null;
        customNicknames = {};
    },

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (rewriteMessageNames(msg)) return msg;
        },
        MESSAGE_UPDATE(msg: Record<string, any>) {
            if (rewriteMessageNames(msg)) return msg;
        },
    },

    commands: [
        {
            name: "smyn",
            description: "Set, inspect, or reset a custom ShowMeYourName nickname for a user",
            usage: "/smyn <userId> [nickname | reset]",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") ?? "";
                if (!userId) {
                    const count = Object.keys(customNicknames).length;
                    messages.sendBotMessage(ctx.channelId, `Usage: /smyn <userId> [nickname | reset] (${count} custom nickname(s) saved)`);
                    return { cancel: true };
                }
                const rest = ctx.args.slice(1).join(" ").trim();
                if (!rest) {
                    const current = customNicknames[userId];
                    messages.sendBotMessage(ctx.channelId, current ? `SMYN nickname for ${userId}: ${current}` : `No custom SMYN nickname set for ${userId}.`);
                    return { cancel: true };
                }
                if (rest.toLowerCase() === "reset" || rest.toLowerCase() === "clear") {
                    void saveCustomNickname(userId, "");
                    messages.sendBotMessage(ctx.channelId, `Reset SMYN nickname for ${userId}.`);
                    return { cancel: true };
                }
                const trimmed = rest.slice(0, 32).trim();
                void saveCustomNickname(userId, trimmed);
                messages.sendBotMessage(ctx.channelId, `Set SMYN nickname for ${userId} to "${trimmed}".`);
                return { cancel: true };
            },
        },
    ],
});
