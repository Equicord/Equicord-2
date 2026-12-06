const { OptionType, definePlugin, definePluginSettings, stores, messages } = equicord;

const settings = definePluginSettings({
    simplifiedCard: {
        type: OptionType.SELECT,
        description: "What to do with Discord's simplified permissions card",
        options: [
            { label: "Hide it", value: "hide", default: true },
            { label: "Make it collapsible", value: "collapse" },
            { label: "Leave it visible", value: "show" },
        ],
    },
    collapsedByDefault: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Start the simplified permissions collapsed.",
    },
});

definePlugin({
    name: "AdvancedPermissions",
    description: "Show advanced permissions card by default.",
    tags: ["Utility"],
    authors: [{ name: "bastih18", id: "273797150880563201" }],
    settings,

    commands: [
        {
            name: "advperms",
            description: "Inspect raw channel permission overwrites for a channel",
            usage: "/advperms [channelId]",
            execute(ctx) {
                const cid = ctx.args[0] || ctx.channelId;
                const ch = stores.channel(cid);
                const overwrites: any[] = Array.isArray(ch?.permission_overwrites) ? ch.permission_overwrites : [];
                if (!overwrites.length) {
                    messages.sendBotMessage(ctx.channelId, `No permission overwrites cached for <#${cid}>.`);
                    return { cancel: true };
                }
                const lines = overwrites.slice(0, 15).map(ow =>
                    `• ${ow.type === 0 ? "Role" : "User"} ${ow.id}: allow=${ow.allow ?? "0"} deny=${ow.deny ?? "0"}`);
                messages.sendBotMessage(ctx.channelId, `Overwrites for <#${cid}>:\n${lines.join("\n")}`);
                return { cancel: true };
            },
        },
    ],
});
