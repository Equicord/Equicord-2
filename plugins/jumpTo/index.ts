const { definePlugin, ui, stores, messages, RestAPI, native } = equicord;

const cleanups: (() => void)[] = [];

function buildMessageUrl(guildId: string | null | undefined, channelId: string, messageId: string): string {
    return `https://discord.com/channels/${guildId || "@me"}/${channelId}/${messageId}`;
}

function openMessage(guildId: string | null | undefined, channelId: string, messageId: string) {
    native.openExternal?.(buildMessageUrl(guildId, channelId, messageId).replace("https://discord.com", "discord://-"));
}

function jumpToFirst(event: Equicord.UiClickEvent) {
    const channelId = event.channelId;
    if (!channelId) return;
    const guildId = stores.channel(channelId)?.guild_id ?? event.guildId;
    openMessage(guildId, channelId, "0");
}

async function jumpToLast(event: Equicord.UiClickEvent) {
    const channelId = event.channelId;
    if (!channelId) return;
    try {
        const guildId = stores.channel(channelId)?.guild_id ?? event.guildId;
        const { body } = await RestAPI.get<{ id: string; }[]>({
            url: `/channels/${channelId}/messages`,
            query: { limit: 1 },
        });
        if (body?.[0]?.id) openMessage(guildId, channelId, body[0].id);
        else native.showToast?.("No messages found in this channel.", "info");
    } catch {
        native.showToast?.("Could not load the last message.", "danger");
    }
}

function jumpToDm(event: Equicord.UiClickEvent, jump: (context: Equicord.UiClickEvent) => unknown) {
    const channel = event.channelId && stores.channel(event.channelId);
    if (!channel || Number(channel.type) !== 1 || !event.userId || !channel.recipient_ids?.includes(event.userId)) {
        native.showToast?.("Select a user from their direct message.", "info");
        return;
    }
    return jump({ ...event, guildId: undefined });
}

async function jumpToMessageAuthor(event: Equicord.UiClickEvent, first: boolean) {
    const { channelId, messageId } = event;
    if (!channelId || !messageId) return;
    const guildId = stores.channel(channelId)?.guild_id ?? event.guildId;
    const authorId = stores.message(channelId, messageId)?.author?.id ?? event.userId;
    if (!authorId || !guildId) return;

    try {
        const { body } = await RestAPI.get<{ messages?: { id: string; author?: { id?: string; }; }[][]; }>({
            url: `/guilds/${guildId}/messages/search`,
            query: { channel_id: channelId, author_id: authorId, sort_by: "timestamp", sort_order: first ? "asc" : "desc" },
        });
        const target = body?.messages?.flat().find(message => message.author?.id === authorId);
        if (target) openMessage(guildId, channelId, target.id);
        else native.showToast?.("No messages from this user in this channel.", "info");
    } catch {
        native.showToast?.("Could not search for messages.", "danger");
    }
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
        cleanups.push(
            ui.contextMenus.add("channel-context", { icon: "icons/ArrowLargeUp.svg", id: "vc-jump-to-first", label: "Jump To First Message", onClick: jumpToFirst }),
            ui.contextMenus.add("channel-context", { icon: "icons/ArrowLargeDown.svg", id: "vc-jump-to-last", label: "Jump To Last Message", onClick: jumpToLast }),
        );
        cleanups.push(
            ui.contextMenus.add("user-context", { icon: "icons/ArrowLargeUp.svg", id: "vc-jump-to-user-first", label: "Jump To First DM", onClick: event => jumpToDm(event, jumpToFirst) }),
            ui.contextMenus.add("user-context", { icon: "icons/ArrowLargeDown.svg", id: "vc-jump-to-user-last", label: "Jump To Last DM", onClick: event => jumpToDm(event, jumpToLast) }),
            ui.contextMenus.add("message", { icon: "icons/ArrowLargeUp.svg", id: "vc-jump-to-author-first", label: "Jump To Author's First Message", onClick: event => jumpToMessageAuthor(event, true) }),
            ui.contextMenus.add("message", { icon: "icons/ArrowLargeDown.svg", id: "vc-jump-to-author-last", label: "Jump To Author's Last Message", onClick: event => jumpToMessageAuthor(event, false) }),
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
