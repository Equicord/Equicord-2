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

function findRole(event: Equicord.UiClickEvent) {
    const guildId = event.guildId || (event.channelId && stores.channel(event.channelId)?.guild_id);
    if (!guildId || !event.value || !/^\d+$/.test(event.value)) {
        native.showToast?.("No role ID was provided. Use /roleinfo <roleNameOrId> to select a role.", "info");
        return;
    }
    const guild = stores.guild(guildId);
    const role = guild?.roles?.find((item: Record<string, any>) => item.id === event.value);
    if (!guild || !role) {
        native.showToast?.("Could not find the selected role.", "warning");
        return;
    }
    return { guild, guildId: String(guildId), role };
}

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
            ui.contextMenus.add("dev-context", {
                icon: "icons/Copy.svg",
                id: "vc-copy-role-color",
                label: "Copy Role Color",
                onClick(event) {
                    const target = findRole(event);
                    if (!target) return;
                    const { role } = target;
                    const hex = `#${(Number(role.color) & 0xffffff).toString(16).padStart(6, "0")}`;
                    if (native.copyToClipboard?.(hex)) native.showToast?.(`Copied role color ${hex} (${role.name}).`, "success");
                },
            }),
            ui.contextMenus.add("dev-context", {
                icon: "icons/Image.svg",
                id: "vc-view-role-icon",
                label: "View Role Icon",
                onClick(event) {
                    const target = findRole(event);
                    if (!target) return;
                    const { role: withIcon } = target;
                    if (!withIcon.icon) {
                        native.showToast?.("This role has no icon.", "info");
                        return;
                    }
                    const fmt = settings.store.roleIconFileFormat || "png";
                    const iconUrl = `https://cdn.discordapp.com/role-icons/${withIcon.id}/${withIcon.icon}.${fmt}?size=512`;
                    native.copyToClipboard?.(iconUrl);
                    native.showToast?.(`Copied icon URL for role ${withIcon.name || withIcon.id}.`, "success");
                    ui.modals.confirm({
                        title: `Role Icon — ${withIcon.name || withIcon.id}`,
                        body: `Role icon URL (${fmt}) copied to clipboard:\n${iconUrl}`,
                        confirmText: "Open in Browser",
                        onConfirm() {
                            native.openExternal?.(iconUrl);
                        },
                    });
                },
            }),
            ui.contextMenus.add("dev-context", {
                icon: "icons/Pencil.svg",
                id: "vc-edit-role",
                label: "Edit Role",
                onClick(event) {
                    const target = findRole(event);
                    if (!target) return;
                    native.openExternal?.(`discord://-/guilds/${target.guildId}/roles/${target.role.id}`);
                },
            }),
            ui.contextMenus.add("dev-context", {
                icon: "icons/User.svg",
                id: "vc-view-role-members",
                label: "View Role Members",
                onClick(event) {
                    const target = findRole(event);
                    if (!target) return;
                    const members: Record<string, any>[] = target.guild.members ?? [];
                    const names = members.filter(member => target.role.id === target.guildId || member.roles?.includes(target.role.id))
                        .map(member => member.nick || member.user?.global_name || member.user?.username || member.user_id)
                        .filter(Boolean);
                    ui.modals.alert(`Role Members — ${target.role.name}`, names.join("\n") || "No members found in the local cache.");
                },
            }),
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
