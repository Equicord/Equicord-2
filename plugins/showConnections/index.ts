const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, RestAPI, native } = equicord;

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
            icon: "icons/Link.svg",
            label: "Connected Accounts",
            iconSize: settings.store.iconSize,
            showOnModal: settings.store.showOnModal,
            onClick(event) {
                const msg = event.channelId && event.messageId
                    ? stores.message(event.channelId, event.messageId)
                    : undefined;
                const userId = event.userId || msg?.author?.id || stores.me()?.id || "";
                if (!userId) {
                    native.showToast?.("ShowConnections: no user selected.", "warning");
                    return;
                }
                const user = stores.user(userId);
                const displayName = user?.global_name || user?.username || userId;
                void RestAPI.get<any>({
                    url: `/users/${userId}/profile`,
                    query: event.guildId ? { guild_id: event.guildId } : undefined,
                })
                    .then(async res => {
                        const list: any[] = Array.isArray(res.body?.connected_accounts) ? res.body.connected_accounts : [];
                        if (!list.length) {
                            native.showToast?.(`No public connections for ${displayName}.`, "info");
                            return;
                        }
                        const lines = list.map(a => `${a.type} · ${a.name}${a.verified ? " ✓" : ""}`);
                        const github = list.find(account => account.type === "github");
                        if (settings.store.showGithubOrgs && github?.name) {
                            try {
                                const response = await fetch(`https://api.github.com/users/${encodeURIComponent(github.name)}/orgs`);
                                if (response.ok) {
                                    const orgs = await response.json<{ login: string }[]>();
                                    if (orgs.length) lines.push(`GitHub organizations · ${orgs.map(org => org.login).join(", ")}`);
                                }
                            } catch {
                                // Discord connections remain available when GitHub is offline.
                            }
                        }
                        ui.profileSections.update("show-connections", { showGithubOrgs: settings.store.showGithubOrgs });
                        ui.modals.confirm({
                            title: `Connected Accounts — ${displayName}`,
                            body: lines.join("\n"),
                            confirmText: "Copy List",
                            onConfirm() {
                                native.copyToClipboard?.(lines.join("\n"));
                                native.showToast?.(`Copied ${list.length} connection(s) for ${displayName}.`, "success");
                            },
                        });
                    })
                    .catch(() => {
                        native.showToast?.(`ShowConnections: could not fetch profile for ${displayName}.`, "danger");
                    });
            },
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
