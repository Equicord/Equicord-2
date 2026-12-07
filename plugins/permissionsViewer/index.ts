const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, RestAPI } = equicord;

const PermissionsSortOrder = {
    HighestRole: 0,
    LowestRole: 1,
} as const;

// Discord developer documentation, Bitwise Permission Flags.
const PERMISSION_NAMES: Record<number, string> = {
    0: "CREATE_INSTANT_INVITE",
    1: "KICK_MEMBERS",
    2: "BAN_MEMBERS",
    3: "ADMINISTRATOR",
    4: "MANAGE_CHANNELS",
    5: "MANAGE_GUILD",
    6: "ADD_REACTIONS",
    7: "VIEW_AUDIT_LOG",
    8: "PRIORITY_SPEAKER",
    9: "STREAM",
    10: "VIEW_CHANNEL",
    11: "SEND_MESSAGES",
    12: "SEND_TTS_MESSAGES",
    13: "MANAGE_MESSAGES",
    14: "EMBED_LINKS",
    15: "ATTACH_FILES",
    16: "READ_MESSAGE_HISTORY",
    17: "MENTION_EVERYONE",
    18: "USE_EXTERNAL_EMOJIS",
    19: "VIEW_GUILD_INSIGHTS",
    20: "CONNECT",
    21: "SPEAK",
    22: "MUTE_MEMBERS",
    23: "DEAFEN_MEMBERS",
    24: "MOVE_MEMBERS",
    25: "USE_VAD",
    26: "CHANGE_NICKNAME",
    27: "MANAGE_NICKNAMES",
    28: "MANAGE_ROLES",
    29: "MANAGE_WEBHOOKS",
    30: "MANAGE_GUILD_EXPRESSIONS",
    31: "USE_APPLICATION_COMMANDS",
    32: "REQUEST_TO_SPEAK",
    33: "MANAGE_EVENTS",
    34: "MANAGE_THREADS",
    35: "CREATE_PUBLIC_THREADS",
    36: "CREATE_PRIVATE_THREADS",
    37: "USE_EXTERNAL_STICKERS",
    38: "SEND_MESSAGES_IN_THREADS",
    39: "USE_EMBEDDED_ACTIVITIES",
    40: "MODERATE_MEMBERS",
    41: "VIEW_CREATOR_MONETIZATION_ANALYTICS",
    42: "USE_SOUNDBOARD",
    43: "CREATE_GUILD_EXPRESSIONS",
    44: "CREATE_EVENTS",
    45: "USE_EXTERNAL_SOUNDS",
    46: "SEND_VOICE_MESSAGES",
    48: "SET_VOICE_CHANNEL_STATUS",
    49: "SEND_POLLS",
    50: "USE_EXTERNAL_APPS",
    51: "PIN_MESSAGES",
    52: "BYPASS_SLOWMODE",
};

function decodePermissions(bits: bigint): string[] {
    const names: string[] = [];
    for (let index = 0; bits > 0n; index++, bits >>= 1n) {
        if (bits & 1n) names.push(PERMISSION_NAMES[index] ?? `UNKNOWN_BIT_${index}`);
    }
    return names;
}

const ADMINISTRATOR = 1n << 3n;
const ALL_PERMISSIONS = Object.keys(PERMISSION_NAMES).reduce((mask, bit) => mask | (1n << BigInt(bit)), 0n);

interface Role {
    id: string;
    name: string;
    position: number;
    permissions: string;
}

interface Overwrite {
    id: string;
    type: number;
    allow: string;
    deny: string;
}

function bits(value: unknown): bigint {
    return /^\d+$/.test(String(value)) ? BigInt(String(value)) : 0n;
}

function describe(value: unknown): string {
    return decodePermissions(bits(value)).join(", ") || "None";
}

const settings = definePluginSettings({
    permissionsSortOrder: {
        description: "The sort method used for defining which role grants an user a certain permission",
        type: OptionType.SELECT,
        options: [
            { label: "Highest Role", value: PermissionsSortOrder.HighestRole, default: true },
            { label: "Lowest Role", value: PermissionsSortOrder.LowestRole },
        ],
    },
});

const cleanups: (() => void)[] = [];

function sortRolesDescending(roles: Role[]): Role[] {
    return [...roles].sort((left, right) => right.position - left.position);
}

function sortUserRoles(roles: Role[]): Role[] {
    const direction = settings.store.permissionsSortOrder === PermissionsSortOrder.LowestRole ? 1 : -1;
    return [...roles].sort((left, right) => direction * (left.position - right.position));
}

