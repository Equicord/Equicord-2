const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages, native } = equicord;

const API_BASE = "https://manti.vendicated.dev/api/reviewdb";
const BLOCKED_KEY = "ReviewDB_blockedUsers";

const settings = definePluginSettings({
    authorize: {
        type: OptionType.COMPONENT,
        description: "Authorize with ReviewDB",
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "rdb-auth",
                label: "Authorize with ReviewDB",
                variant: "primary",
                action: "auth",
            };
        },
        onAction(action: string) {
            if (action === "auth") {
                native.openExternal?.("https://reviewdb.mantikafasi.dev");
            }
        },
    },
    notifyReviews: {
        type: OptionType.BOOLEAN,
        description: "Notify about new reviews on startup",
        default: true,
    },
    showWarning: {
        type: OptionType.BOOLEAN,
        description: "Display warning to be respectful at the top of the reviews list",
        default: true,
    },
    hideTimestamps: {
        type: OptionType.BOOLEAN,
        description: "Hide timestamps on reviews",
        default: false,
    },
    hideBlockedUsers: {
        type: OptionType.BOOLEAN,
        description: "Hide reviews from blocked users",
        default: true,
    },
    buttons: {
        type: OptionType.COMPONENT,
        description: "ReviewDB quick links",
        render(): Equicord.UiNode {
            return {
                type: "row",
                gap: 8,
                children: [
                    { type: "button", id: "rdb-site", label: "ReviewDB Website", variant: "secondary", action: "website" },
                    { type: "button", id: "rdb-support", label: "Support ReviewDB", variant: "positive", action: "support" },
                ],
            };
        },
        onAction(action: string) {
            if (action === "website") native.openExternal?.("https://reviewdb.mantikafasi.dev");
            else if (action === "support") native.openExternal?.("https://github.com/sponsors/mantikafasi");
        },
    },
});

const cleanups: (() => void)[] = [];

async function fetchReviews(userId: string): Promise<any[]> {
    const res = await fetch(`${API_BASE}/users/${encodeURIComponent(userId)}/reviews`);
    if (!res.ok) return [];
    const data = await res.json<{ reviews?: any[]; }>();
    let list = Array.isArray(data?.reviews) ? data.reviews : [];
    if (settings.store.hideBlockedUsers) {
        const blocked = new Set(stores.blocked().map(r => String(r?.id)));
        const localBlocked = (await dataStore.get<string[]>(BLOCKED_KEY)) ?? [];
        for (const id of localBlocked) blocked.add(String(id));
        list = list.filter(r => !blocked.has(String(r?.sender?.discordID ?? "")));
    }
    return list;
}

function openUserReviews(event: Equicord.UiClickEvent) {
    const msg = event.channelId && event.messageId
        ? stores.message(event.channelId, event.messageId)
        : undefined;
    const userId = event.userId
        || (msg?.author?.id ? String(msg.author.id) : "")
        || String(stores.me()?.id ?? "");
    if (!userId) {
        native.showToast?.("ReviewDB: no user selected.", "warning");
        return;
    }
    const user = stores.user(userId) ?? msg?.author;
    const displayName = String(user?.global_name || user?.username || userId);

    void fetchReviews(userId)
        .then(list => {
            if (!list.length) {
                native.showToast?.(`No ReviewDB reviews found for ${displayName}.`, "info");
                return;
            }
            const lines: string[] = [];
            if (settings.store.showWarning) {
                lines.push("Reminder: Please be respectful when reading or leaving reviews.\n");
            }
            for (const r of list.slice(0, 10)) {
                const who = r?.sender?.username || "Anonymous";
                const ts = !settings.store.hideTimestamps && r?.timestamp
                    ? ` (${new Date(Number(r.timestamp) * 1000).toLocaleDateString()})`
                    : "";
                lines.push(`• ${who}${ts}: ${r?.comment || ""}`);
            }
            ui.modals.confirm({
                title: `ReviewDB — ${displayName} (${list.length})`,
                body: lines.join("\n"),
                confirmText: "Open ReviewDB",
                onConfirm() {
                    native.openExternal?.("https://reviewdb.mantikafasi.dev");
                },
            });
        })
        .catch(() => {
            native.showToast?.(`ReviewDB: could not fetch reviews for ${displayName}.`, "danger");
        });
}

definePlugin({
    name: "ReviewDB",
    description: "Review other users (Adds a new settings to profiles)",
    tags: ["Friends", "Servers"],
    authors: [
        { name: "mantikafasi", id: "287555395151593473" },
        { name: "V", id: "343383572805058560" },
    ],
    settings,

    start() {
        cleanups.push(
            ui.profileSections.add("reviewdb-section", {
                label: "User Reviews",
                showWarning: settings.store.showWarning,
                onClick: openUserReviews,
            }),
            ui.contextMenus.add("user-context", {
                id: "vc-rdb-view",
                label: "View User Reviews",
                onClick: openUserReviews,
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "reviews",
            description: "Fetch ReviewDB reviews for a user",
            usage: "/reviews [userId]",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /reviews <userId>");
                    return { cancel: true };
                }
                void fetchReviews(userId)
                    .then(list => {
                        if (!list.length) {
                            messages.sendBotMessage(ctx.channelId, `No ReviewDB reviews found for ${userId}.`);
                            return;
                        }
                        const lines = list.slice(0, 5).map(r => {
                            const who = r?.sender?.username || "Anonymous";
                            return `• ${who}: ${r?.comment || ""}`;
                        });
                        messages.sendBotMessage(ctx.channelId, lines.join("\n"));
                    })
                    .catch(() => {
                        messages.sendBotMessage(ctx.channelId, `ReviewDB: could not fetch reviews for ${userId}.`);
                    });
                return { cancel: true };
            },
        },
    ],
});
