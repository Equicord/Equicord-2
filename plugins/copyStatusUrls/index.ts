const { definePlugin, ui, stores, messages, native, RestAPI } = equicord;

const URL_RE = /https?:\/\/[^\s<>()]+/g;
let removeMenu: (() => void) | null = null;

async function extractStatusUrls(userId: string): Promise<string[]> {
    const presence = stores.presence(userId);
    const activities: Record<string, any>[] = Array.isArray(presence?.activities) ? presence.activities : [];
    const urls = new Set<string>();
    const buttonUrls = new Set<string>();
    for (const activity of activities) {
        let metadata = activity.metadata;
        if (!metadata?.button_urls && activity.buttons?.length && activity.session_id && activity.application_id) {
            const session = encodeURIComponent(activity.session_id);
            const application = encodeURIComponent(activity.application_id);
            const response = await RestAPI.get({
                url: `/users/${userId}/sessions/${session}/activities/${application}/metadata`,
            }).catch(() => undefined);
            metadata = response?.body;
        }
        if (Array.isArray(metadata?.button_urls)) {
            for (const url of metadata.button_urls) {
                if (typeof url === "string" && url) buttonUrls.add(url);
            }
        }
        if (typeof activity.url === "string" && /^https?:\/\//i.test(activity.url)) urls.add(activity.url);
        if (Number(activity.type) === 4 && typeof activity.state === "string") {
            for (const url of activity.state.match(URL_RE) ?? []) urls.add(url);
        }
    }
    return [...buttonUrls, ...Array.from(urls).filter(url => !buttonUrls.has(url))];
}

definePlugin({
    name: "CopyStatusUrls",
    description: "Copy the users status url when you right-click it",
    tags: ["Activity", "Utility"],
    authors: [{ name: "sadan", id: "521819891141967883" }],

    start() {
        removeMenu = ui.contextMenus.add("user-context", {
            icon: "icons/Link.svg",
            id: "vc-copy-status-url",
            label: "Copy Status URL",
            async onClick(event) {
                const userId = event.userId;
                const urls = userId ? await extractStatusUrls(userId) : [];
                if (!urls.length) {
                    native.showToast?.("CopyStatusUrls: no URLs in user status", "info");
                    return;
                }
                const url = urls[0];
                if (native.copyToClipboard?.(url)) native.showToast?.("Copied URL", "success");
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },

    commands: [
        {
            name: "statusurls",
            description: "Extract and copy URLs from a user's custom status or activities",
            usage: "/statusurls [userId]",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /statusurls <userId>");
                    return { cancel: true };
                }
                void extractStatusUrls(userId).then(urls => {
                    if (!urls.length) {
                        messages.sendBotMessage(ctx.channelId, `No URLs found in status for ${userId}.`);
                        return;
                    }
                    if (native.copyToClipboard?.(urls.join("\n"))) {
                        messages.sendBotMessage(ctx.channelId, `Copied ${urls.length} status URL(s): ${urls.join(", ")}`);
                    }
                }).catch(() => messages.sendBotMessage(ctx.channelId, "Could not load the user’s activity URLs."));
                return { cancel: true };
            },
        },
    ],
});
