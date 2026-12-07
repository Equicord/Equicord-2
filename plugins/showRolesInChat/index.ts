import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, storage, native } = equicord;

const HIDDEN_ROLES_KEY = "hidden-role-ids";

let running = false;
const cleanups: (() => void)[] = [];

function syncDecoration(override?: { showBots?: boolean; useRoleColor?: boolean; }): void {
    if (!running) return;
    ui.messageDecorations.update("show-roles-in-chat", {
        useRoleColor: override?.useRoleColor ?? settings.store.useRoleColor,
        showBots: override?.showBots ?? settings.store.showBots,
    });
}

const settings = definePluginSettings({
    showBots: {
        type: OptionType.BOOLEAN,
        description: "Whether to show the highest role on bots.",
        default: false,
        onChange(value: boolean) {
            syncDecoration({ showBots: value });
        },
    },
    useRoleColor: {
        type: OptionType.BOOLEAN,
        description: "Use the role's color for the icon.",
        default: true,
        onChange(value: boolean) {
            syncDecoration({ useRoleColor: value });
        },
    },
    excludedRoles: {
        type: OptionType.CUSTOM,
        default: [] as string[],
        hidden: true,
    },
});

function getHiddenRoleIds(): string[] {
    const fromSetting = Array.isArray(settings.store.excludedRoles) ? settings.store.excludedRoles.map(String) : [];
    const fromLegacy = storage.get<string[]>(HIDDEN_ROLES_KEY, []);
    const legacyList = Array.isArray(fromLegacy) ? fromLegacy.map(String) : [];
    if (legacyList.length && !fromSetting.length) {
        settings.store.excludedRoles = legacyList;
        storage.delete(HIDDEN_ROLES_KEY);
        return legacyList;
    }
    return fromSetting;
}

function setHiddenRoleIds(ids: string[]): void {
    settings.store.excludedRoles = [...new Set(ids.map(String))];
}

function toggleRole(roleId: string): boolean {
    const hidden = getHiddenRoleIds();
    const isHidden = hidden.includes(roleId);
    if (isHidden) {
        setHiddenRoleIds(hidden.filter(id => id !== roleId));
        return false;
    }
    setHiddenRoleIds([...hidden, roleId]);
    return true;
}

function compareRoles(a: any, b: any): number {
    const posDiff = Number(b?.position ?? 0) - Number(a?.position ?? 0);
    if (posDiff !== 0) return posDiff;
    try {
        const aId = BigInt(a?.id ?? 0);
        const bId = BigInt(b?.id ?? 0);
        return aId < bId ? -1 : aId > bId ? 1 : 0;
    } catch {
        return 0;
    }
}

function getGuildMemberRoles(
    userId: string,
    guildId?: string,
    fallbackMember?: Record<string, any>,
): { guild?: Record<string, any>; roles: any[]; } {
    const guild = guildId ? stores.guild(guildId) : undefined;
    if (!guild) return { roles: [] };
    const members: any[] = Array.isArray(guild.members) ? guild.members : [];
    const member = members.find(m => String(m?.user?.id ?? m?.user_id ?? "") === userId) ?? fallbackMember;
    const roleIds = new Set<string>(Array.isArray(member?.roles) ? member.roles.map(String) : []);
    const roles = (Array.isArray(guild.roles) ? guild.roles : [])
        .filter((r: any) => roleIds.has(String(r?.id)) && String(r?.id) !== String(guildId))
        .sort(compareRoles);
    return { guild, roles };
}

function handleToggleRoleMenuClick(event: Equicord.UiClickEvent): void {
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
                    setHiddenRoleIds([]);
                    native.showToast?.("ShowRolesInChat: unhid all roles.", "success");
                },
            });
        } else {
            native.showToast?.("ShowRolesInChat: right-click a role or member in a server to hide/show it.", "info");
        }
        return;
    }
    const nowHidden = toggleRole(roleId);
    if (nowHidden) {
        native.showToast?.(`ShowRolesInChat: hid role "${roleName || roleId}" in chat.`, "info");
    } else {
        native.showToast?.(`ShowRolesInChat: showing role "${roleName || roleId}" in chat.`, "success");
    }
}

