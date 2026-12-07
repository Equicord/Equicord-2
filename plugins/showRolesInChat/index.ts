import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, storage, native } = equicord;

const HIDDEN_ROLES_KEY = "hidden-role-ids";

const settings = definePluginSettings({
    showBots: {
        type: OptionType.BOOLEAN,
        description: "Whether to show the highest role on bots.",
        default: false,
    },
    useRoleColor: {
        type: OptionType.BOOLEAN,
        description: "Use the role's color for the icon.",
        default: true,
    },
});

function getHiddenRoleIds(): string[] {
    const saved = storage.get<string[]>(HIDDEN_ROLES_KEY, []);
    return Array.isArray(saved) ? saved.map(String) : [];
}

function getGuildMemberRoles(userId: string, guildId?: string): { guild?: Record<string, any>; roles: any[]; } {
    const guild = guildId ? stores.guild(guildId) : undefined;
    if (!guild) return { roles: [] };
    const members: any[] = Array.isArray(guild.members) ? guild.members : [];
    const member = members.find(m => String(m?.user?.id ?? m?.user_id ?? "") === userId);
    const roleIds = new Set<string>(Array.isArray(member?.roles) ? member.roles.map(String) : []);
    const roles = (Array.isArray(guild.roles) ? guild.roles : [])
        .filter((r: any) => roleIds.has(String(r?.id)))
        .sort((a: any, b: any) => Number(b?.position ?? 0) - Number(a?.position ?? 0));
    return { guild, roles };
}

const cleanups: (() => void)[] = [];

definePlugin({
    name: "ShowRolesInChat",
    description: "Shows a user's highest role next to their name in chat messages. Hide/show specific roles in their context menu (right-click).",
    tags: ["Appearance", "Chat", "Roles", "Servers"],
    authors: [{ name: "luca.beyer", id: "405090676771127317" }],
    settings,

    start() {
        cleanups.push(
            ui.messageDecorations.add("show-roles-in-chat", {
                icon: "icons/ShieldUser.svg",
                label: "Highest Role",
                useRoleColor: settings.store.useRoleColor,
                async onClick(event) {
                    const msg = await getContextMessage(event);
                    const userId = msg?.author?.id || event.userId;
                    const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined);
                    if (!userId || !guildId) {
                        native.showToast?.("ShowRolesInChat: no server context for this message.", "info");
                        return;
                    }
                    const { guild, roles } = getGuildMemberRoles(userId, String(guildId));
                    const user = stores.user(userId);
                    if ((user?.bot || msg?.author?.bot) && !settings.store.showBots) return;
                    const displayName = user?.global_name || user?.username || msg?.author?.username || userId;
                    if (!roles.length) {
                        native.showToast?.(`No cached roles for ${displayName} in ${guild?.name || guildId}.`, "info");
                        return;
                    }
                    const hidden = new Set(getHiddenRoleIds());
                    const visible = roles.filter(r => !hidden.has(String(r.id)));
                    const highest = visible[0];
                    const lines = roles.map(r => {
                        const hex = settings.store.useRoleColor && r.color ? ` (#${Number(r.color).toString(16).padStart(6, "0")})` : "";
                        const tag = hidden.has(String(r.id)) ? " [hidden]" : "";
                        return `• ${r.name}${hex}${tag}`;
                    });
                    ui.modals.alert(
                        `Roles — ${displayName}`,
                        `Highest visible: ${highest?.name ?? "None"}\n\n${lines.join("\n")}`,
                    );
                },
            }),
            ui.contextMenus.add("dev-context", {
                icon: "icons/ShieldUser.svg",
                id: "vc-toggle-role-chat",
                label: "Hide Role in Chat",
                onClick(event) {
                    const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined);
                    const guild = guildId ? stores.guild(String(guildId)) : undefined;
                    let roleId = event.target && /^\d{17,20}$/.test(event.target) ? event.target : "";
                    let roleName = "";
                    if (roleId && guild && Array.isArray(guild.roles)) {
                        const found = guild.roles.find((r: any) => String(r?.id) === roleId);
                        if (found) roleName = String(found.name || roleId);
                        else roleId = "";
                    }
                    if (!roleId && event.userId && guildId) {
                        const { roles } = getGuildMemberRoles(event.userId, String(guildId));
                        if (roles.length) {
                            roleId = String(roles[0].id);
                            roleName = String(roles[0].name || roleId);
                        }
                    }
                    const hidden = getHiddenRoleIds();
                    if (!roleId) {
                        if (hidden.length) {
                            ui.modals.confirm({
                                title: "Hidden Roles in Chat",
                                body: `${hidden.length} role(s) are currently hidden:\n${hidden.join(", ")}`,
                                confirmText: "Unhide All Roles",
                                onConfirm() {
                                    storage.set(HIDDEN_ROLES_KEY, []);
                                    native.showToast?.("ShowRolesInChat: unhid all roles.", "success");
                                },
                            });
                        } else {
                            native.showToast?.("ShowRolesInChat: right-click a role or member in a server to hide/show it.", "info");
                        }
                        return;
                    }
                    const idx = hidden.indexOf(roleId);
                    if (idx >= 0) {
                        hidden.splice(idx, 1);
                        storage.set(HIDDEN_ROLES_KEY, hidden);
                        native.showToast?.(`ShowRolesInChat: showing role "${roleName || roleId}" in chat.`, "success");
                    } else {
                        hidden.push(roleId);
                        storage.set(HIDDEN_ROLES_KEY, hidden);
                        native.showToast?.(`ShowRolesInChat: hid role "${roleName || roleId}" in chat.`, "info");
                    }
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "chatroles",
            description: "Show a user's highest role in the current server",
            usage: "/chatroles [userId] [guildId]",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                const guildId = ctx.args[1] || stores.channel(ctx.channelId)?.guild_id;
                const guild = guildId ? stores.guild(guildId) : undefined;
                if (!userId || !guild) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /chatroles <userId> [guildId]");
                    return { cancel: true };
                }
                const members: any[] = Array.isArray(guild.members) ? guild.members : [];
                const member = members.find(m => String(m?.user?.id ?? m?.user_id ?? "") === userId);
                const roleIds = new Set<string>(Array.isArray(member?.roles) ? member.roles.map(String) : []);
                const matched = (Array.isArray(guild.roles) ? guild.roles : [])
                    .filter((r: any) => roleIds.has(String(r?.id)))
                    .sort((a: any, b: any) => Number(b?.position ?? 0) - Number(a?.position ?? 0));
                if (!matched.length) {
                    messages.sendBotMessage(ctx.channelId, `No roles cached for user ${userId} in ${guild.name || guildId}.`);
                } else {
                    messages.sendBotMessage(ctx.channelId, `Highest role for ${userId}: ${matched[0].name} (${matched.length} role(s) total).`);
                }
                return { cancel: true };
            },
        },
    ],
});
