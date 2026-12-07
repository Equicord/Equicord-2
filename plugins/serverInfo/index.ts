const { OptionType, definePlugin, definePluginSettings, ui, stores, messages } = equicord;

const settings = definePluginSettings({
    sorting: {
        type: OptionType.SELECT,
        description: "Username or if applicable Display Name",
        options: [
            { label: "Username", value: "username" },
            { label: "Display Name", value: "displayname", default: true },
            { label: "Dont Sort", value: "none" },
        ],
    },
});

const cleanups: (() => void)[] = [];

function summarizeGuild(guildId: string): string {
    const guild = stores.guild(guildId);
    if (!guild) return `Server ${guildId} is not cached in stores.`;
    const name = guild.name ?? guild.properties?.name ?? guildId;
    const ownerId = guild.owner_id ?? guild.properties?.owner_id ?? "unknown";
    const memberCount = guild.member_count ?? (Array.isArray(guild.members) ? guild.members.length : "?");
    const channels = stores.channels(guildId).length;
    const roles = Array.isArray(guild.roles) ? guild.roles.length : 0;
    const emojis = Array.isArray(guild.emojis) ? guild.emojis.length : 0;
    const stickers = Array.isArray(guild.stickers) ? guild.stickers.length : 0;
    return [
        `Server: ${name} (${guildId})`,
        `Owner: ${ownerId}`,
        `Members: ${memberCount} | Channels: ${channels} | Roles: ${roles}`,
        `Emojis: ${emojis} | Stickers: ${stickers}`,
    ].join("\n");
}

definePlugin({
    name: "ServerInfo",
    description: "Allows you to view info about a server",
    tags: ["Servers", "Utility"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "Z1xus", id: "377450600797044746" },
    ],
    settings,

    start() {
        for (const nav of ["guild-context", "guild-header-popout"]) {
            cleanups.push(
                ui.contextMenus.add(nav, {
                    id: "vc-server-info",
                    label: "Server Info",
                    onClick(event) {
                        const guildId = event.guildId
                            || (event.channelId && stores.channel(event.channelId)?.guild_id)
                            || stores.guilds()[0]?.id
                            || "";
                        ui.modals.alert(
                            "Server Info",
                            guildId ? summarizeGuild(guildId) : "No cached server found.",
                        );
                    },
                }),
            );
        }
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "serverinfo",
            description: "Display summary information about a server",
            usage: "/serverinfo [guildId]",
            execute(ctx) {
                const guildId = ctx.args[0] || stores.channel(ctx.channelId)?.guild_id || "";
                if (!guildId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /serverinfo <guildId>");
                    return { cancel: true };
                }
                messages.sendBotMessage(ctx.channelId, summarizeGuild(guildId));
                return { cancel: true };
            },
        },
    ],
});
