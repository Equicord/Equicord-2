const { definePlugin, ui, stores, RestAPI, messages, native } = equicord;

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "AddAttachments",
    description: "Allows you to add new attachments while editing messages",
    tags: ["Chat", "Utility"],
    authors: [{ name: "Lumap", id: "585278686291427338" }],

    start() {
        removeMenu = ui.contextMenus.add("message", {
            icon: "icons/Attachment.svg",
            id: "vc-add-attachments",
            label: "Append Attachment Link",
            onClick(event) {
                const { channelId, messageId } = event;
                if (!channelId || !messageId) {
                    native.showToast?.("Select a message to attach a file to.", "warning");
                    return;
                }
                const msg = stores.message(channelId, messageId);
                const meId = stores.me()?.id;
                if (!msg || !meId || String(msg.author?.id) !== String(meId)) {
                    native.showToast?.("You can only edit attachments on your own messages.", "warning");
                    return;
                }
                const clip = (native.readClipboard?.() ?? "").trim();
                if (!/^https?:\/\/\S+$/i.test(clip)) {
                    const existingCount = Array.isArray(msg?.attachments) ? msg.attachments.length : 0;
                    ui.modals.alert(
                        "Add Attachment While Editing",
                        `This message currently has ${existingCount} attachment(s).\nCopy an attachment URL (https://...) to your clipboard, then click "Add Attachment While Editing" to append it to this message.`,
                    );
                    return;
                }
                const currentContent = typeof msg?.content === "string" ? msg.content : "";
                const nextContent = currentContent ? `${currentContent}\n${clip}` : clip;
                ui.modals.confirm({
                    title: "Add Attachment While Editing",
                    body: `Append attachment URL to message ${messageId}?\n\n${clip}`,
                    confirmText: "Append URL",
                    onConfirm() {
                        void RestAPI.patch({
                            url: `/channels/${channelId}/messages/${messageId}`,
                            body: { content: nextContent },
                        })
                            .then(() => {
                                messages.updateMessage(channelId, messageId, { content: nextContent });
                                native.showToast?.("Appended attachment URL to message.", "success");
                            })
                            .catch(() => {
                                native.showToast?.("Failed to edit message with attachment URL.", "danger");
                            });
                    },
                });
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },
});
