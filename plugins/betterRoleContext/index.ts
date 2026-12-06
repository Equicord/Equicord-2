const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const settings = definePluginSettings({
    roleIconFileFormat: {
        type: OptionType.SELECT,
        description: "File format to use when viewing role icons",
        options: [
            { label: "png", value: "png", default: true },
            { label: "webp", value: "webp" },
            { label: "jpg", value: "jpg" },
        ],
    },
});

const cleanups: (() => void)[] = [];

definePlugin({
    name: "BetterRoleContext",
    description: "Adds options to copy role color / edit role / view role icon when right clicking roles in the user profile or in the member list",
    tags: ["Roles", "Appearance"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "goodbee", id: "658968552606400512" },
        { name: "NightmareSan", id: "304239816466235392" },
    ],
    settings,

    start() {
        cleanups.push(
            ui.contextMenus.add("dev-context", { id: "vc-copy-role-color", label: "Copy Role Color" }),
            ui.contextMenus.add("dev-context", { id: "vc-view-role-icon", label: "View Role Icon" }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "roleinfo",
            description: "Inspect and copy a role's hex color and icon URL",
            usage: "/roleinfo <roleNameOrId> [guildId]",
            execute(ctx) {
                const query = (ctx.args[0] || "").trim().toLowerCase();
                const guildId = ctx.args[1] || stores.channel(ctx.channelId)?.guild_id || "";
                const guild = guildId ? stores.guild(guildId) : undefined;
                if (!query || !guild) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /roleinfo <roleNameOrId> [guildId]");
                    return { cancel: true };
                }
                const roles: any[] = Array.isArray(guild.roles) ? guild.roles : [];
                const role = roles.find(r => String(r?.id) === query || String(r?.name ?? "").toLowerCase() === query);
                if (!role) {
                    messages.sendBotMessage(ctx.channelId, `Role "${query}" not found in server ${guildId}.`);
                    return { cancel: true };
                }
                const hex = `#${(Number(role.color ?? 0) & 0xffffff).toString(16).padStart(6, "0")}`;
                const iconUrl = role.icon
                    ? `https://cdn.discordapp.com/role-icons/${role.id}/${role.icon}.${settings.store.roleIconFileFormat || "png"}`
                    : "none";
                native.copyToClipboard?.(hex);
                messages.sendBotMessage(ctx.channelId, `Role ${role.name} (${role.id}) | Color: ${hex} (copied) | Icon: ${iconUrl}`);
                return { cancel: true };
            },
        },
    ],
});
