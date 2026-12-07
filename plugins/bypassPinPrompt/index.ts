const { definePlugin, native, RestAPI, stores, ui } = equicord;

let removeMenu: (() => void) | undefined;

async function togglePinDirect(channelId: string, messageId: string): Promise<void> {
    const cached = stores.message(channelId, messageId);
    const pinned = Boolean(cached?.pinned);

    try {
        if (pinned) {
            await RestAPI.del({ url: `/channels/${channelId}/pins/${messageId}` });
            native.showToast?.("Message unpinned.", "success");
        } else {
            await RestAPI.put({ url: `/channels/${channelId}/pins/${messageId}` });
            native.showToast?.("Message pinned.", "success");
        }
    } catch (err) {
        const reason = err instanceof Error ? err.message : String(err);
        native.showToast?.(`Failed to ${pinned ? "unpin" : "pin"} message: ${reason}`, "danger");
    }
}

definePlugin({
    name: "BypassPinPrompt",
    description: "Bypass the pin prompt when using the pin functions",
    tags: ["Shortcuts"],
    authors: [{ name: "thororen", id: "848339671629299742" }],

    start() {
        removeMenu = ui.contextMenus.add("message", {
            id: "bypass-pin-prompt-toggle",
            label: "Pin / Unpin (No Prompt)",
            icon: "icons/Pin.svg",
            onClick(event) {
                if (!event.channelId || !event.messageId) {
                    native.showToast?.("Select a message to pin or unpin.", "warning");
                    return;
                }
                void togglePinDirect(event.channelId, event.messageId);
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = undefined;
    },
});
