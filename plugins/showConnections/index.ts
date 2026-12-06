const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, RestAPI } = equicord;

const Spacing = {
    COMPACT: 0,
    COZY: 1,
    ROOMY: 2,
} as const;

const settings = definePluginSettings({
    iconSize: {
        type: OptionType.NUMBER,
        description: "Icon size (px)",
        default: 32,
    },
    iconSpacing: {
        type: OptionType.SELECT,
        description: "Icon margin",
        default: Spacing.COZY,
        options: [
            { label: "Compact", value: Spacing.COMPACT },
            { label: "Cozy", value: Spacing.COZY, default: true },
            { label: "Roomy", value: Spacing.ROOMY },
        ],
    },
    showGithubOrgs: {
        type: OptionType.BOOLEAN,
        description: "Show GitHub organizations the user is a member of",
        default: true,
    },
    showOnModal: {
        type: OptionType.BOOLEAN,
        description: "Show connected accounts in the full-size profile modal",
        default: true,
    },
});

let removeSection: (() => void) | null = null;

definePlugin({
    name: "ShowConnections",
    description: "Show connected accounts in user popouts and the DM sidebar",
    tags: ["Friends", "Appearance"],
    authors: [{ name: "TheKodeToad", id: "706152404072267788" }],
    settings,

    start() {
        removeSection = ui.profileSections.add("show-connections", {
            label: "Connected Accounts",
            iconSize: settings.store.iconSize,
            showOnModal: settings.store.showOnModal,
        });
    },

    stop() {
        removeSection?.();
        removeSection = null;
    },

    commands: [
        {
            name: "connections",
            description: "Fetch and display a user's public Discord connected accounts",
            usage: "/connections [userId]",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /connections <userId>");
                    return { cancel: true };
                }
                void RestAPI.get<any>(`/users/${userId}/profile`)
                    .then(res => {
                        const list: any[] = Array.isArray(res.body?.connected_accounts) ? res.body.connected_accounts : [];
                        const lines = list.map(a => `• ${a.type}: ${a.name}`);
                        messages.sendBotMessage(
                            ctx.channelId,
                            lines.length ? `Connections for ${userId}:\n${lines.join("\n")}` : `No public connections for ${userId}.`,
                        );
                    })
                    .catch(() => {
                        messages.sendBotMessage(ctx.channelId, `ShowConnections: could not fetch profile for ${userId}.`);
                    });
                return { cancel: true };
            },
        },
    ],
});
