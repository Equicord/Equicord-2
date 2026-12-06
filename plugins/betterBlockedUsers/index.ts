const { definePlugin, stores, messages } = equicord;

definePlugin({
    name: "BetterBlockedUsers",
    description: "Allows you to search in blocked users list, make names selectable in settings, skips blocked profile prompt, and groups blocked / ignored messages.",
    tags: ["Appearance", "Shortcuts"],
    authors: [{ name: "TheArmagan", id: "707309693449535599" }],

    commands: [
        {
            name: "blockedlist",
            description: "Search your blocked users list by username or ID",
            usage: "/blockedlist [query]",
            execute(ctx) {
                const q = ctx.rawArgs.trim().toLowerCase();
                const blocked = stores.blocked();
                const matches = blocked.filter(rel => {
                    if (!q) return true;
                    const id = String(rel?.id ?? "");
                    const u = stores.user(id);
                    const name = `${u?.username ?? ""} ${u?.global_name ?? ""} ${id}`.toLowerCase();
                    return name.includes(q);
                });
                const lines = matches.slice(0, 20).map(rel => {
                    const id = String(rel.id);
                    const u = stores.user(id);
                    return u?.username ? `${u.username} (${id})` : id;
                });
                messages.sendBotMessage(
                    ctx.channelId,
                    lines.length ? `Blocked users (${matches.length}):\n${lines.join("\n")}` : "No matching blocked users.",
                );
                return { cancel: true };
            },
        },
    ],
});
