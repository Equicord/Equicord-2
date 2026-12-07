const { definePlugin, ui, stores, messages, native, RestAPI, users } = equicord;

const MAX_VISIBLE_MEMBERS = 20;
const CACHE_TTL = 60_000;

const cleanups: (() => void)[] = [];
const memberCache = new Map<string, { ids: string[]; timestamp: number; }>();

function getCachedMemberIds(guildId: string, roleId: string): string[] | null {
    const cached = memberCache.get(`${guildId}-${roleId}`);
    if (cached && Date.now() - cached.timestamp < CACHE_TTL) return cached.ids;
    return null;
}

function setCachedMemberIds(guildId: string, roleId: string, ids: string[]): void {
    memberCache.set(`${guildId}-${roleId}`, { ids, timestamp: Date.now() });
}

async function fetchRoleMemberIds(guildId: string, roleId: string, guild: Record<string, any>): Promise<string[]> {
    const cached = getCachedMemberIds(guildId, roleId);
    if (cached) return cached;

    try {
        const res = await RestAPI.get<string[]>({
            url: `/guilds/${guildId}/roles/${roleId}/member-ids`,
        });
        if (Array.isArray(res.body)) {
            const ids = res.body.map(String);
            setCachedMemberIds(guildId, roleId, ids);
            return ids;
        }
    } catch {
        // Fall back to locally cached guild members if endpoint is restricted or unavailable
    }

    const members: any[] = Array.isArray(guild.members) ? guild.members : [];
    return members
        .filter(m => Array.isArray(m?.roles) && m.roles.map(String).includes(roleId))
        .map(m => String(m?.user?.id ?? m?.user_id ?? ""))
        .filter(Boolean);
}

function resolveUserName(userId: string, guild: Record<string, any>): string {
    const stored = stores.user(userId);
    if (stored?.global_name || stored?.username) return stored.global_name || stored.username;
    const cachedUser = users.get(userId);
    if (cachedUser?.globalName || cachedUser?.username) return cachedUser.globalName || cachedUser.username;
    const members: any[] = Array.isArray(guild.members) ? guild.members : [];
    const member = members.find(m => String(m?.user?.id ?? m?.user_id ?? "") === userId);
    return member?.nick || member?.user?.global_name || member?.user?.username || userId;
}

async function inspectRoles(event: Equicord.UiClickEvent): Promise<void> {
    const guildId = String(event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : "") || "");
    const guild = guildId ? stores.guild(guildId) : undefined;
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
        const displayName = resolveUserName(event.userId, guild);
        const member = members.find(m => String(m?.user?.id ?? m?.user_id ?? "") === String(event.userId));
        const memberRoleIds = new Set<string>(Array.isArray(member?.roles) ? member.roles.map(String) : []);
        targetRoles = sortDesc(roles.filter(r => r?.id && memberRoleIds.has(String(r.id))));
        title = `Clickable Roles — ${displayName}`;
    } else {
        targetRoles = sortDesc(roles.filter(r => r?.id && String(r.id) !== String(guild.id))).slice(0, 15);
        title = `Clickable Roles — ${guild.name || guild.id}`;
    }

    if (!targetRoles.length) {
        native.showToast?.("No roles found in this context.", "info");
        return;
    }

    const selected = targetRoles.slice(0, 10);
    const lines = await Promise.all(selected.map(async role => {
        const roleId = String(role.id);
        const ids = await fetchRoleMemberIds(guildId, roleId, guild);
        const visible = ids.slice(0, 5).map(id => resolveUserName(id, guild));
        const overflow = ids.length > 5 ? `, and ${ids.length - 5} more` : "";
        const sample = visible.length ? `: ${visible.join(", ")}${overflow}` : "";
        return `• ${role.name} (${ids.length} member${ids.length === 1 ? "" : "s"}${sample})`;
    }));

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
                tooltip: "Inspect members for each role on this profile",
                onClick(event) {
                    void inspectRoles(event);
                },
            }),
            ui.memberList.add("clickable-roles", {
                icon: "icons/Shield.svg",
                label: "Clickable Roles",
                tooltip: "Inspect members for roles in this server",
                onClick(event) {
                    void inspectRoles({ ...event, userId: undefined });
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
        memberCache.clear();
    },

    commands: [
        {
            name: "rolemembers",
            description: "List server members who have a specific role",
            usage: "/rolemembers <roleNameOrId> [guildId]",
            execute(ctx) {
                const query = (ctx.args[0] || "").trim().toLowerCase();
                const guildId = String(ctx.args[1] || stores.channel(ctx.channelId)?.guild_id || "");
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
                void fetchRoleMemberIds(guildId, String(role.id), guild).then(ids => {
                    const names = ids.slice(0, MAX_VISIBLE_MEMBERS).map(id => resolveUserName(id, guild));
                    const overflow = ids.length > MAX_VISIBLE_MEMBERS ? ` (and ${ids.length - MAX_VISIBLE_MEMBERS} more)` : "";
                    messages.sendBotMessage(
                        ctx.channelId,
                        names.length
                            ? `Members with ${role.name} (${ids.length}): ${names.join(", ")}${overflow}`
                            : `No members found with role ${role.name}.`,
                    );
                });
                return { cancel: true };
            },
        },
    ],
});
