const { definePlugin, ui, stores, native, RestAPI } = equicord;

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "FullSearchContext",
    description: "Makes the message context menu in message search results have all options you'd expect",
    tags: ["Utility"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Syncxv", id: "549244932213309442" },
    ],

    start() {
        removeMenu = ui.contextMenus.add("message", {
            icon: "icons/MagnifyingGlass.svg",
            id: "vc-full-search-context",
            label: "Full Search Actions",
            async onClick(event) {
                if (!event.channelId || !event.messageId) {
                    native.showToast?.("FullSearchContext: right-click a message to inspect its full context", "info");
                    return;
                }
                const ch = stores.channel(event.channelId);
                const guildId = event.guildId || ch?.guild_id || "@me";
                const msg = stores.message(event.channelId, event.messageId) ?? await RestAPI.get<Record<string, any>[]>({
                    url: `/channels/${event.channelId}/messages`,
                    query: { around: event.messageId, limit: 1 },
                }).then(response => response.body?.find(message => message.id === event.messageId)).catch(() => undefined);
                const jumpUrl = `https://discord.com/channels/${guildId}/${event.channelId}/${event.messageId}`;
                native.copyToClipboard?.(jumpUrl);

                const author = msg?.author?.global_name || msg?.author?.username || msg?.author?.id || event.userId || "Unknown";
                const channelLabel = ch?.name ? `#${ch.name}` : event.channelId;
                const attachCount = Array.isArray(msg?.attachments) ? msg.attachments.length : 0;
                const snippet = typeof msg?.content === "string" && msg.content.trim()
                    ? msg.content.slice(0, 300)
                    : "(no text content)";
                const body = [
                    `Author: ${author}`,
                    `Channel: ${channelLabel} (${event.channelId})`,
                    `Message ID: ${event.messageId}`,
                    `Attachments: ${attachCount}`,
                    `Jump URL (copied): ${jumpUrl}`,
                    "",
                    snippet,
                ].join("\n");

                if (typeof msg?.content === "string" && msg.content.length > 0) {
                    ui.modals.confirm({
                        title: "Full Search Context",
                        body,
                        confirmText: "Copy Message Content",
                        onConfirm() {
                            native.copyToClipboard?.(msg.content);
                            native.showToast?.("FullSearchContext: copied message content", "success");
                        },
                    });
                } else {
                    ui.modals.alert("Full Search Context", body);
                }
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },
});
