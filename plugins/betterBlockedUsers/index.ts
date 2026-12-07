const { OptionType, definePlugin, definePluginSettings, stores, messages, native } = equicord;

let query = "";
let page = 0;
const pageSize = 10;

function findBlocked(search: string) {
    const needle = search.trim().toLowerCase();
    return stores.blocked().flatMap(rel => {
        const id = String(rel?.id ?? rel?.user_id ?? rel?.user?.id ?? "");
        if (!id) return [];
        const user = stores.user(id) ?? rel.user;
        const username = user?.username ?? "";
        const display = user?.global_name ?? user?.globalName ?? "";
        return `${id} ${username} ${display}`.toLowerCase().includes(needle)
            ? [{ id, name: display && username && display !== username ? `${display} (@${username})` : display || username || id }]
            : [];
    }).sort((a, b) => a.name.localeCompare(b.name));
}

const settings = definePluginSettings({
    blockedUsers: {
        type: OptionType.COMPONENT,
        description: "Search blocked accounts by display name, username, or ID.",
        render(): Equicord.UiNode {
            const all = findBlocked(query);
            page = Math.min(page, Math.max(0, Math.ceil(all.length / pageSize) - 1));
            const first = page * pageSize;
            return {
                type: "stack",
                children: [
                    { type: "input", id: "blocked-users-search", value: query, placeholder: "Search blocked users", action: "search" },
                    ...all.slice(first, first + pageSize).map(({ id, name }): Equicord.UiNode => ({
                        type: "row",
                        justify: "between",
                        children: [
                            { type: "text", text: name },
                            { type: "button", id, label: "Copy ID", action: `copy:${id}`, size: "small" },
                        ],
                    })),
                    { type: "row", justify: "between", children: [
                        { type: "button", id: "blocked-prev", label: "Previous", action: "prev", disabled: page === 0 },
                        { type: "text", text: all.length ? `${first + 1}–${Math.min(first + pageSize, all.length)} of ${all.length}` : "No matching blocked users" },
                        { type: "button", id: "blocked-next", label: "Next", action: "next", disabled: first + pageSize >= all.length },
                    ] },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "search") {
                query = value ?? "";
                page = 0;
            } else if (action === "next") {
                if ((page + 1) * pageSize < findBlocked(query).length) page++;
            } else if (action === "prev") {
                page = Math.max(0, page - 1);
            } else if (action.startsWith("copy:")) {
                const id = action.slice(5);
                if (findBlocked(query).some(user => user.id === id)) native.copyToClipboard?.(id);
            }
        },
    },
});

definePlugin({
    name: "BetterBlockedUsers",
    description: "Allows you to search in blocked users list, make names selectable in settings, skips blocked profile prompt, and groups blocked / ignored messages.",
    tags: ["Appearance", "Shortcuts"],
    authors: [{ name: "TheArmagan", id: "707309693449535599" }],

    settings,
    commands: [
        {
            name: "blockedlist",
            description: "Search your blocked users list by username or ID",
            usage: "/blockedlist [query]",
            execute(ctx) {
                const matches = findBlocked(ctx.rawArgs);
                const lines = matches.slice(0, 12).map(({ id, name }) => name === id ? id : `${name} (${id})`);
                messages.sendBotMessage(
                    ctx.channelId,
                    lines.length ? `Blocked users (${matches.length}):\n${lines.join("\n")}` : "No matching blocked users.",
                );
                return { cancel: true };
            },
        },
    ],
});
