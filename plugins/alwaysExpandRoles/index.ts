const { OptionType, definePlugin, definePluginSettings, ui, stores, native, RestAPI } = equicord;

const settings = definePluginSettings({
    hideArrow: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Hide Arrow",
        restartNeeded: true,
    },
});

let removeSlot: (() => void) | null = null;

definePlugin({
    name: "AlwaysExpandRoles",
    description: "Always expands the role list in profile popouts",
    tags: ["Appearance", "Roles"],
    authors: [{ name: "Chloe", id: "1084592643784331324" }],
    settings,

    start() {
        removeSlot = ui.profileSections.add("always-expand-roles", {
            icon: "icons/ChevronSmallDown.svg",
            label: "Always Expand Roles",
            hideArrow: settings.store.hideArrow,
            async onClick(event) {
                const userId = event.userId || stores.me()?.id || "";
                const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined) || "";
                const guild = guildId ? stores.guild(String(guildId)) : undefined;
                const user = userId ? stores.user(userId) : undefined;
                const displayName = user?.global_name || user?.username || userId || "User";

                const roleLines: string[] = [];
                if (guild && userId) {
                    const members: any[] = Array.isArray(guild.members) ? guild.members : [];
                    let member = members.find(m => String(m?.user?.id ?? m?.user_id ?? "") === String(userId));
                    if (!member) {
                        try {
                            const { body } = await RestAPI.get<Record<string, any>>(`/guilds/${guild.id}/members/${userId}`);
                            member = body;
                        } catch {
                            // Role details may be unavailable when offline.
                        }
                    }
                    const memberRoleIds = new Set<string>(Array.isArray(member?.roles) ? member.roles.map(String) : []);
                    const roles: any[] = (Array.isArray(guild.roles) ? guild.roles : [])
                        .filter(r => r?.id && memberRoleIds.has(String(r.id)))
                        .sort((a, b) => Number(b?.position ?? 0) - Number(a?.position ?? 0));
                    for (const role of roles) {
                        const hex = Number(role.color ?? 0) > 0
                            ? ` (#${(Number(role.color) & 0xffffff).toString(16).padStart(6, "0")})`
                            : "";
                        roleLines.push(`• ${role.name}${hex}`);
                    }
                }

                const header = guild ? `Expanded Roles for ${displayName} in ${guild.name || guild.id}:` : `No server context for ${displayName}.`;
                const body = [
                    header,
                    roleLines.length ? roleLines.join("\n") : "(No cached roles found)",
                    `\nHide Collapse Arrow: ${settings.store.hideArrow ? "On" : "Off"}`,
                ].join("\n");

                ui.modals.confirm({
                    title: "Always Expand Roles",
                    body,
                    confirmText: settings.store.hideArrow ? "Show Collapse Arrow" : "Hide Collapse Arrow",
                    onConfirm() {
                        settings.store.hideArrow = !settings.store.hideArrow;
                        ui.profileSections.update("always-expand-roles", { hideArrow: settings.store.hideArrow });
                        native.showToast?.(
                            `AlwaysExpandRoles: hideArrow ${settings.store.hideArrow ? "enabled" : "disabled"}.`,
                            "info",
                        );
                    },
                });
            },
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },
});
