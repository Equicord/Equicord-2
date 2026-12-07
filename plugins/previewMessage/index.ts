const { definePlugin, ui, native } = equicord;

let removeBtn: (() => void) | undefined;

function preview(text?: string) {
    if (text?.trim()) ui.modals.alert("Message Preview", text);
    else ui.modals.alert("Message Preview", "Copy the draft text to your clipboard to preview it.");
}

definePlugin({
    name: "PreviewMessage",
    description: "Lets you preview your message before sending it.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "Syncxv", id: "549244932213309442" }],

    start() {
        removeBtn = ui.chatButtons.add("preview-message", {
            icon: "icons/Eye.svg",
            tooltip: "Preview Clipboard Text",
            onClick: () => preview(native.readClipboard?.()),
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = undefined;
    },

    commands: [{
        name: "preview",
        description: "Preview text locally without sending it",
        usage: "/preview <message>",
        execute(ctx) {
            preview(ctx.rawArgs);
            return { cancel: true };
        },
    }],
});
