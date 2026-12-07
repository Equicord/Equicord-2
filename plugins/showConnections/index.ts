const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, RestAPI, native } = equicord;

const Spacing = {
    COMPACT: 0,
    COZY: 1,
    ROOMY: 2,
} as const;

let removeSection: (() => void) | null = null;

function getEffectiveIconSize(): number {
    return Math.max(1, Number(settings.store.iconSize) || 32);
}

function syncSection(): void {
    if (!removeSection) return;
    ui.profileSections.update("show-connections", {
        iconSize: getEffectiveIconSize(),
        iconSpacing: settings.store.iconSpacing,
        showGithubOrgs: settings.store.showGithubOrgs,
        showOnModal: settings.store.showOnModal,
    });
}

function getPlatformUrl(account: Record<string, any>): string | null {
    const type = String(account?.type ?? "").toLowerCase();
    const id = encodeURIComponent(String(account?.id ?? ""));
    const name = encodeURIComponent(String(account?.name ?? ""));
    switch (type) {
        case "github": return name ? `https://github.com/${name}` : null;
        case "twitter":
        case "x": return name ? `https://x.com/${name}` : null;
        case "twitch": return name ? `https://www.twitch.tv/${name}` : null;
        case "youtube": return id ? `https://www.youtube.com/channel/${id}` : null;
        case "steam": return id ? `https://steamcommunity.com/profiles/${id}` : null;
        case "reddit": return name ? `https://www.reddit.com/u/${name}` : null;
        case "spotify": return id ? `https://open.spotify.com/user/${id}` : null;
        case "tiktok": return name ? `https://www.tiktok.com/@${name}` : null;
        case "bluesky": return name ? `https://bsky.app/profile/${name}` : null;
        case "xbox": return name ? `https://www.xbox.com/en-US/play/user/${name}` : null;
        case "domain": return account?.name ? `https://${String(account.name)}` : null;
        default: return null;
    }
}

async function fetchGithubOrgs(username: string): Promise<string[]> {
    try {
        const response = await fetch(`https://api.github.com/users/${encodeURIComponent(username)}/orgs`);
        if (!response.ok) return [];
        const orgs = await response.json<{ login?: string; }[]>();
        return Array.isArray(orgs) ? orgs.map(org => String(org?.login ?? "")).filter(Boolean) : [];
    } catch {
        return [];
    }
}

async function formatConnections(list: any[]): Promise<string[]> {
    const lines: string[] = [];
    for (const account of list) {
        const url = getPlatformUrl(account);
        const verified = account?.verified ? " ✓" : "";
        lines.push(`${account.type} · ${account.name}${verified}${url ? ` (${url})` : ""}`);
        if (settings.store.showGithubOrgs && account?.type === "github" && account?.name) {
            const orgs = await fetchGithubOrgs(String(account.name));
            if (orgs.length) {
                lines.push(`  GitHub orgs: ${orgs.join(", ")}`);
            }
        }
    }
    return lines;
}

const settings = definePluginSettings({
    iconSize: {
        type: OptionType.NUMBER,
        description: "Icon size (px)",
        default: 32,
        onChange(val: number) {
            if (val < 1) settings.store.iconSize = 1;
            syncSection();
        },
    },
    iconSpacing: {
        type: OptionType.SELECT,
        description: "Icon margin",
        default: Spacing.COZY,
        onChange: syncSection,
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
        onChange: syncSection,
    },
    showOnModal: {
        type: OptionType.BOOLEAN,
        description: "Show connected accounts in the full-size profile modal",
        default: true,
        onChange: syncSection,
    },
});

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
            tooltip: "Show connected accounts",
            iconSize: getEffectiveIconSize(),
            iconSpacing: settings.store.iconSpacing,
            showGithubOrgs: settings.store.showGithubOrgs,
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
                        const lines = await formatConnections(list);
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
                    .then(async res => {
                        const list: any[] = Array.isArray(res.body?.connected_accounts) ? res.body.connected_accounts : [];
                        const lines = await formatConnections(list);
                        messages.sendBotMessage(
                            ctx.channelId,
                            lines.length ? `Connections for ${userId}:\n${lines.map(l => `• ${l}`).join("\n")}` : `No public connections for ${userId}.`,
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
