const { definePlugin, ui, stores, messages, RestAPI, native } = equicord;

const cleanups: (() => void)[] = [];

function buildMessageUrl(guildId: string | null | undefined, channelId: string, messageId: string): string {
    return `https://discord.com/channels/${guildId || "@me"}/${channelId}/${messageId}`;
}

function jumpToFirst(event: Equicord.UiClickEvent): void {
    const channelId = event.channelId;
    if (!channelId) {
        native.showToast?.("JumpTo: no channel in context (use /jumpto first)", "warning");
        return;
    }
    const guildId = event.guildId ?? stores.channel(channelId)?.guild_id ?? null;
    const url = buildMessageUrl(guildId, channelId, "0");
    native.copyToClipboard?.(url);
    native.showToast?.(`JumpTo: copied first message link (${url})`, "success");
}

function jumpToLast(event: Equicord.UiClickEvent): void {
    const channelId = event.channelId;
    if (!channelId) {
        native.showToast?.("JumpTo: no channel in context (use /jumpto last)", "warning");
        return;
    }
    const guildId = event.guildId ?? stores.channel(channelId)?.guild_id ?? null;
    const cached = stores.messages(channelId, 1);
    if (cached.length > 0 && cached[0]?.id) {
        const url = buildMessageUrl(guildId, channelId, String(cached[0].id));
        native.copyToClipboard?.(url);
        native.showToast?.(`JumpTo: copied latest message link (${url})`, "success");
        return;
    }
    void RestAPI.get<any[]>({ url: `/channels/${channelId}/messages`, query: { limit: 1 } })
        .then(res => {
            const id = res.body?.[0]?.id;
            if (!id) {
                native.showToast?.("JumpTo: no messages found in this channel", "info");
                return;
            }
            const url = buildMessageUrl(guildId, channelId, String(id));
            native.copyToClipboard?.(url);
            native.showToast?.(`JumpTo: copied latest message link (${url})`, "success");
        })
        .catch(() => {
            native.showToast?.("JumpTo: failed to fetch latest message", "danger");
        });
}

function jumpToUserFirst(event: Equicord.UiClickEvent): void {
    const userId = event.userId;
    if (!userId) {
        native.showToast?.("JumpTo: no user in context", "warning");
        return;
    }
    const dm = stores.channels().find(
        c => Number(c?.type) === 1 && Array.isArray(c?.recipients) && c.recipients.some((r: any) => String(r?.id) === userId),
    );
    if (dm?.id) {
        const url = buildMessageUrl(null, String(dm.id), "0");
        native.copyToClipboard?.(url);
        native.showToast?.(`JumpTo: copied first DM message link (${url})`, "success");
        return;
    }
    void RestAPI.post<{ id?: string }>({ url: "/users/@me/channels", body: { recipient_id: userId } })
        .then(res => {
            const cid = res.body?.id;
            if (!cid) {
                native.showToast?.("JumpTo: could not open DM channel for user", "warning");
                return;
            }
            const url = buildMessageUrl(null, String(cid), "0");
            native.copyToClipboard?.(url);
            native.showToast?.(`JumpTo: copied first DM message link (${url})`, "success");
        })
        .catch(() => {
            native.showToast?.("JumpTo: failed to locate DM channel for user", "danger");
        });
}

function jumpToMessageAuthorFirst(event: Equicord.UiClickEvent): void {
    const channelId = event.channelId;
    if (!channelId) {
        native.showToast?.("JumpTo: no channel in context", "warning");
        return;
    }
    const msg = event.messageId ? stores.message(channelId, event.messageId) : undefined;
    const authorId = (msg?.author?.id ? String(msg.author.id) : "") || event.userId || "";
    if (!authorId) {
        native.showToast?.("JumpTo: could not identify message author", "warning");
        return;
    }
    const byAuthor = stores.messages(channelId, 200).filter(m => String(m?.author?.id ?? "") === authorId && m?.id);
    const earliest = byAuthor.sort((a, b) => (BigInt(String(a.id)) < BigInt(String(b.id)) ? -1 : 1))[0];
    const guildId = event.guildId ?? stores.channel(channelId)?.guild_id ?? null;
    const targetId = earliest?.id ? String(earliest.id) : (event.messageId || "0");
    const url = buildMessageUrl(guildId, channelId, targetId);
    const authorName = msg?.author?.global_name || msg?.author?.username || stores.user(authorId)?.username || authorId;
    native.copyToClipboard?.(url);
    native.showToast?.(`JumpTo: copied earliest cached message link by ${authorName}`, "success");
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
                ui.contextMenus.add(nav, { id: "vc-jump-to-first", label: "Jump To First Message", onClick: jumpToFirst }),
                ui.contextMenus.add(nav, { id: "vc-jump-to-last", label: "Jump To Last Message", onClick: jumpToLast }),
            );
        }
        cleanups.push(
            ui.contextMenus.add("user-context", { id: "vc-jump-to-user-first", label: "Jump To First Message", onClick: jumpToUserFirst }),
            ui.contextMenus.add("message", { id: "vc-jump-to-message-author", label: "Jump To Author's First Message", onClick: jumpToMessageAuthorFirst }),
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
