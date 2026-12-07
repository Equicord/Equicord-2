const { definePlugin, ui, stores, messages, native } = equicord;

const cleanups: (() => void)[] = [];

function inspectRoles(event: Equicord.UiClickEvent): void {
    const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined) || "";
    const guild = guildId ? stores.guild(String(guildId)) : undefined;
    if (!guild) {
        native.showToast?.("Open a server to inspect role members.", "info");
        return;
    }

    const roles: any[] = Array.isArray(guild.roles) ? guild.roles : [];
    const members: any[] = Array.isArray(guild.members) ? guild.members : [];
    const sortDesc = (list: any[]) => [...list].sort((a, b) => Number(b?.position ?? 0) - Number(a?.position ?? 0));

    let targetRoles: any[];
    let title: string;

    if (event.userId) {
        const user = stores.user(event.userId);
        const displayName = user?.global_name || user?.username || event.userId;
        const member = members.find(m => String(m?.user?.id ?? m?.user_id ?? "") === String(event.userId));
        const memberRoleIds = new Set<string>(Array.isArray(member?.roles) ? member.roles.map(String) : []);
        targetRoles = sortDesc(roles.filter(r => r?.id && memberRoleIds.has(String(r.id))));
        title = `Clickable Roles — ${displayName}`;
    } else {
        targetRoles = sortDesc(roles.filter(r => r?.id && String(r.id) !== String(guild.id))).slice(0, 15);
        title = `Clickable Roles — ${guild.name || guild.id}`;
    }

    if (!targetRoles.length) {
        native.showToast?.("No cached roles found in this context.", "info");
        return;
    }

    const lines = targetRoles.slice(0, 15).map(role => {
        const roleId = String(role.id);
        const matched = members.filter(m => Array.isArray(m?.roles) && m.roles.map(String).includes(roleId));
        const names = matched.slice(0, 5).map(m => m?.user?.username || m?.user_id || "?");
        const sample = names.length ? `: ${names.join(", ")}${matched.length > 5 ? ", ..." : ""}` : "";
        return `• ${role.name} (${matched.length} cached member${matched.length === 1 ? "" : "s"}${sample})`;
    });

    ui.modals.alert(title, lines.join("\n"));
}

definePlugin({
    name: "ClickableRoles",
    description: "Click on roles in user profiles and the member list to see which members have them.",
    tags: ["Appearance", "Roles"],
    authors: [{ name: "prism", id: "390884143749136386" }],

    start() {
        cleanups.push(
            ui.profileSections.add("clickable-roles", {
                icon: "icons/Shield.svg",
                label: "Clickable Roles",
                onClick(event) {
                    inspectRoles(event);
                },
            }),
            ui.memberList.add("clickable-roles", {
                icon: "icons/Shield.svg",
                label: "Clickable Roles",
                onClick(event) {
                    inspectRoles({ ...event, userId: undefined });
                },
            }),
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
