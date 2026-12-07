import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, native } = equicord;

const settings = definePluginSettings({
    hideToggle: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Hide the Table/Raw toggle and always show rendered tables.",
    },
});

function splitRow(line: string): string[] {
    const stripped = line.trim().replace(/^\|/, "").replace(/(?<!\\)\|$/, "");
    return stripped.split(/(?<!\\)\|/).map(cell => cell.trim().replace(/\\\|/g, "|"));
}

function formatAlignedTable(rows: string[][], alignment: string[] = []): string {
    if (rows.length === 0) return "";
    const cols = Math.max(...rows.map(row => row.length));
    const widths = Array.from({ length: cols }, (_, index) =>
        Math.max(3, ...rows.map(row => (row[index] ?? "").length)));
    const formatRow = (row: string[]) => {
        const cells = widths.map((width, index) => {
            const cell = row[index] ?? "";
            const align = alignment[index] ?? "";
            if (align.startsWith(":") && align.endsWith(":")) {
                const left = Math.floor((width - cell.length) / 2);
                return cell.padStart(cell.length + left).padEnd(width);
            }
            return align.endsWith(":") ? cell.padStart(width) : cell.padEnd(width);
        });
        return `| ${cells.join(" | ")} |`;
    };
    const separator = `|-${widths.map(width => "-".repeat(width)).join("-|-")}-|`;
    return [formatRow(rows[0]), separator, ...rows.slice(1).map(formatRow)].join("\n");
}

function extractMarkdownTable(content: string): string {
    const lines = content.split(/\r?\n/);
    const tables: string[] = [];
    let insideCode = false;
    for (let index = 0; index < lines.length - 1; index++) {
        if (/^\s*(?:```|~~~)/.test(lines[index])) {
            insideCode = !insideCode;
            continue;
        }
        if (insideCode || !lines[index].includes("|")) continue;
        const header = splitRow(lines[index]);
        const alignment = splitRow(lines[index + 1]);
        if (header.length !== alignment.length || !alignment.every(cell => /^:?-{3,}:?$/.test(cell))) continue;

        const rows = [header];
        index++;
        while (lines[index + 1]?.includes("|")) {
            rows.push(splitRow(lines[++index]));
        }
        tables.push(formatAlignedTable(rows, alignment));
    }
    return tables.join("\n\n");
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
            icon: "icons/GridSquare.svg",
            label: "Markdown Tables",
            hideToggle: settings.store.hideToggle,
            async onClick(event) {
                const msg = await getContextMessage(event);
                const original = String(msg?.content ?? "");
                const formatted = extractMarkdownTable(original);
                if (!formatted) {
                    native.showToast?.("This message has no Markdown table.", "info");
                    return;
                }
                if (settings.store.hideToggle) {
                    ui.modals.alert("Markdown Table", formatted);
                    return;
                }
                ui.modals.confirm({
                    title: "Markdown Table",
                    body: formatted,
                    confirmText: "View Raw",
                    onConfirm: () => { ui.modals.alert("Raw Markdown", original); },
                });
            },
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
                const rows = ctx.rawArgs.split(";").map(splitRow).filter(row => row.some(Boolean));
                const formatted = formatAlignedTable(rows);
                if (!formatted) return { cancel: true };
                return { content: `\`\`\`\n${formatted}\n\`\`\`` };
            },
        },
    ],
});
