const { OptionType, definePlugin, definePluginSettings, ui } = equicord;

const settings = definePluginSettings({
    hideToggle: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Hide the Table/Raw toggle and always show rendered tables.",
    },
});

function formatAlignedTable(raw: string): string {
    const rows = raw
        .split(";")
        .map(r => r.split("|").map(c => c.trim()))
        .filter(r => r.some(Boolean));
    if (rows.length === 0) return "";
    const cols = Math.max(...rows.map(r => r.length));
    const widths = Array.from({ length: cols }, (_, ci) =>
        Math.max(3, ...rows.map(r => (r[ci] ?? "").length)));
    const fmtRow = (r: string[]) =>
        `| ${widths.map((w, i) => (r[i] ?? "").padEnd(w, " ")).join(" | ")} |`;
    const sep = `|-${widths.map(w => "-".repeat(w)).join("-|-")}-|`;
    const out = [fmtRow(rows[0]), sep, ...rows.slice(1).map(fmtRow)];
    return "```\n" + out.join("\n") + "\n```";
}

let removeSlot: (() => void) | null = null;

definePlugin({
    name: "MarkdownTables",
    description: "Render GitHub-style markdown tables in Discord messages.",
    tags: ["Chat", "Appearance"],
    authors: [{ name: "kiniyaku", id: "658209494609821699" }],
    settings,

    start() {
        removeSlot = ui.messageAccessories.add("markdown-tables", {
            label: "Markdown Tables",
            hideToggle: settings.store.hideToggle,
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },

    commands: [
        {
            name: "table",
            description: "Format a semicolon-separated pipe table into an aligned monospace block",
            usage: "/table ColA|ColB; val1|val2",
            execute(ctx) {
                const formatted = formatAlignedTable(ctx.rawArgs.trim());
                if (!formatted) return { cancel: true };
                return { content: formatted };
            },
        },
    ],
});
