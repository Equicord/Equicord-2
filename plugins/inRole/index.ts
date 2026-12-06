const { definePlugin, native } = equicord;

const channelToGuild = new Map<string, string>();
const guildRoles = new Map<string, Map<string, string>>(); // guildId -> (roleId -> roleName)
const guildMembers = new Map<string, Map<string, { name: string; roles: string[] }>>();

function recordGuild(g: Record<string, any>): void {
    if (typeof g?.id !== "string") return;
    if (Array.isArray(g.channels)) {
        for (const ch of g.channels) {
            if (typeof ch?.id === "string") channelToGuild.set(ch.id, g.id);
        }
    }
    if (Array.isArray(g.roles)) {
        let map = guildRoles.get(g.id);
        if (!map) {
            map = new Map();
            guildRoles.set(g.id, map);
        }
        for (const r of g.roles) {
            if (typeof r?.id === "string" && typeof r?.name === "string") map.set(r.id, r.name);
        }
    }
    if (Array.isArray(g.members)) {
        let map = guildMembers.get(g.id);
        if (!map) {
            map = new Map();
            guildMembers.set(g.id, map);
        }
        for (const m of g.members) {
            if (typeof m?.user?.id === "string") {
                map.set(m.user.id, {
                    name: m.nick || m.user.global_name || m.user.username || m.user.id,
                    roles: Array.isArray(m.roles) ? m.roles.map(String) : [],
                });
            }
        }
    }
}

definePlugin({
    name: "InRole",
    description: "Know who is in a role with the role context menu or /inrole command (read plugin info!)",
    authors: [{ name: "nin0dev", id: "1395533040914141235" }],
    tags: ["Commands", "Roles"],

    stop() {
        channelToGuild.clear();
        guildRoles.clear();
        guildMembers.clear();
    },

    gateway: {
        READY(data: { guilds?: Record<string, any>[] }) {
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) recordGuild(g);
            }
        },
        GUILD_CREATE(g: Record<string, any>) {
            recordGuild(g);
        },
        GUILD_MEMBER_UPDATE(m: { guild_id?: string; user?: { id?: string; username?: string; global_name?: string }; nick?: string; roles?: string[] }) {
            if (typeof m?.guild_id !== "string" || typeof m?.user?.id !== "string") return;
            let map = guildMembers.get(m.guild_id);
            if (!map) {
                map = new Map();
                guildMembers.set(m.guild_id, map);
            }
            map.set(m.user.id, {
                name: m.nick || m.user.global_name || m.user.username || m.user.id,
                roles: Array.isArray(m.roles) ? m.roles.map(String) : [],
            });
        },
    },

    onBeforeMessageSend(channelId, message) {
        const match = message.content?.trim().match(/^\/inrole\s+(.+)$/i);
        if (!match) return;
        const query = match[1].trim().replace(/^<@&(\d+)>$/, "$1");
        const guildId = channelToGuild.get(channelId);
        if (!guildId) {
            native.showToast?.("InRole: /inrole only works inside a server channel.");
            return { cancel: true };
        }

        const roles = guildRoles.get(guildId) ?? new Map<string, string>();
        let targetId: string | null = roles.has(query) ? query : null;
        if (!targetId) {
            const lower = query.toLowerCase();
            for (const [id, name] of roles) {
                if (name.toLowerCase() === lower) {
                    targetId = id;
                    break;
                }
            }
        }
        if (!targetId) {
            native.showToast?.(`InRole: role "${query}" not found.`);
            return { cancel: true };
        }

        const roleName = roles.get(targetId) ?? targetId;
        const members = guildMembers.get(guildId) ?? new Map();
        const found: string[] = [];
        for (const member of members.values()) {
            if (member.roles.includes(targetId)) found.push(member.name);
        }
        const preview = found.length > 0 ? found.slice(0, 12).join(", ") + (found.length > 12 ? ` (+${found.length - 12} more)` : "") : "none cached";
        native.showToast?.(`Members in @${roleName} (${found.length}): ${preview}`);
        return { cancel: true };
    },
});
