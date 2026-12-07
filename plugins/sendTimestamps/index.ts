const { OptionType, definePlugin, definePluginSettings, ui, native } = equicord;

const settings = definePluginSettings({
    replaceMessageContents: {
        type: OptionType.BOOLEAN,
        description: "Replace timestamps in message contents",
        default: true,
    },
});

let removeBtn: (() => void) | null = null;

const formats = ["R", "t", "T", "d", "s", "S", "D", "f", "F"];
let pickerOpen = false;
let pickerTime = "";
let pickerFormat = "f";

function pickerNode(): Equicord.UiNode {
    return {
        type: "row",
        gap: 4,
        children: [
            { type: "button", id: "timestamp-date", label: pickerTime || "Use Clipboard Date", action: "date" },
            { type: "button", id: "timestamp-format", label: `Format: ${pickerFormat}`, action: "format" },
            { type: "button", id: "timestamp-copy", label: "Copy", action: "copy" },
            { type: "button", id: "timestamp-close", label: "Close", action: "close" },
        ],
    };
}

function toDate(time: string) {
    return !time ? new Date() : /^-?\d+$/.test(time) ? new Date(Number(time) * 1000) : new Date(time);
}

function timestampTag(date: Date, format: string) {
    return `<t:${Math.floor(date.getTime() / 1000)}:${format}>`;
}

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
            icon: "icons/Calendar.svg",
            tooltip: "Insert Timestamp",
            onClick({ action }) {
                if (action === "close") pickerOpen = false;
                else if (action === "date") {
                    const text = native.readClipboard?.().trim() ?? "";
                    if (!text || Number.isNaN(toDate(text).getTime())) {
                        native.showToast?.("Copy a valid ISO date/time or Unix timestamp first.", "warning");
                        return;
                    }
                    pickerTime = text;
                } else if (action === "format") {
                    pickerFormat = formats[(formats.indexOf(pickerFormat) + 1) % formats.length];
                }
                else if (action === "copy") {
                    const date = toDate(pickerTime);
                    if (Number.isNaN(date.getTime())) {
                        native.showToast?.("Enter a valid ISO date/time or Unix timestamp.", "warning");
                        return;
                    }
                    if (native.copyToClipboard?.(timestampTag(date, pickerFormat))) native.showToast?.("Copied timestamp.", "success");
                } else if (!action) pickerOpen = true;
                ui.chatButtons.update("send-timestamp", { node: pickerOpen ? pickerNode() : null });
            },
        });
    },
    stop() {
        removeBtn?.();
        removeBtn = null;
        pickerOpen = false;
        pickerTime = "";
        pickerFormat = "f";
    },
    commands: [{
        name: "timestamp",
        description: "Insert a formatted Discord timestamp",
        usage: "/timestamp [R|t|T|d|s|S|D|f|F] [ISO date/time or Unix seconds]",
        execute(ctx) {
            const first = ctx.args[0];
            const format = formats.includes(first) ? first : "f";
            const time = format === first ? ctx.rawArgs.slice(first.length).trim() : ctx.rawArgs;
            const date = toDate(time);
            if (Number.isNaN(date.getTime())) return { reply: "Enter a valid ISO date/time or Unix timestamp." };
            return { content: timestampTag(date, format) };
        },
    }],
    onBeforeMessageSend(_, msg) {
        if (settings.store.replaceMessageContents) {
            msg.content = msg.content.replace(/`\d{1,2}:\d{2} ?(?:AM|PM)?`/gi, parseTime);
        }
    },
});