definePlugin({
    name: "ShowRolesInChat",
    description: "Shows a user's highest role next to their name in chat messages. Hide/show specific roles in their context menu (right-click).",
    tags: ["Appearance", "Chat", "Roles", "Servers"],
    authors: [{ name: "luca.beyer", id: "405090676771127317" }],
    settings,

    start() {
        running = true;
        cleanups.push(
            ui.messageDecorations.add("show-roles-in-chat", {
                icon: "icons/ShieldUser.svg",
                label: "Highest Role",
                tooltip: "Show user's highest role",
                useRoleColor: settings.store.useRoleColor,
                showBots: settings.store.showBots,
                async onClick(event) {
                    const msg = await getContextMessage(event);
                    if (!running) return;
                    const userId = msg?.author?.id || event.userId;
                    const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined);
                    if (!userId || !guildId) {
                        native.showToast?.("ShowRolesInChat: no server context for this message.", "info");
                        return;
                    }
                    const { guild, roles } = getGuildMemberRoles(userId, String(guildId), msg?.member);
                    const user = stores.user(userId);
                    if ((user?.bot || msg?.author?.bot) && !settings.store.showBots) return;
                    const displayName = user?.global_name || user?.username || msg?.author?.username || userId;
                    if (!roles.length) {
                        native.showToast?.(`No cached roles for ${displayName} in ${guild?.name || guildId}.`, "info");
                        return;
                    }
                    const hidden = new Set(getHiddenRoleIds());
                    const visible = roles.filter(r => !hidden.has(String(r.id)));
                    const hiddenForUser = roles.filter(r => hidden.has(String(r.id)));
                    const highest = visible[0];
                    const lines = roles.map(r => {
                        const hex = settings.store.useRoleColor && r.color ? ` (#${Number(r.color).toString(16).padStart(6, "0")})` : "";
                        const tag = hidden.has(String(r.id)) ? " [hidden]" : "";
                        return `• ${r.name}${hex}${tag}`;
                    });
                    if (highest) {
                        ui.modals.confirm({
                            title: `Roles — ${displayName}`,
                            body: `Highest visible: ${highest.name}\n\n${lines.join("\n")}`,
                            confirmText: `Hide "${highest.name}" in Chat`,
                            onConfirm() {
                                toggleRole(String(highest.id));
                                native.showToast?.(`ShowRolesInChat: hid role "${highest.name}" in chat.`, "info");
                            },
                        });
                    } else if (hiddenForUser.length) {
                        ui.modals.confirm({
                            title: `Roles — ${displayName}`,
                            body: `Highest visible: None\n\n${lines.join("\n")}`,
                            confirmText: "Unhide User's Roles",
                            onConfirm() {
                                const toUnhide = new Set(hiddenForUser.map(r => String(r.id)));
                                setHiddenRoleIds(getHiddenRoleIds().filter(id => !toUnhide.has(id)));
                                native.showToast?.(`ShowRolesInChat: unhid ${hiddenForUser.length} role(s) for ${displayName}.`, "success");
                            },
                        });
                    } else {
                        ui.modals.alert(
                            `Roles — ${displayName}`,
                            `Highest visible: None\n\n${lines.join("\n")}`,
                        );
                    }
                },
            }),
            ui.contextMenus.add("dev-context", {
                icon: "icons/EyeSlash.svg",
                id: "vc-toggle-role-chat",
                label: "Hide Role in Chat",
                onClick: handleToggleRoleMenuClick,
            }),
            ui.contextMenus.add("guild-settings-role-context", {
                icon: "icons/EyeSlash.svg",
                id: "vc-toggle-role-chat-settings",
                label: "Hide Role in Chat",
                onClick: handleToggleRoleMenuClick,
            }),
        );
    },

    stop() {
        running = false;
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "chatroles",
            description: "Show a user's highest role in the current server, or hide/show a role ID",
            usage: "/chatroles [userId | hide <roleId> | show <roleId> | clear] [guildId]",
            execute(ctx) {
                const sub = ctx.args[0]?.toLowerCase() ?? "";
                if (sub === "hide" || sub === "show") {
                    const roleId = ctx.args[1]?.replace(/\D/g, "") ?? "";
                    if (!roleId) {
                        messages.sendBotMessage(ctx.channelId, `Usage: /chatroles ${sub} <roleId>`);
                        return { cancel: true };
                    }
                    const hidden = getHiddenRoleIds();
                    if (sub === "hide") setHiddenRoleIds([...hidden, roleId]);
                    else setHiddenRoleIds(hidden.filter(id => id !== roleId));
                    messages.sendBotMessage(ctx.channelId, `${sub === "hide" ? "Hid" : "Unhid"} role ${roleId} in chat.`);
                    return { cancel: true };
                }
                if (sub === "clear") {
                    setHiddenRoleIds([]);
                    messages.sendBotMessage(ctx.channelId, "Unhid all roles in chat.");
                    return { cancel: true };
                }

                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                const guildId = ctx.args[1] || stores.channel(ctx.channelId)?.guild_id;
                const { guild, roles } = getGuildMemberRoles(userId, guildId ? String(guildId) : undefined);
                if (!userId || !guild) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /chatroles <userId> [guildId]");
                    return { cancel: true };
                }
                const user = stores.user(userId);
                if (user?.bot && !settings.store.showBots) {
                    messages.sendBotMessage(ctx.channelId, `Bot roles are hidden (enable showBots in settings).`);
                    return { cancel: true };
                }
                const hidden = new Set(getHiddenRoleIds());
                const visible = roles.filter(r => !hidden.has(String(r.id)));
                if (!visible.length) {
                    messages.sendBotMessage(ctx.channelId, `No visible roles cached for user ${userId} in ${guild.name || guildId}.`);
                } else {
                    const hiddenCount = roles.length - visible.length;
                    const suffix = hiddenCount > 0 ? `, ${hiddenCount} hidden` : "";
                    messages.sendBotMessage(ctx.channelId, `Highest role for ${userId}: ${visible[0].name} (${roles.length} role(s) total${suffix}).`);
                }
                return { cancel: true };
            },
        },
    ],
});
