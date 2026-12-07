const { OptionType, definePlugin, definePluginSettings, ui, stores, native } = equicord;

const settings = definePluginSettings({
    bothStyles: {
        type: OptionType.BOOLEAN,
        description: "Show both role dot and coloured names",
        restartNeeded: true,
        default: false,
    },
    copyRoleColorInProfilePopout: {
        type: OptionType.BOOLEAN,
        description: "Allow click on role dot in profile popout to copy role color",
        restartNeeded: true,
        default: false,
    },
});

let removeDeco: (() => void) | null = null;

definePlugin({
    name: "BetterRoleDot",
    description: "Copy role colour on RoleDot (accessibility setting) click. Also allows using both RoleDot and coloured names simultaneously",
    tags: ["Roles", "Appearance"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "AutumnVN", id: "393694671383166998" },
    ],
    settings,

    start() {
        removeDeco = ui.messageDecorations.add("better-role-dot", {
            label: "Role Dot",
            bothStyles: settings.store.bothStyles,
            onClick(event) {
                const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined) || "";
                const msg = event.channelId && event.messageId ? stores.message(event.channelId, event.messageId) : undefined;
                const userId = event.userId || (msg?.author?.id ? String(msg.author.id) : "") || "";
                const guild = guildId ? stores.guild(String(guildId)) : undefined;

                if (guild && userId) {
                    const members: any[] = Array.isArray(guild.members) ? guild.members : [];
                    const member = members.find(m => String(m?.user?.id ?? m?.user_id ?? "") === userId);
                    const memberRoleIds = new Set<string>(Array.isArray(member?.roles) ? member.roles.map(String) : []);
                    const coloredRole = (Array.isArray(guild.roles) ? guild.roles : [])
                        .filter(r => r?.id && memberRoleIds.has(String(r.id)) && Number(r?.color ?? 0) > 0)
                        .sort((a, b) => Number(b?.position ?? 0) - Number(a?.position ?? 0))[0];

                    if (coloredRole) {
                        const hex = `#${(Number(coloredRole.color) & 0xffffff).toString(16).padStart(6, "0")}`;
                        native.copyToClipboard?.(hex);
                        native.showToast?.(`Copied role color ${hex} (${coloredRole.name}).`, "success");
                        return;
                    }
                    native.showToast?.("No colored role found for this member.", "info");
                    return;
                }

                settings.store.bothStyles = !settings.store.bothStyles;
                native.showToast?.(
                    `BetterRoleDot: both styles ${settings.store.bothStyles ? "enabled" : "disabled"}.`,
                    "info",
                );
            },
        });
    },

    stop() {
        removeDeco?.();
        removeDeco = null;
    },
});
