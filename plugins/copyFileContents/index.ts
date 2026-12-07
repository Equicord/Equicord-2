const { definePlugin, ui, stores, messages, native } = equicord;

let removePopover: (() => void) | null = null;

definePlugin({
    name: "CopyFileContents",
    description: "Adds a button to text file attachments to copy their contents",
    tags: ["Utility"],
    authors: [
        { name: "Obsidian", id: "683171006717755446" },
        { name: "Nuckyz", id: "235834946571337729" },
    ],

    start() {
        removePopover = ui.messagePopover.add("copy-file-contents", {
            label: "Copy File",
            onClick(event) {
                const channelId = event.channelId || "";
                const msg = (channelId && event.messageId && stores.message(channelId, event.messageId))
                    || (channelId && stores.messages(channelId, 30).reverse().find(m => Array.isArray(m?.attachments) && m.attachments.length > 0))
                    || undefined;
                const att = Array.isArray(msg?.attachments)
                    ? msg.attachments.find((a: any) =>
                        String(a?.content_type ?? "").startsWith("text/") ||
                        /\.(txt|md|json|js|ts|rs|py|log|csv|xml|ya?ml|toml|css|html)$/i.test(String(a?.filename ?? "")))
                    : undefined;
                if (!att?.url) {
                    native.showToast?.("CopyFileContents: no text attachment on message", "info");
                    return;
                }
                void fetch(String(att.url))
                    .then(r => r.text())
                    .then(text => {
                        native.copyToClipboard?.(text);
                        native.showToast?.(`Copied ${text.length} chars from ${att.filename || "file"}`, "success");
                    })
                    .catch(() => native.showToast?.("CopyFileContents: fetch failed", "danger"));
            },
        });
    },

    stop() {
        removePopover?.();
        removePopover = null;
    },

    commands: [
        {
            name: "copyfile",
            description: "Fetch a text file attachment from a message and copy its contents to clipboard",
            usage: "/copyfile [messageId]",
            execute(ctx) {
                const msgId = ctx.args[0];
                const msg = msgId
                    ? stores.message(ctx.channelId, msgId)
                    : stores.messages(ctx.channelId, 30).reverse().find(m => Array.isArray(m?.attachments) && m.attachments.length > 0);
                const att = Array.isArray(msg?.attachments)
                    ? msg.attachments.find((a: any) =>
                        String(a?.content_type ?? "").startsWith("text/") ||
                        /\.(txt|md|json|js|ts|rs|py|log|csv|xml|ya?ml|toml|css|html)$/i.test(String(a?.filename ?? "")))
                    : undefined;
                if (!att?.url) {
                    messages.sendBotMessage(ctx.channelId, "CopyFileContents: no text attachment found.");
                    return { cancel: true };
                }
                void fetch(String(att.url))
                    .then(r => r.text())
                    .then(text => {
                        native.copyToClipboard?.(text);
                        messages.sendBotMessage(ctx.channelId, `Copied ${text.length} chars from ${att.filename || "attachment"}.`);
                    })
                    .catch(() => {
                        messages.sendBotMessage(ctx.channelId, "CopyFileContents: failed to fetch attachment.");
                    });
                return { cancel: true };
            },
        },
    ],
});
