const { definePlugin, ui, stores, messages, native } = equicord;

const URL_RE = /https?:\/\/[^\s<>()]+/g;
let removeMenu: (() => void) | null = null;

function extractStatusUrls(userId: string): string[] {
    const pres = stores.presence(userId);
    const activities: any[] = Array.isArray(pres?.activities) ? pres.activities : [];
    const urls: string[] = [];
    for (const act of activities) {
        if (typeof act?.url === "string" && act.url) urls.push(act.url);
        for (const field of [act?.state, act?.details, act?.name]) {
            if (typeof field !== "string") continue;
            for (const m of field.match(URL_RE) ?? []) urls.push(m);
        }
    }
    return Array.from(new Set(urls));
}

definePlugin({
    name: "CopyStatusUrls",
    description: "Copy the users status url when you right-click it",
    tags: ["Activity", "Utility"],
    authors: [{ name: "sadan", id: "521819891141967883" }],

    start() {
        removeMenu = ui.contextMenus.add("user-context", {
            id: "vc-copy-status-url",
            label: "Copy Status URL",
            onClick(event) {
                const userId = event.userId || stores.me()?.id || "";
                const urls = userId ? extractStatusUrls(userId) : [];
                if (!urls.length) {
                    native.showToast?.("CopyStatusUrls: no URLs in user status", "info");
                    return;
                }
                native.copyToClipboard?.(urls.join("\n"));
                native.showToast?.(`Copied ${urls.length} status URL(s)`, "success");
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
                const urls = extractStatusUrls(userId);
                if (!urls.length) {
                    messages.sendBotMessage(ctx.channelId, `No URLs found in status for ${userId}.`);
                    return { cancel: true };
                }
                native.copyToClipboard?.(urls.join("\n"));
                messages.sendBotMessage(ctx.channelId, `Copied ${urls.length} status URL(s): ${urls.join(", ")}`);
                return { cancel: true };
            },
        },
    ],
});
