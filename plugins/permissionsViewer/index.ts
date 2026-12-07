const { OptionType, definePlugin, definePluginSettings, ui, stores, messages } = equicord;

const PermissionsSortOrder = {
    HighestRole: 0,
    LowestRole: 1,
} as const;

const PERMISSION_NAMES: [bigint, string][] = [
    [1n << 0n, "CREATE_INSTANT_INVITE"],
    [1n << 1n, "KICK_MEMBERS"],
    [1n << 2n, "BAN_MEMBERS"],
    [1n << 3n, "ADMINISTRATOR"],
    [1n << 4n, "MANAGE_CHANNELS"],
    [1n << 5n, "MANAGE_GUILD"],
    [1n << 6n, "ADD_REACTIONS"],
    [1n << 7n, "VIEW_AUDIT_LOG"],
    [1n << 10n, "VIEW_CHANNEL"],
    [1n << 11n, "SEND_MESSAGES"],
    [1n << 13n, "MANAGE_MESSAGES"],
    [1n << 14n, "EMBED_LINKS"],
    [1n << 15n, "ATTACH_FILES"],
    [1n << 16n, "READ_MESSAGE_HISTORY"],
    [1n << 17n, "MENTION_EVERYONE"],
    [1n << 20n, "CONNECT"],
    [1n << 21n, "SPEAK"],
    [1n << 22n, "MUTE_MEMBERS"],
    [1n << 23n, "DEAFEN_MEMBERS"],
    [1n << 24n, "MOVE_MEMBERS"],
    [1n << 27n, "MANAGE_NICKNAMES"],
    [1n << 28n, "MANAGE_ROLES"],
    [1n << 29n, "MANAGE_WEBHOOKS"],
    [1n << 40n, "MODERATE_MEMBERS"],
];

function decodePermissions(bits: bigint): string[] {
    const names: string[] = [];
    for (const [flag, label] of PERMISSION_NAMES) {
        if ((bits & flag) === flag) names.push(label);
    }
    return names;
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
        const showPerms = (event: { guildId?: string; channelId?: string; userId?: string }) => {
            const guildId = event.guildId
                || (event.channelId && stores.channel(event.channelId)?.guild_id)
                || stores.guilds()[0]?.id
                || "";
            const guild = guildId ? stores.guild(guildId) : undefined;
            if (!guild) {
                ui.modals.alert("Permissions Viewer", "No cached server found for this context.");
                return;
            }
            const roles: any[] = Array.isArray(guild.roles) ? [...guild.roles] : [];
            roles.sort((a, b) => {
                const pa = Number(a?.position ?? 0);
                const pb = Number(b?.position ?? 0);
                return Number(settings.store.permissionsSortOrder) === PermissionsSortOrder.LowestRole ? pa - pb : pb - pa;
            });
            const lines = roles.slice(0, 12).map(r => {
                const decoded = decodePermissions(BigInt(r?.permissions ?? "0"));
                return `${r?.name || r?.id}: ${decoded.slice(0, 6).join(", ") || "none"}${decoded.length > 6 ? ` (+${decoded.length - 6})` : ""}`;
            });
            ui.modals.alert(`Permissions — ${guild.name || guildId}`, lines.join("\n") || "No roles cached.");
        };
        cleanups.push(
            ui.contextMenus.add("guild-context", { id: "vc-view-guild-perms", label: "View Permissions", onClick: showPerms }),
            ui.contextMenus.add("channel-context", { id: "vc-view-channel-perms", label: "View Permissions", onClick: showPerms }),
            ui.contextMenus.add("user-context", { id: "vc-view-user-perms", label: "View Permissions", onClick: showPerms }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "perms",
            description: "Inspect decoded Discord role permissions for a server or role bitfield",
            usage: "/perms [guildId] [roleId|bitfield]",
            execute(ctx) {
                const first = ctx.args[0] || "";
                const second = ctx.args[1] || "";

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

                const roles: any[] = Array.isArray(guild.roles) ? [...guild.roles] : [];
                roles.sort((a, b) => {
                    const pa = Number(a?.position ?? 0);
                    const pb = Number(b?.position ?? 0);
                    return Number(settings.store.permissionsSortOrder) === PermissionsSortOrder.LowestRole
                        ? pa - pb
                        : pb - pa;
                });

                if (second) {
                    const role = roles.find(r => String(r?.id) === second || String(r?.name).toLowerCase() === second.toLowerCase());
                    if (!role) {
                        messages.sendBotMessage(ctx.channelId, `Role "${second}" not found in server ${guildId}.`);
                        return { cancel: true };
                    }
                    const bits = BigInt(role.permissions ?? "0");
                    const decoded = decodePermissions(bits);
                    messages.sendBotMessage(
                        ctx.channelId,
                        `Role ${role.name} (${role.id}): ${decoded.length ? decoded.join(", ") : "none"}`,
                    );
                    return { cancel: true };
                }

                const summary = roles
                    .slice(0, 10)
                    .map(r => `${r.name}: ${decodePermissions(BigInt(r.permissions ?? "0")).join(", ") || "none"}`)
                    .join("\n");
                messages.sendBotMessage(ctx.channelId, summary || `No roles cached for server ${guildId}.`);
                return { cancel: true };
            },
        },
    ],
});
