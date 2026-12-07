import { iconPaths } from "./icons";

const { OptionType, definePlugin, definePluginSettings, messages, native } = equicord;

const pageSize = 12;
let query = "";
let page = 0;

function search(term: string): readonly string[] {
    const needle = term.trim().toLowerCase();
    if (!needle) return iconPaths;
    return iconPaths.filter(path => path.toLowerCase().includes(needle));
}

const settings = definePluginSettings({
    browser: {
        type: OptionType.COMPONENT,
        description: "Search Phoenix icons and copy their asset paths.",
        render(): Equicord.UiNode {
            const matches = search(query);
            const maxPage = Math.max(0, Math.ceil(matches.length / pageSize) - 1);
            if (page > maxPage) page = maxPage;
            const first = page * pageSize;

            const previews = matches.slice(first, first + pageSize).map((path): Equicord.UiNode => ({
                type: "row",
                gap: 8,
                justify: "between",
                children: [
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            { type: "icon", icon: path, size: 20, color: "default" },
                            { type: "text", text: path.slice(6, -4), size: 13 },
                        ],
                    },
                    {
                        type: "button",
                        id: path,
                        label: "Copy path",
                        icon: "icons/Copy.svg",
                        variant: "secondary",
                        size: "small",
                        action: `copy:${path}`,
                    },
                ],
            }));

            return {
                type: "stack",
                gap: 8,
                children: [
                    { type: "input", id: "icon-search", value: query, placeholder: "Search icons...", action: "search" },
                    ...(previews.length
                        ? [{ type: "card" as const, gap: 6, padding: 10, bordered: true, children: previews }]
                        : [{ type: "text" as const, text: "No matching icons.", color: "muted" as const }]),
                    {
                        type: "row",
                        gap: 8,
                        justify: "between",
                        children: [
                            { type: "button", id: "icon-prev", label: "Previous", icon: "icons/ChevronSmallLeft.svg", variant: "secondary", size: "small", action: "prev", disabled: page === 0 },
                            { type: "text", text: matches.length ? `${first + 1}–${Math.min(first + pageSize, matches.length)} of ${matches.length}` : "0 of 0", color: "muted", size: 12 },
                            { type: "button", id: "icon-next", label: "Next", icon: "icons/ChevronSmallRight.svg", variant: "secondary", size: "small", action: "next", disabled: first + pageSize >= matches.length },
                        ],
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            switch (action) {
                case "search":
                    query = value ?? "";
                    page = 0;
                    break;
                case "prev":
                    page = Math.max(0, page - 1);
                    break;
                case "next":
                    if ((page + 1) * pageSize < search(query).length) page += 1;
                    break;
                default: {
                    const path = action.slice(5);
                    if (action.startsWith("copy:") && iconPaths.includes(path) && native.copyToClipboard?.(path)) {
                        native.showToast?.(`Copied ${path}`, "success");
                    }
                }
            }
        },
    },
});

definePlugin({
    name: "IconViewer",
    description: "Adds a new tab to settings to preview all icons.",
    tags: ["Developers"],
    authors: [{ name: "i am me", id: "984392761929256980" }],
    settings,

    stop() {
        query = "";
        page = 0;
    },

    commands: [{
        name: "icons",
        description: "Find Phoenix icon asset paths",
        usage: "/icons [search]",
        execute(ctx) {
            query = ctx.rawArgs.trim();
            page = 0;
            const matches = search(query);
            const first = matches.slice(0, 8).join("\n");
            const prompt = matches.length > 8 ? "\nOpen IconViewer's plugin settings to browse and preview the full results." : "";
            messages.sendBotMessage(ctx.channelId, first ? `${matches.length} matching icons\n${first}${prompt}` : "No matching Phoenix icons.");
            return { cancel: true };
        },
    }],
});
