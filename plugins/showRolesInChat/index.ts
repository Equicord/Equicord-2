const { OptionType, definePlugin, definePluginSettings, ui, stores, messages } = equicord;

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

const cleanups: (() => void)[] = [];

definePlugin({
    name: "ShowRolesInChat",
    description: "Shows a user's highest role next to their name in chat messages. Hide/show specific roles in their context menu (right-click).",
    tags: ["Appearance", "Chat", "Roles", "Servers"],
    authors: [{ name: "luca.beyer", id: "405090676771127317" }],
    settings,

    start() {
        cleanups.push(
            ui.messageDecorations.add("show-roles-in-chat", { label: "Highest Role", useRoleColor: settings.store.useRoleColor }),
            ui.contextMenus.add("dev-context", { id: "vc-toggle-role-chat", label: "Hide Role in Chat" }),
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
