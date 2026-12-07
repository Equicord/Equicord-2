const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, RestAPI } = equicord;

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

function identifyMember(member: Record<string, any>): string {
    return String(member?.user?.id ?? member?.user_id ?? "");
}

async function summarizeGuild(guildId: string): Promise<string> {
    const cachedGuild = stores.guild(guildId);
    const result = await RestAPI.get({ url: `/guilds/${guildId}`, query: { with_counts: true } }).catch(() => undefined);
    const guild = result?.body ?? cachedGuild;
    if (!guild) return `Could not load server ${guildId}.`;
    const name = guild.name || guildId;
    const ownerId = guild.owner_id;
    const owner = ownerId ? stores.user(ownerId) : undefined;
    const ownerName = owner?.global_name || owner?.username;
    const memberCount = cachedGuild?.member_count ?? guild.approximate_member_count;
    const date = new Date(Number(BigInt(guildId) >> 22n) + 1420070400000);
    const channels = stores.channels(guildId);
    const roles: Record<string, any>[] = guild.roles ?? cachedGuild?.roles ?? [];
    const emojis: Record<string, any>[] = guild.emojis ?? cachedGuild?.emojis ?? [];
    const stickers: Record<string, any>[] = guild.stickers ?? cachedGuild?.stickers ?? [];
    const members: Record<string, any>[] = cachedGuild?.members ?? [];
    const memberIds = new Set(members.map(identifyMember));
    const relationshipNames = (relationships: Record<string, any>[]) => {
        const users = relationships
            .filter(relationship => memberIds.has(String(relationship.id)))
            .map(relationship => stores.user(String(relationship.id)) ?? relationship.user ?? relationship);
        if (settings.store.sorting !== "none") {
            const byUsername = settings.store.sorting === "username";
            const key = (user: Record<string, any>) => String((byUsername ? user.username : user.global_name || user.username) || user.id || "");
            users.sort((left, right) => key(left).localeCompare(key(right)));
        }
        return users.map(user => user.global_name || user.username || user.id).filter(Boolean).join(", ");
    };

    return [
        `${name} (${guildId})`,
        guild.description || "",
        `Created: ${date.toISOString().slice(0, 10)}`,
        `Owner: ${ownerName ? `${ownerName} (${ownerId})` : ownerId || "Unknown"}`,
        `Members: ${memberCount ?? "Unknown"}${cachedGuild?.member_count == null && memberCount != null ? " (approximate)" : ""}`,
        `Channels: ${channels.length}`,
        `Roles: ${roles.length}`,
        `Emojis: ${emojis.length} | Stickers: ${stickers.length}`,
        `Friends in cached members: ${relationshipNames(stores.friends()) || "None"}`,
        `Blocked users in cached members: ${relationshipNames(stores.blocked()) || "None"}`,
    ].filter(Boolean).join("\n");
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
        cleanups.push(
            ui.contextMenus.add("guild-context", {
                icon: "icons/CircleInformation.svg",
                id: "vc-server-info",
                label: "Server Info",
                async onClick(event) {
                    const guildId = event.guildId
                        || (event.channelId && stores.channel(event.channelId)?.guild_id)
                        || "";
                    ui.modals.alert(
                        "Server Info",
                        guildId ? await summarizeGuild(guildId) : "No server selected.",
                    );
                },
            }),
        );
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
                if (!/^\d+$/.test(guildId)) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /serverinfo <guildId>");
                    return { cancel: true };
                }
                void summarizeGuild(guildId).then(summary => messages.sendBotMessage(ctx.channelId, summary));
                return { cancel: true };
            },
        },
    ],
});
