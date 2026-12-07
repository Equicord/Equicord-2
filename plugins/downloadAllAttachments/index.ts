import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const settings = definePluginSettings({
    downloadAllFileTypes: {
        type: OptionType.BOOLEAN,
        description: "Also download non-media attachments. Only enable this if you trust what people send you.",
        default: false,
    },
});

function isMediaAttachment(att: Record<string, any>): boolean {
    const ct = typeof att?.content_type === "string" ? att.content_type : "";
    return ct.startsWith("image/") || ct.startsWith("video/") || ct.startsWith("audio/");
}

function collectAttachments(msg: Record<string, any>): string[] {
    const list: any[] = Array.isArray(msg?.attachments) ? msg.attachments : [];
    const urls: string[] = [];
    for (const att of list) {
        if (!att) continue;
        if (!settings.store.downloadAllFileTypes && !isMediaAttachment(att)) continue;
        const url = att.url || att.proxy_url;
        if (typeof url === "string" && url) urls.push(url);
    }
    return urls;
}

let removePopover: (() => void) | null = null;

definePlugin({
    name: "DownloadAllAttachments",
    description: "Adds a popover button to download all attachments in a message at once.",
    tags: ["Utility", "Chat"],
    authors: [
        { name: "dhopcs", id: "206309860038410240" },
        { name: "sprxsheep", id: "130964561900732416" },
    ],
    settings,

    start() {
        removePopover = ui.messagePopover.add("download-all-attachments", {
            icon: "icons/CloudDownload.svg",
            tooltip: "Download All Attachments",
            label: "DL All",
            async onClick(event) {
                const msg = await getContextMessage(event);
                const urls = msg ? collectAttachments(msg) : [];
                if (!urls.length) {
                    native.showToast?.("DownloadAllAttachments: no eligible attachments on message", "info");
                    return;
                }
                ui.modals.confirm({
                    title: "Message attachments",
                    body: urls.join("\n"),
                    confirmText: "Copy Links",
                    onConfirm() {
                        if (native.copyToClipboard?.(urls.join("\n"))) {
                            native.showToast?.(`Copied ${urls.length} attachment link(s)`, "success");
                        }
                    },
                });
            },
        });
    },

    stop() {
        removePopover?.();
        removePopover = null;
    },

    commands: [
        {
            name: "downloadattachments",
            description: "Collect attachment URLs from a message (or latest message with attachments in this channel)",
            usage: "/downloadattachments [messageId]",
            execute(ctx) {
                const msgId = ctx.args[0];
                const msg = msgId
                    ? stores.message(ctx.channelId, msgId)
                    : stores.messages(ctx.channelId, 50).reverse().find(m => Array.isArray(m?.attachments) && m.attachments.length > 0);
                if (!msg) {
                    messages.sendBotMessage(ctx.channelId, "No message with attachments found.");
                    return { cancel: true };
                }
                const urls = collectAttachments(msg);
                if (urls.length === 0) {
                    messages.sendBotMessage(ctx.channelId, "No eligible attachments found (enable downloadAllFileTypes for non-media files).");
                    return { cancel: true };
                }
                native.copyToClipboard?.(urls.join("\n"));
                messages.sendBotMessage(ctx.channelId, `Copied ${urls.length} attachment URL(s) from message ${msg.id}.`);
                return { cancel: true };
            },
        },
    ],
});
