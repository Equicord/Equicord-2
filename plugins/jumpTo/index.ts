const { definePlugin, ui, stores, messages, RestAPI, native } = equicord;

const cleanups: (() => void)[] = [];

function buildMessageUrl(guildId: string | null | undefined, channelId: string, messageId: string): string {
    return `https://discord.com/channels/${guildId || "@me"}/${channelId}/${messageId}`;
}

definePlugin({
    name: "JumpTo",
    description: "Adds context menu options to jump to the start or bottom of a channel/DM.",
    tags: ["Chat", "Utility"],
    authors: [
        { name: "Samwich", id: "976176454511509554" },
        { name: "thororen", id: "848339671629299742" },
    ],

    start() {
        for (const nav of ["channel-context", "gdm-context", "thread-context"]) {
            cleanups.push(
                ui.contextMenus.add(nav, { id: "vc-jump-to-first", label: "Jump To First Message" }),
                ui.contextMenus.add(nav, { id: "vc-jump-to-last", label: "Jump To Last Message" }),
            );
        }
        cleanups.push(
            ui.contextMenus.add("user-context", { id: "vc-jump-to-user-first", label: "Jump To First Message" }),
            ui.contextMenus.add("message", { id: "vc-jump-to-message-author", label: "Jump To Author's First Message" }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "jumpto",
            description: "Build or fetch a jump link to the first or last message in this channel",
            usage: "/jumpto [first|last]",
            execute(ctx) {
                const mode = (ctx.args[0] || "first").toLowerCase();
                const ch = stores.channel(ctx.channelId);
                const guildId: string | null = ch?.guild_id ?? null;

                if (mode === "first") {
                    const url = buildMessageUrl(guildId, ctx.channelId, "0");
                    native.copyToClipboard?.(url);
                    messages.sendBotMessage(ctx.channelId, `First message link: ${url}`);
                    return { cancel: true };
                }

                if (mode === "last") {
                    const cached = stores.messages(ctx.channelId, 1);
                    if (cached.length > 0 && cached[0]?.id) {
                        const url = buildMessageUrl(guildId, ctx.channelId, String(cached[0].id));
                        native.copyToClipboard?.(url);
                        messages.sendBotMessage(ctx.channelId, `Latest message link: ${url}`);
                        return { cancel: true };
                    }
                    void RestAPI.get<any[]>({ url: `/channels/${ctx.channelId}/messages`, query: { limit: 1 } })
                        .then(res => {
                            const id = res.body?.[0]?.id;
                            if (!id) {
                                messages.sendBotMessage(ctx.channelId, "No messages found in this channel.");
                                return;
                            }
                            const url = buildMessageUrl(guildId, ctx.channelId, String(id));
                            native.copyToClipboard?.(url);
                            messages.sendBotMessage(ctx.channelId, `Latest message link: ${url}`);
                        })
                        .catch(() => {
                            messages.sendBotMessage(ctx.channelId, "Failed to fetch latest message.");
                        });
                    return { cancel: true };
                }

                messages.sendBotMessage(ctx.channelId, "Usage: /jumpto <first|last>");
                return { cancel: true };
            },
        },
    ],
});
