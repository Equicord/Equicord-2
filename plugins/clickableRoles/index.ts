const { definePlugin, ui, stores, messages } = equicord;

const cleanups: (() => void)[] = [];

definePlugin({
    name: "ClickableRoles",
    description: "Click on roles in user profiles and the member list to see which members have them.",
    tags: ["Appearance", "Roles"],
    authors: [{ name: "prism", id: "390884143749136386" }],

    start() {
        cleanups.push(
            ui.profileSections.add("clickable-roles", { label: "Clickable Roles" }),
            ui.memberList.add("clickable-roles", { label: "Clickable Roles" }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "rolemembers",
            description: "List cached server members who have a specific role",
            usage: "/rolemembers <roleNameOrId> [guildId]",
            execute(ctx) {
                const query = (ctx.args[0] || "").trim().toLowerCase();
                const guildId = ctx.args[1] || stores.channel(ctx.channelId)?.guild_id || "";
                const guild = guildId ? stores.guild(guildId) : undefined;
                if (!query || !guild) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /rolemembers <roleNameOrId> [guildId]");
                    return { cancel: true };
                }
                const roles: any[] = Array.isArray(guild.roles) ? guild.roles : [];
                const role = roles.find(r => String(r?.id) === query || String(r?.name ?? "").toLowerCase() === query);
                if (!role) {
                    messages.sendBotMessage(ctx.channelId, `Role "${query}" not found.`);
                    return { cancel: true };
                }
                const members: any[] = Array.isArray(guild.members) ? guild.members : [];
                const matched = members.filter(m => Array.isArray(m?.roles) && m.roles.map(String).includes(String(role.id)));
                const names = matched.slice(0, 20).map(m => m?.user?.username || m?.user_id || "?");
                messages.sendBotMessage(
                    ctx.channelId,
                    names.length ? `Members with ${role.name} (${matched.length}): ${names.join(", ")}` : `No cached members have role ${role.name}.`,
                );
                return { cancel: true };
            },
        },
    ],
});
