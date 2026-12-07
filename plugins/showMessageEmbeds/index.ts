const { definePlugin, ui, stores, messages, RestAPI, native } = equicord;

const cleanups: (() => void)[] = [];

function normalizeUrl(value: string): string {
    try {
        const url = new URL(value);
        if (url.protocol !== "https:" && url.protocol !== "http:") return "";
        if (url.hostname === "x.com" || url.hostname === "www.x.com") url.hostname = "twitter.com";
        if (url.hostname === "tiktok.com" || url.hostname === "www.tiktok.com") {
            url.searchParams.set("enable_tiktok_webview", "true");
        }
        return url.href;
    } catch {
        return "";
    }
}

function getMessageLinks(message: Record<string, any>): string[] {
    const links = String(message.content ?? "").match(/https?:\/\/[^\s<>]+/g) ?? [];
    return [...new Set(links.map(normalizeUrl).filter(Boolean))];
}

async function loadMessage(channelId: string, messageId: string): Promise<Record<string, any> | undefined> {
    const cached = stores.message(channelId, messageId);
    if (cached) return cached;
    const { body } = await RestAPI.get<Record<string, any>[]>({
        url: `/channels/${channelId}/messages`,
        query: { around: messageId, limit: 1 },
    });
    return body?.find(message => message.id === messageId);
}

async function updateEmbeds(channelId: string, messageId: string, mode: "show" | "remove", selectedUrl?: string): Promise<string> {
    const message = await loadMessage(channelId, messageId);
    if (!message) return "Could not load that message.";
    const embeds: Record<string, any>[] = Array.isArray(message.embeds) ? message.embeds : [];
    const existingUrls = new Set(embeds.map(embed => normalizeUrl(embed.url ?? "")));
    const links = getMessageLinks(message);
    const url = selectedUrl ? normalizeUrl(selectedUrl) : links.find(link => existingUrls.has(link) === (mode === "remove"));
    if (!url) return mode === "show" ? "No link without a preview was found." : "No removable link preview was found.";

    if (mode === "remove") {
        if (!links.includes(url) || !existingUrls.has(url)) return "No removable link preview was found.";
        return messages.updateMessage(channelId, messageId, {
            embeds: embeds.filter(embed => normalizeUrl(embed.url ?? "") !== url),
        }) ? "Removed the local embed." : "The message is unavailable in the local cache.";
    }

    const { body } = await RestAPI.post<{ embeds?: Record<string, any>[]; }>({
        url: "/unfurler/embed-urls",
        body: { urls: [url] },
    });
    const added = body?.embeds?.filter(embed => !existingUrls.has(normalizeUrl(embed.url ?? ""))) ?? [];
    if (!added.length) return "Discord did not return a preview for that link.";
    const latest = stores.message(channelId, messageId);
    const currentEmbeds: Record<string, any>[] = Array.isArray(latest?.embeds) ? latest.embeds : embeds;
    const latestUrls = new Set(currentEmbeds.map(embed => normalizeUrl(embed.url ?? "")));
    const nextEmbeds = [...currentEmbeds, ...added.filter(embed => !latestUrls.has(normalizeUrl(embed.url ?? "")))];
    return messages.updateMessage(channelId, messageId, { embeds: nextEmbeds })
        ? "Added the local embed."
        : "The message is unavailable in the local cache.";
}

function onEmbedAction(mode: "show" | "remove") {
    return async (event: Equicord.UiClickEvent) => {
        if (!event.channelId || !event.messageId) {
            native.showToast?.("Select a message first.", "warning");
            return;
        }
        try {
            native.showToast?.(await updateEmbeds(event.channelId, event.messageId, mode, event.value));
        } catch {
            native.showToast?.("Could not update the local embed.", "danger");
        }
    };
}

definePlugin({
    name: "ShowMessageEmbeds",
    description: "Adds a context menu option to show embeds for links that don't have one",
    tags: ["Appearance", "Chat"],
    authors: [{ name: "Suffocate", id: "772601756776923187" }],

    start() {
        for (const nav of ["message", "attachment-link-context"]) {
            cleanups.push(
                ui.contextMenus.add(nav, {
                    icon: "icons/Eye.svg",
                    id: "vc-sme-show",
                    label: "Show Embed",
                    onClick: onEmbedAction("show"),
                }),
                ui.contextMenus.add(nav, {
                    icon: "icons/EyeSlash.svg",
                    id: "vc-sme-remove",
                    label: "Remove Embed",
                    onClick: onEmbedAction("remove"),
                }),
            );
        }
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "showembeds",
            description: "Fetch and show a link preview locally",
            usage: "/showembeds <messageId>",
            execute(ctx) {
                const messageId = ctx.args[0] ?? "";
                if (!/^\d+$/.test(messageId)) return { reply: "Usage: /showembeds <messageId>" };
                void updateEmbeds(ctx.channelId, messageId, "show")
                    .then(result => messages.sendBotMessage(ctx.channelId, result))
                    .catch(() => messages.sendBotMessage(ctx.channelId, "Could not load a link preview."));
                return { cancel: true };
            },
        },
    ],
});
