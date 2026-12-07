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

function resolveCandidateRoles(event: Equicord.UiClickEvent): Record<string, any>[] {
    const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined) || "";
    const guild = guildId ? stores.guild(String(guildId)) : undefined;
    if (!guild) return [];
    const roles: any[] = Array.isArray(guild.roles) ? guild.roles : [];
    const sortDesc = (list: any[]) => [...list].sort((a, b) => Number(b?.position ?? 0) - Number(a?.position ?? 0));

    if (event.userId) {
        const members: any[] = Array.isArray(guild.members) ? guild.members : [];
        const member = members.find(m => String(m?.user?.id ?? m?.user_id ?? "") === String(event.userId));
        if (member && Array.isArray(member.roles)) {
            const memberRoleIds = new Set(member.roles.map(String));
            const matched = roles.filter(r => r?.id && memberRoleIds.has(String(r.id)));
            if (matched.length) return sortDesc(matched);
        }
    }
    return sortDesc(roles);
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
                id: "vc-copy-role-color",
                label: "Copy Role Color",
                onClick(event) {
                    const roles = resolveCandidateRoles(event);
                    const colored = roles.find(r => Number(r?.color ?? 0) > 0);
                    if (!colored) {
                        native.showToast?.("No colored role found in this context.", "warning");
                        return;
                    }
                    const hex = `#${(Number(colored.color) & 0xffffff).toString(16).padStart(6, "0")}`;
                    native.copyToClipboard?.(hex);
                    native.showToast?.(`Copied role color ${hex} (${colored.name || colored.id}).`, "success");
                },
            }),
            ui.contextMenus.add("dev-context", {
                id: "vc-view-role-icon",
                label: "View Role Icon",
                onClick(event) {
                    const roles = resolveCandidateRoles(event);
                    const withIcon = roles.find(r => typeof r?.icon === "string" && r.icon.length > 0);
                    if (!withIcon) {
                        native.showToast?.("No role icon found in this context.", "info");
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