function sortPermissionOverwrites(overwrites: Overwrite[], roles: Role[]): Overwrite[] {
    const positions = new Map(roles.map(role => [role.id, role.position]));
    return [...overwrites].sort((a, b) => {
        if (a.type !== b.type) return a.type - b.type;
        if (a.type === 0 && b.type === 0) {
            return (positions.get(b.id) ?? -Infinity) - (positions.get(a.id) ?? -Infinity);
        }
        return 0;
    });
}

function overwritePermissions(base: bigint, overwrites: Overwrite[]): bigint {
    const allow = overwrites.reduce((mask, item) => mask | bits(item.allow), 0n);
    const deny = overwrites.reduce((mask, item) => mask | bits(item.deny), 0n);
    return (base & ~deny) | allow;
}

function effectivePermissions(guildId: string, userId: string, roles: Role[], overwrites: Overwrite[]): bigint {
    let base = roles.reduce((mask, role) => mask | bits(role.permissions), 0n);
    if (base & ADMINISTRATOR) return base | ALL_PERMISSIONS;
    const ids = new Set(roles.map(role => role.id));
    base = overwritePermissions(base, overwrites.filter(item => item.type === 0 && item.id === guildId));
    base = overwritePermissions(base, overwrites.filter(item => item.type === 0 && item.id !== guildId && ids.has(item.id)));
    return overwritePermissions(base, overwrites.filter(item => item.type === 1 && item.id === userId));
}

function describeGrantedPermissions(memberRoles: Role[], isOwner: boolean): string {
    const ordered = sortUserRoles(memberRoles);
    const grants: { text: string; position: number; }[] = [];
    if (isOwner) grants.push({ text: "SERVER_OWNER (Owner)", position: Infinity });
    for (const [bitKey, name] of Object.entries(PERMISSION_NAMES)) {
        const bit = 1n << BigInt(bitKey);
        const grantingRole = ordered.find(role => (bits(role.permissions) & bit) === bit);
        if (grantingRole) {
            grants.push({ text: `${name} (${grantingRole.name})`, position: grantingRole.position });
        }
    }
    grants.sort((a, b) => b.position - a.position);
    return grants.map(g => g.text).join(", ") || "None";
}

async function showPermissions(event: Equicord.UiClickEvent, scope: "guild" | "channel" | "user") {
    const channel = event.channelId
        ? stores.channel(event.channelId) ?? await RestAPI.get(`/channels/${event.channelId}`).then(res => res.body).catch(() => undefined)
        : undefined;
    const guildId = event.guildId || channel?.guild_id;
    if (!guildId) {
        ui.modals.alert("Permissions Viewer", "Select a server, server channel, or server member.");
        return;
    }

    const cachedGuild = stores.guild(guildId);
    const guild = cachedGuild?.roles?.length
        ? cachedGuild
        : await RestAPI.get(`/guilds/${guildId}`).then(res => res.body).catch(() => cachedGuild);
    const roles = sortRolesDescending(Array.isArray(guild?.roles) ? guild.roles : []);
    const isThread = channel?.type === 10 || channel?.type === 11 || channel?.type === 12;
    const permissionChannel = isThread && channel?.parent_id
        ? stores.channel(channel.parent_id)
            ?? await RestAPI.get(`/channels/${channel.parent_id}`).then(res => res.body).catch(() => undefined)
        : channel;
    const overwrites: Overwrite[] = Array.isArray(permissionChannel?.permission_overwrites)
        ? sortPermissionOverwrites(permissionChannel.permission_overwrites, roles)
        : [];

    if (scope === "channel") {
        const lines = overwrites.map(item => {
            let label: string;
            if (item.type === 0) {
                label = roles.find(role => role.id === item.id)?.name ?? "Unknown Role";
            } else {
                const cachedMember = guild?.members?.find((m: any) => m?.user?.id === item.id || m?.user_id === item.id);
                label = stores.user(item.id)?.username
                    ?? cachedMember?.nick
                    ?? cachedMember?.user?.username
                    ?? "Unknown User";
            }
            return `${label} (${item.id})\nAllowed: ${describe(item.allow)}\nDenied: ${describe(item.deny)}`;
        });
        ui.modals.alert(`Permissions — ${channel?.name || event.channelId || guildId}`, lines.join("\n\n") || "No channel permission overwrites.");
        return;
    }

    if (scope === "user") {
        const userId = event.userId;
        if (!userId) return;
        const cachedMember = guild?.members?.find((member: any) => member?.user?.id === userId || member?.user_id === userId);
        const member = cachedMember ?? await RestAPI.get(`/guilds/${guildId}/members/${userId}`).then(res => res.body).catch(() => undefined);
        const isOwner = guild?.owner_id === userId;
        if (!member && !isOwner) {
            ui.modals.alert("Permissions Viewer", "Could not load this server member.");
            return;
        }
        const assigned = new Set<string>(member?.roles ?? []);
        const memberRoles = roles.filter(role => role.id === guildId || assigned.has(role.id));
        const effective = isOwner ? ALL_PERMISSIONS : effectivePermissions(guildId, userId, memberRoles, overwrites);
        const user = stores.user(userId) ?? member?.user;
        const title = member?.nick || user?.global_name || user?.username || userId;
        const sortLabel = settings.store.permissionsSortOrder === PermissionsSortOrder.LowestRole ? "Lowest Role" : "Highest Role";
        const grantedSummary = `Granted by (${sortLabel}): ${describeGrantedPermissions(memberRoles, isOwner)}`;
        const sourceRoles = sortUserRoles(memberRoles).map(role => `${role.name}: ${describe(role.permissions)}`);
        if (isOwner) sourceRoles.unshift(`@owner: ${describe(ALL_PERMISSIONS)}`);
        const heading = permissionChannel?.name ? `Effective permissions in #${permissionChannel.name}` : "Server permissions";
        const summary = `${heading}: ${describe(effective)}`;
        ui.modals.alert(`Permissions — ${title}`, [summary, grantedSummary, ...sourceRoles].join("\n\n"));
        return;
    }

    const lines = roles.map(role => `${role.name}: ${describe(role.permissions)}`);
    ui.modals.alert(`Permissions — ${guild?.name || guildId}`, lines.join("\n\n") || "No roles found.");
}

