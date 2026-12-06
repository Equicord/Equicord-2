const { OptionType, definePlugin, definePluginSettings, ui, native } = equicord;

const settings = definePluginSettings({
    replaceMessageContents: {
        type: OptionType.BOOLEAN,
        description: "Replace timestamps in message contents",
        default: true,
    },
});

let removeBtn: (() => void) | null = null;

function parseTime(time: string) {
    const cleanTime = time.slice(1, -1).replace(/(\d)(AM|PM)$/i, "$1 $2");

    const date = new Date(`${new Date().toDateString()} ${cleanTime}`);
    if (Number.isNaN(date.getTime())) return time;

    // tomorrow can be 23 or 25 hours away across dst changes
    if (Date.now() > date.getTime()) date.setDate(date.getDate() + 1);

    return `<t:${Math.round(date.getTime() / 1000)}:t>`;
}

definePlugin({
    name: "SendTimestamps",
    description: "Send timestamps easily via chat bar button or `HH:MM` text shortcuts.",
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "\\\\GGTyler\\\\", id: "143117463788191746" },
        { name: "Grzesiek11", id: "368475654662127616" },
    ],
    tags: ["Chat", "Commands"],
    settings,
    start() {
        removeBtn = ui.chatButtons.add("send-timestamp", {
            label: "Timestamp",
            tooltip: "Copy current Discord timestamp tag (<t:...:F>)",
            onClick() {
                const unix = Math.floor(Date.now() / 1000);
                const tag = `<t:${unix}:F>`;
                native.copyToClipboard?.(tag);
                native.showToast?.(`Copied timestamp ${tag}`, "success");
            },
        });
    },
    stop() {
        removeBtn?.();
        removeBtn = null;
    },
    onBeforeMessageSend(_, msg) {
        if (settings.store.replaceMessageContents) {
            msg.content = msg.content.replace(/`\d{1,2}:\d{2} ?(?:AM|PM)?`/gi, parseTime);
        }
    },
});
