const { OptionType, definePlugin, definePluginSettings, stores, messages } = equicord;

const settings = definePluginSettings({
    oneBadgePerChannel: { type: OptionType.BOOLEAN, default: false, description: "Show only one badge per channel", restartNeeded: true },
    showTextBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Text badge", restartNeeded: true },
    showVoiceBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Voice badge", restartNeeded: true },
    showCategoryBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Category badge", restartNeeded: true },
    showDirectoryBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Directory badge", restartNeeded: true },
    showAnnouncementThreadBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Announcement Thread badge", restartNeeded: true },
    showPublicThreadBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Public Thread badge", restartNeeded: true },
    showPrivateThreadBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Private Thread badge", restartNeeded: true },
    showStageBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Stage badge", restartNeeded: true },
    showAnnouncementBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Announcement badge", restartNeeded: true },
    showForumBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Forum badge", restartNeeded: true },
    showMediaBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Media badge", restartNeeded: true },
    showNSFWBadge: { type: OptionType.BOOLEAN, default: true, description: "Show NSFW badge", restartNeeded: true },
    showLockedBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Locked badge", restartNeeded: true },
    showRulesBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Rules badge", restartNeeded: true },
    showUnknownBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Unknown badge", restartNeeded: true },

    textBadgeLabel: { type: OptionType.STRING, default: "Text", description: "Text badge label", restartNeeded: true },
    voiceBadgeLabel: { type: OptionType.STRING, default: "Voice", description: "Voice badge label", restartNeeded: true },
    categoryBadgeLabel: { type: OptionType.STRING, default: "Category", description: "Category badge label", restartNeeded: true },
    announcementBadgeLabel: { type: OptionType.STRING, default: "News", description: "Announcement badge label", restartNeeded: true },
    announcementThreadBadgeLabel: { type: OptionType.STRING, default: "News Thread", description: "Announcement Thread badge label", restartNeeded: true },
    publicThreadBadgeLabel: { type: OptionType.STRING, default: "Thread", description: "Public Thread badge label", restartNeeded: true },
    privateThreadBadgeLabel: { type: OptionType.STRING, default: "Private Thread", description: "Private Thread badge label", restartNeeded: true },
    stageBadgeLabel: { type: OptionType.STRING, default: "Stage", description: "Stage badge label", restartNeeded: true },
    directoryBadgeLabel: { type: OptionType.STRING, default: "Directory", description: "Directory badge label", restartNeeded: true },
    forumBadgeLabel: { type: OptionType.STRING, default: "Forum", description: "Forum badge label", restartNeeded: true },
    mediaBadgeLabel: { type: OptionType.STRING, default: "Media", description: "Media badge label", restartNeeded: true },
    nsfwBadgeLabel: { type: OptionType.STRING, default: "NSFW", description: "NSFW badge label", restartNeeded: true },
    lockedBadgeLabel: { type: OptionType.STRING, default: "Locked", description: "Locked badge label", restartNeeded: true },
    rulesBadgeLabel: { type: OptionType.STRING, default: "Rules", description: "Rules badge label", restartNeeded: true },
    unknownBadgeLabel: { type: OptionType.STRING, default: "Unknown", description: "Unknown badge label", restartNeeded: true },

    textBadgeColor: { type: OptionType.STRING, default: "", description: "Text badge color", restartNeeded: true },
    voiceBadgeColor: { type: OptionType.STRING, default: "", description: "Voice badge color", restartNeeded: true },
    categoryBadgeColor: { type: OptionType.STRING, default: "", description: "Category badge color", restartNeeded: true },
    announcementBadgeColor: { type: OptionType.STRING, default: "", description: "Announcement badge color", restartNeeded: true },
    announcementThreadBadgeColor: { type: OptionType.STRING, default: "", description: "Announcement Thread badge color", restartNeeded: true },
    publicThreadBadgeColor: { type: OptionType.STRING, default: "", description: "Public Thread badge color", restartNeeded: true },
    privateThreadBadgeColor: { type: OptionType.STRING, default: "", description: "Private Thread badge color", restartNeeded: true },
    stageBadgeColor: { type: OptionType.STRING, default: "", description: "Stage badge color", restartNeeded: true },
    directoryBadgeColor: { type: OptionType.STRING, default: "", description: "Directory badge color", restartNeeded: true },
    forumBadgeColor: { type: OptionType.STRING, default: "", description: "Forum badge color", restartNeeded: true },
    mediaBadgeColor: { type: OptionType.STRING, default: "", description: "Media badge color", restartNeeded: true },
    nsfwBadgeColor: { type: OptionType.STRING, default: "", description: "NSFW badge color", restartNeeded: true },
    lockedBadgeColor: { type: OptionType.STRING, default: "", description: "Locked badge color", restartNeeded: true },
    rulesBadgeColor: { type: OptionType.STRING, default: "", description: "Rules badge color", restartNeeded: true },
    unknownBadgeColor: { type: OptionType.STRING, default: "", description: "Unknown badge color", restartNeeded: true },
});

function badgesForChannel(ch: Record<string, any>): string[] {
    const out: string[] = [];
    const t = Number(ch.type);
    if (t === 0 && settings.store.showTextBadge) out.push(settings.store.textBadgeLabel);
    else if (t === 2 && settings.store.showVoiceBadge) out.push(settings.store.voiceBadgeLabel);
    else if (t === 4 && settings.store.showCategoryBadge) out.push(settings.store.categoryBadgeLabel);
    else if (t === 5 && settings.store.showAnnouncementBadge) out.push(settings.store.announcementBadgeLabel);
    else if (t === 10 && settings.store.showAnnouncementThreadBadge) out.push(settings.store.announcementThreadBadgeLabel);
    else if (t === 11 && settings.store.showPublicThreadBadge) out.push(settings.store.publicThreadBadgeLabel);
    else if (t === 12 && settings.store.showPrivateThreadBadge) out.push(settings.store.privateThreadBadgeLabel);
    else if (t === 13 && settings.store.showStageBadge) out.push(settings.store.stageBadgeLabel);
    else if (t === 14 && settings.store.showDirectoryBadge) out.push(settings.store.directoryBadgeLabel);
    else if (t === 15 && settings.store.showForumBadge) out.push(settings.store.forumBadgeLabel);
    else if (t === 16 && settings.store.showMediaBadge) out.push(settings.store.mediaBadgeLabel);
    else if (settings.store.showUnknownBadge) out.push(settings.store.unknownBadgeLabel);
    if (ch.nsfw && settings.store.showNSFWBadge) out.push(settings.store.nsfwBadgeLabel);
    return settings.store.oneBadgePerChannel ? out.slice(0, 1) : out;
}

definePlugin({
    name: "ChannelBadges",
    description: "Adds badges to channels based on their type",
    tags: ["Appearance", "Customisation", "Servers"],
    authors: [
        { name: "creations", id: "209830981060788225" },
        { name: "thororen", id: "848339671629299742" },
    ],
    settings,

    commands: [
        {
            name: "channeltype",
            description: "Show computed ChannelBadges for a channel",
            usage: "/channeltype [channelId]",
            execute(ctx) {
                const cid = ctx.args[0] || ctx.channelId;
                const ch = stores.channel(cid);
                if (!ch) {
                    messages.sendBotMessage(ctx.channelId, `Channel ${cid} not cached.`);
                    return { cancel: true };
                }
                const list = badgesForChannel(ch);
                messages.sendBotMessage(ctx.channelId, `#${ch.name || cid} badges: [${list.join("] [")}]`);
                return { cancel: true };
            },
        },
    ],
});
