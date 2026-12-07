const { OptionType, definePlugin, definePluginSettings, dataStore, storage, ui, stores, messages, native } = equicord;

const API_BASE = "https://manti.vendicated.dev/api/reviewdb";
const BLOCKED_KEY = "ReviewDB_blockedUsers";
const TOKEN_KEY = "reviewdbToken";
const WEBSITE = "https://reviewdb.mantikafasi.dev";
const AUTH_CALLBACK = `${API_BASE}/auth`;

interface Review {
    id: number;
    comment: string;
    timestamp: number;
    sender?: { username?: string; discordID?: string; };
}

function authorize() {
    const authorizeUrl = new URL("https://discord.com/oauth2/authorize");
    authorizeUrl.searchParams.set("client_id", "915703782174752809");
    authorizeUrl.searchParams.set("redirect_uri", AUTH_CALLBACK);
    authorizeUrl.searchParams.set("response_type", "code");
    authorizeUrl.searchParams.set("scope", "identify");
    native.openExternal?.(authorizeUrl.href);
}

async function updateAuthorization(value: string) {
    try {
        const callback = new URL(value.trim());
        if (`${callback.origin}${callback.pathname}` !== AUTH_CALLBACK || !callback.searchParams.get("code")) {
            native.showToast?.("Paste the ReviewDB authorization callback URL.", "warning");
            return;
        }
        callback.searchParams.set("clientMod", "vencord");
        const response = await fetch(callback, { headers: { Accept: "application/json" } });
        const { token } = await response.json<{ token?: string; }>();
        if (!response.ok || !token) throw new Error("Authorization failed");
        storage.set(TOKEN_KEY, token);
        native.showToast?.("ReviewDB authorization saved.", "success");
        void checkNewReviews();
    } catch {
        native.showToast?.("Could not finish ReviewDB authorization.", "danger");
    }
}

