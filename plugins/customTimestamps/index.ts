const { OptionType, definePlugin, definePluginSettings, storage, messages } = equicord;

const FORMAT_KEY = "cozyFormat";

function pad2(n: number): string {
    return String(n).padStart(2, "0");
}

function formatDate(d: Date, pattern: string): string {
    return pattern
        .replaceAll("YYYY", String(d.getFullYear()))
        .replaceAll("MM", pad2(d.getMonth() + 1))
        .replaceAll("DD", pad2(d.getDate()))
        .replaceAll("HH", pad2(d.getHours()))
        .replaceAll("mm", pad2(d.getMinutes()))
        .replaceAll("ss", pad2(d.getSeconds()));
}

const settings = definePluginSettings({
    formats: {
        type: OptionType.COMPONENT,
        description: "Customize the timestamp formats",
        render(): Equicord.UiNode {
            const current = storage.get<string>(FORMAT_KEY, "YYYY-MM-DD HH:mm:ss");
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "text", text: `Preview: ${formatDate(new Date(), current)}`, color: "muted" },
                    {
                        type: "input",
                        id: "ct-format",
                        value: current,
                        placeholder: "YYYY-MM-DD HH:mm:ss",
                        action: "set-format",
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-format" && typeof value === "string") {
                storage.set(FORMAT_KEY, value.trim() || "YYYY-MM-DD HH:mm:ss");
            }
        },
    },
});

definePlugin({
    name: "CustomTimestamps",
    description: "Custom timestamps on messages and tooltips",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "rini", id: "0" },
        { name: "nvhhr", id: "165098921071345666" },
        { name: "Suffocate", id: "772601756776923187" },
        { name: "Obsidian", id: "683171006717755446" },
    ],
    settings,

    commands: [
        {
            name: "fmtdate",
            description: "Format the current time (or a unix timestamp in seconds) using your CustomTimestamps pattern",
            usage: "/fmtdate [unixSeconds]",
            execute(ctx) {
                const raw = ctx.args[0];
                const d = raw && /^\d+$/.test(raw) ? new Date(Number(raw) * 1000) : new Date();
                const pat = storage.get<string>(FORMAT_KEY, "YYYY-MM-DD HH:mm:ss");
                messages.sendBotMessage(ctx.channelId, formatDate(d, pat));
                return { cancel: true };
            },
        },
    ],
});