definePlugin({
    name: "PermissionsViewer",
    description: "View the permissions a user or channel has, and the roles of a server",
    tags: ["Servers", "Roles", "Utility"],
    authors: [
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "V", id: "343383572805058560" },
    ],
    settings,

    start() {
        for (const [nav, id, scope] of [
            ["guild-context", "vc-view-guild-perms", "guild"],
            ["guild-header-popout", "vc-view-guild-header-perms", "guild"],
            ["channel-context", "vc-view-channel-perms", "channel"],
            ["user-context", "vc-view-user-perms", "user"],
        ] as const) {
            cleanups.push(ui.contextMenus.add(nav, {
                icon: "icons/Shield.svg",
                id,
                label: "View Permissions",
                onClick: event => void showPermissions(event, scope),
            }));
        }
        cleanups.push(ui.profileSections.add("vc-profile-view-perms", {
            icon: "icons/Shield.svg",
            label: "View Permissions",
            tooltip: "View Permissions",
            onClick: event => void showPermissions(event, "user"),
        }));
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "perms",
            description: "Inspect decoded Discord role permissions for a server or role bitfield",
            usage: "/perms [guildId] [roleName|roleId|bitfield]",
            execute(ctx) {
                const first = ctx.args[0] || "";
                const second = ctx.args.slice(1).join(" ").trim();

                // Direct bitfield decode if single numeric argument and not a cached guild
                if (first && !second && !stores.guild(first) && /^\d+$/.test(first)) {
                    const decoded = decodePermissions(BigInt(first));
                    messages.sendBotMessage(
                        ctx.channelId,
                        decoded.length ? `Permissions (${first}): ${decoded.join(", ")}` : `Permissions (${first}): none`,
                    );
                    return { cancel: true };
                }

                const guildId = first || stores.channel(ctx.channelId)?.guild_id || "";
                const guild = guildId ? stores.guild(guildId) : undefined;
                if (!guild) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /perms <guildId|bitfield> [roleId]");
                    return { cancel: true };
                }

                const roles = sortRolesDescending(Array.isArray(guild.roles) ? guild.roles : []);

                if (second) {
                    const role = roles.find(r => String(r?.id) === second || String(r?.name).toLowerCase() === second.toLowerCase());
                    if (!role) {
                        messages.sendBotMessage(ctx.channelId, `Role "${second}" not found in server ${guildId}.`);
                        return { cancel: true };
                    }
                    const decoded = decodePermissions(bits(role.permissions));
                    messages.sendBotMessage(
                        ctx.channelId,
                        `Role ${role.name} (${role.id}): ${decoded.length ? decoded.join(", ") : "none"}`,
                    );
                    return { cancel: true };
                }

                const summary = roles
                    .slice(0, 10)
                    .map(r => `${r.name}: ${describe(r.permissions)}`)
                    .join("\n");
                messages.sendBotMessage(ctx.channelId, summary || `No roles cached for server ${guildId}.`);
                return { cancel: true };
            },
        },
    ],
});
