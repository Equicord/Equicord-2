const { definePlugin, ui, stores, RestAPI, native } = equicord;

let removeDeco: (() => void) | null = null;

definePlugin({
    name: "PinIcon",
    description: "Adds a pin icon to pinned messages",
    tags: ["Appearance", "Chat"],
    authors: [{ name: "i am me", id: "984392761929256980" }],

    start() {
        removeDeco = ui.messageDecorations.add("pin-icon", {
            label: "Pinned Icon",
            onClick(event) {
                const { channelId, messageId } = event;
                if (!channelId) {
                    native.showToast?.("PinIcon: no channel in context.", "warning");
                    return;
                }
                if (messageId) {
                    const msg = stores.message(channelId, messageId);
                    const isPinned = Boolean(msg?.pinned);
                    const preview = `${msg?.author?.username || "Unknown"}: ${msg?.content || "(no text)"}`;
                    ui.modals.confirm({
                        title: isPinned ? "Pinned Message" : "Pin Message",
                        body: preview,
                        confirmText: isPinned ? "Unpin Message" : "Pin Message",
                        onConfirm() {
                            const req = isPinned
                                ? RestAPI.del(`/channels/${channelId}/pins/${messageId}`)
                                : RestAPI.put(`/channels/${channelId}/pins/${messageId}`);
                            void req
                                .then(() => {
                                    native.showToast?.(isPinned ? "Message unpinned." : "Message pinned.", "success");
                                })
                                .catch(() => {
                                    native.showToast?.(
                                        isPinned ? "Failed to unpin message." : "Failed to pin message.",
                                        "danger",
                                    );
                                });
                        },
                    });
                    return;
                }

                void RestAPI.get<any[]>(`/channels/${channelId}/pins`)
                    .then(res => {
                        const pins = Array.isArray(res.body) ? res.body : [];
                        if (!pins.length) {
                            native.showToast?.("No pinned messages in this channel.", "info");
                            return;
                        }
                        const lines = pins.slice(0, 15).map(
                            p => `• ${p?.author?.username || "Unknown"}: ${String(p?.content || "(no text)").slice(0, 100)}`,
                        );
                        ui.modals.alert(`Pinned Messages (${pins.length})`, lines.join("\n"));
                    })
                    .catch(() => {
                        native.showToast?.("Failed to load pinned messages.", "danger");
                    });
            },
        });
    },

    stop() {
        removeDeco?.();
        removeDeco = null;
    },
});
