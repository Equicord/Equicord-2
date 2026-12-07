const { definePlugin, ui, stores, RestAPI, native } = equicord;

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "NoUnblockToJump",
    description: "Allows you to jump to messages of blocked or ignored users and likely spammers without unblocking them",
    tags: ["Utility"],
    authors: [{ name: "rini", id: "0" }],

    start() {
        removeMenu = ui.contextMenus.add("message", {
            id: "vc-jump-without-unblocking",
            label: "Jump Without Unblocking",
            onClick(event) {
                const channelId = event.channelId;
                const messageId = event.messageId;
                if (!channelId || !messageId) {
                    native.showToast?.("NoUnblockToJump: no target message selected.", "warning");
                    return;
                }
                const srcMsg = stores.message(channelId, messageId);
                const ref = srcMsg?.message_reference;
                const targetCid = String(ref?.channel_id || channelId);
                const targetMid = String(ref?.message_id || messageId);
                const guildId = String(ref?.guild_id || event.guildId || stores.channel(targetCid)?.guild_id || "@me");
                const jumpUrl = `https://discord.com/channels/${guildId}/${targetCid}/${targetMid}`;
                native.copyToClipboard?.(jumpUrl);

                const showMessage = (m: Record<string, any> | undefined) => {
                    if (!m) {
                        native.showToast?.(`Copied jump link: ${jumpUrl}`, "info");
                        return;
                    }
                    const authorId = String(m.author?.id ?? "");
                    const rel = authorId ? stores.relationship(authorId) : undefined;
                    const relTag = Number(rel?.type) === 2 ? " [Blocked]" : "";
                    const author = String(m.author?.username || authorId || "Unknown");
                    const content = String(m.content || "(no text content)");
                    ui.modals.alert(
                        "Jump Without Unblocking",
                        `Author: ${author}${relTag}\nLink (copied): ${jumpUrl}\n\n${content}`,
                    );
                };

                const cached = stores.message(targetCid, targetMid);
                if (cached) {
                    showMessage(cached);
                    return;
                }

                void RestAPI.get<any[]>({ url: `/channels/${targetCid}/messages`, query: { around: targetMid, limit: 1 } })
                    .then(res => {
                        const found = Array.isArray(res.body)
                            ? res.body.find(x => String(x?.id) === targetMid) ?? res.body[0]
                            : undefined;
                        showMessage(found);
                    })
                    .catch(() => {
                        native.showToast?.(`Copied jump link (fetch unavailable): ${jumpUrl}`, "info");
                    });
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },
});
