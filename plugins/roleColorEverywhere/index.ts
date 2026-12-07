const { OptionType, definePlugin, definePluginSettings, ui, stores, native } = equicord;

const settings = definePluginSettings({
    chatMentions: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in chat mentions (including in the message box)",
        restartNeeded: true,
    },
    memberList: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in member list role headers",
        restartNeeded: true,
    },
    voiceUsers: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in the voice chat user list",
        restartNeeded: true,
    },
    reactorsList: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in the reactors list",
        restartNeeded: true,
    },
    pollResults: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in the poll results",
        restartNeeded: true,
    },
    colorChatMessages: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Color chat messages based on the author's role color",
        restartNeeded: true,
    },
    messageSaturation: {
        type: OptionType.SLIDER,
        description: "Intensity of message coloring.",
        markers: [0, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100],
        default: 30,
    },
});

const cleanups: (() => void)[] = [];

function toHexColor(color: number): string {
    return `#${(color >>> 0).toString(16).padStart(6, "0").slice(-6)}`;
}

function getTopColoredRole(guildId: string | undefined, userId: string | undefined): { name: string; hex: string; } | null {
    if (!guildId || !userId) return null;
    const guild = stores.guild(guildId);
    if (!guild) return null;
    const members: any[] = Array.isArray(guild.members) ? guild.members : [];
    const member = members.find(m => String(m?.user?.id ?? m?.user_id ?? "") === userId);
    const roleIds = new Set<string>(Array.isArray(member?.roles) ? member.roles.map(String) : []);
    const roles: any[] = Array.isArray(guild.roles) ? guild.roles : [];
    const colored = roles
        .filter(r => roleIds.has(String(r?.id)) && Number(r?.color) > 0)
        .sort((a, b) => Number(b?.position ?? 0) - Number(a?.position ?? 0));
    if (!colored.length) return null;
    return { name: String(colored[0].name || colored[0].id), hex: toHexColor(Number(colored[0].color)) };
}

definePlugin({
    name: "RoleColorEverywhere",
    description: "Adds the top role color anywhere possible",
    tags: ["Roles", "Appearance"],
    authors: [
        { name: "King Fish", id: "499400512559382538" },
        { name: "lewisakura", id: "96269247411400704" },
        { name: "AutumnVN", id: "393694671383166998" },
        { name: "Kyuuhachi", id: "236588665420251137" },
        { name: "jamesbt365", id: "158567567487795200" },
    ],
    settings,

    start() {
        cleanups.push(
            ui.messageDecorations.add("role-color-everywhere", {
                label: "Role Colors",
                chatMentions: settings.store.chatMentions,
                colorChatMessages: settings.store.colorChatMessages,
                onClick(event) {
                    const msg = event.channelId && event.messageId
                        ? stores.message(event.channelId, event.messageId)
                        : undefined;
                    const userId = event.userId || (msg?.author?.id ? String(msg.author.id) : undefined);
                    const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined);
                    const topRole = getTopColoredRole(guildId, userId);
                    if (topRole) {
                        native.copyToClipboard?.(topRole.hex);
                        native.showToast?.(`Top role "${topRole.name}": ${topRole.hex} (copied)`, "success");
                        return;
                    }
                    settings.store.colorChatMessages = !settings.store.colorChatMessages;
                    native.showToast?.(
                        `RoleColorEverywhere: message coloring ${settings.store.colorChatMessages ? "enabled" : "disabled"}.`,
                        "info",
                    );
                },
            }),
            ui.memberList.add("role-color-everywhere", {
                label: "Role Color Headers",
                memberList: settings.store.memberList,
                onClick(event) {
                    const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined);
                    if (event.userId && guildId) {
                        const topRole = getTopColoredRole(guildId, event.userId);
                        if (topRole) {
                            native.copyToClipboard?.(topRole.hex);
                            native.showToast?.(`Member role "${topRole.name}": ${topRole.hex} (copied)`, "success");
                            return;
                        }
                    }
                    const guild = guildId ? stores.guild(guildId) : undefined;
                    if (guild && Array.isArray(guild.roles)) {
                        const colored = guild.roles
                            .filter((r: any) => Number(r?.color) > 0)
                            .sort((a: any, b: any) => Number(b?.position ?? 0) - Number(a?.position ?? 0))
                            .slice(0, 20)
                            .map((r: any) => `• ${r.name}: ${toHexColor(Number(r.color))}`);
                        if (colored.length) {
                            ui.modals.alert(`Role Colors — ${guild.name || guildId}`, colored.join("\n"));
                            return;
                        }
                    }
                    settings.store.memberList = !settings.store.memberList;
                    native.showToast?.(
                        `RoleColorEverywhere: member list role colors ${settings.store.memberList ? "enabled" : "disabled"}.`,
                        "info",
                    );
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },
});