async function reviewRequest<T>(path: string, method: "POST" | "PUT", body?: Equicord.Json): Promise<T> {
    const token = storage.get<string>(TOKEN_KEY, "");
    if (!token) throw new Error("Authorize ReviewDB in the plugin settings first.");
    const headers = { Accept: "application/json", Authorization: token, "Content-Type": "application/json" };
    const response = await fetch(`${API_BASE}${path}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
    const result = await response.json<T & { message?: string; }>();
    if (!response.ok) throw new Error(result?.message || `ReviewDB returned HTTP ${response.status}.`);
    return result;
}

async function checkNewReviews() {
    if (!settings.store.notifyReviews || !storage.get<string>(TOKEN_KEY, "")) return;
    const profile = await reviewRequest<{ lastReviewID?: number; }>("/users", "POST").catch(() => undefined);
    const lastReviewId = profile?.lastReviewID;
    if (typeof lastReviewId !== "number") return;
    const previous = storage.get<number>("lastReviewId", lastReviewId);
    if (previous < lastReviewId) native.showToast?.("You have new reviews on your profile!");
    storage.set("lastReviewId", lastReviewId);
}

const settings = definePluginSettings({
    authorize: {
        type: OptionType.COMPONENT,
        description: "Authorize with ReviewDB",
        render(): Equicord.UiNode {
            return {
                type: "row",
                gap: 8,
                children: [
                    { type: "button", id: "rdb-auth", label: "Authorize with ReviewDB", variant: "primary", action: "auth" },
                    { type: "button", id: "rdb-auth-finish", label: "Finish From Clipboard", action: "finalize" },
                    { type: "button", id: "rdb-sign-out", label: "Sign Out", action: "sign-out", disabled: !storage.get<string>(TOKEN_KEY, "") },
                ],
            };
        },
        onAction(action: string) {
            if (action === "auth") authorize();
            if (action === "finalize") void updateAuthorization(native.readClipboard?.() ?? "");
            if (action === "sign-out") {
                storage.delete(TOKEN_KEY);
                storage.delete("lastReviewId");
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
                    { type: "button", id: "rdb-support-server", label: "Support Server", action: "support-server" },
                    { type: "button", id: "rdb-blocks", label: "Manage Blocked Users", action: "blocks" },
                ],
            };
        },
        onAction(action: string) {
            if (action === "website") native.openExternal?.(WEBSITE);
            else if (action === "support") native.openExternal?.("https://github.com/sponsors/mantikafasi");
            else if (action === "support-server") native.openExternal?.("https://discord.gg/eWPBSbvznt");
            else if (action === "blocks") native.openExternal?.(WEBSITE);
        },
    },
});

const cleanups: (() => void)[] = [];

async function fetchReviews(userId: string): Promise<Review[]> {
    const url = new URL(`${API_BASE}/users/${encodeURIComponent(userId)}/reviews`);
    if (!settings.store.showWarning) url.searchParams.set("flags", "2");
    const res = await fetch(url);
    if (!res.ok) throw new Error(`ReviewDB returned HTTP ${res.status}.`);
    const data = await res.json<{ reviews?: Review[]; }>();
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
        || (msg?.author?.id ? String(msg.author.id) : "");
    if (!userId) {
        native.showToast?.("ReviewDB: no user selected.", "warning");
        return;
    }
    const user = stores.user(userId) ?? msg?.author;
    const displayName = String(user?.global_name || user?.username || userId);

    openReviews(userId, displayName);
}

function openReviews(targetId: string, displayName: string) {
    void fetchReviews(targetId)
        .then(list => {
            const lines = list.map(review => {
                const name = review.sender?.username || "Anonymous";
                const stamp = settings.store.hideTimestamps || !review.timestamp
                    ? ""
                    : ` (${new Date(review.timestamp * 1000).toLocaleDateString()})`;
                return `${name}${stamp}${review.id ? ` [#${review.id}]` : ""}: ${review.comment}`;
            });
            const instructions = `Post a review with /postreview ${targetId} <comment>. Report a review with /reportreview <reviewId>.`;
            ui.modals.confirm({
                title: `ReviewDB — ${displayName}`,
                body: [lines.join("\n\n") || "No reviews yet.", instructions].join("\n\n"),
                confirmText: "Open ReviewDB",
                onConfirm: () => native.openExternal?.(WEBSITE),
            });
        })
        .catch(() => ui.modals.alert("ReviewDB", `Could not load reviews for ${displayName}.`));
}

function openServerReviews(event: Equicord.UiClickEvent) {
    const guildId = event.guildId || (event.channelId && stores.channel(event.channelId)?.guild_id);
    if (!guildId) return;
    openReviews(guildId, stores.guild(guildId)?.name || guildId);
}

function confirmReview(title: string, body: string, action: () => Promise<{ message?: string; }>) {
    ui.modals.confirm({
        title,
        body,
        confirmText: title,
        async onConfirm() {
            try {
                const result = await action();
                native.showToast?.(result?.message || "ReviewDB request completed.", "success");
            } catch (error) {
                ui.modals.alert("ReviewDB", error instanceof Error ? error.message : "The request failed.");
            }
        },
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
        cleanups.push(ui.profileSections.add("reviewdb-section", {
            icon: "icons/LinkExternalSmall.svg",
            label: "User Reviews",
            onClick: openUserReviews,
        }));
        cleanups.push(ui.contextMenus.add("user-context", {
            icon: "icons/LinkExternalSmall.svg",
            id: "vc-rdb-user-reviews",
            label: "View Reviews",
            onClick: openUserReviews,
        }));
        cleanups.push(ui.contextMenus.add("guild-context", {
            icon: "icons/LinkExternalSmall.svg",
            id: "vc-rdb-server-reviews",
            label: "View Reviews",
            onClick: openServerReviews,
        }));
        void checkNewReviews();
    },

    gateway: {
        CONNECTION_OPEN: checkNewReviews,
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "postreview",
            description: "Post a ReviewDB review for a user or server",
            usage: "/postreview <userId|guildId> <comment>",
            execute(ctx) {
                const target = ctx.args[0] ?? "";
                const targetId = target.replace(/[<@!>]/g, "");
                const comment = ctx.rawArgs.trim().slice(target.length).trim();
                if (!/^\d+$/.test(targetId) || !comment) {
                    return { reply: "Usage: /postreview <userId|guildId> <comment>" };
                }
                confirmReview("Post Review", `Post this review to ${targetId}?\n\n${comment}`, () =>
                    reviewRequest(`/users/${targetId}/reviews`, "PUT", { userid: targetId, comment })
                );
                return { cancel: true };
            },
        },
        {
            name: "reportreview",
            description: "Report a ReviewDB review by its displayed number",
            usage: "/reportreview <reviewId>",
            execute(ctx) {
                const id = Number(ctx.args[0]);
                if (!Number.isSafeInteger(id) || id <= 0) return { reply: "Usage: /reportreview <reviewId>" };
                confirmReview("Report Review", `Report review #${id}?`, () =>
                    reviewRequest("/reports", "PUT", { reviewid: id })
                );
                return { cancel: true };
            },
        },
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
