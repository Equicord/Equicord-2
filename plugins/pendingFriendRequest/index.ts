const { definePlugin, RestAPI, native } = equicord;

const outgoing = new Map<string, string>(); // userId -> username

definePlugin({
    name: "CancelFriendRequest",
    description: "Adds a way to cancel outgoing friend requests from profiles.",
    authors: [{ name: "omaw", id: "1155026301791514655" }],
    tags: ["Utility"],

    stop() {
        outgoing.clear();
    },

    gateway: {
        READY(data: { relationships?: { id?: string; type?: number; user?: { username?: string } }[]; users?: { id?: string; username?: string }[] }) {
            outgoing.clear();
            const names = new Map<string, string>();
            if (Array.isArray(data?.users)) {
                for (const u of data.users) {
                    if (typeof u?.id === "string" && typeof u?.username === "string") names.set(u.id, u.username);
                }
            }
            if (Array.isArray(data?.relationships)) {
                for (const r of data.relationships) {
                    if (r?.type === 4 && typeof r.id === "string") {
                        outgoing.set(r.id, r.user?.username ?? names.get(r.id) ?? r.id);
                    }
                }
            }
        },
        RELATIONSHIP_ADD(r: { id?: string; type?: number; user?: { username?: string } }) {
            if (typeof r?.id !== "string") return;
            if (r.type === 4) outgoing.set(r.id, r.user?.username ?? r.id);
            else outgoing.delete(r.id);
        },
        RELATIONSHIP_REMOVE(r: { id?: string }) {
            if (typeof r?.id === "string") outgoing.delete(r.id);
        },
    },

    onBeforeMessageSend(_channelId, message) {
        const m = message.content?.trim().match(/^\/cancelfriendrequest(?:\s+(.+))?$/i);
        if (!m) return;
        const query = m[1]?.trim().replace(/^<@!?(\d+)>$/, "$1");
        if (!query) {
            const list = [...outgoing.entries()].map(([id, name]) => `${name} (${id})`).join(", ");
            native.showToast?.(list ? `Outgoing requests: ${list}` : "No outgoing friend requests.");
            return { cancel: true };
        }
        let targetId = outgoing.has(query) ? query : null;
        if (!targetId) {
            const lower = query.toLowerCase();
            for (const [id, name] of outgoing) {
                if (name.toLowerCase() === lower) {
                    targetId = id;
                    break;
                }
            }
        }
        if (!targetId) {
            native.showToast?.(`No outgoing friend request found for "${query}".`);
            return { cancel: true };
        }
        RestAPI.del({ url: `/users/@me/relationships/${targetId}` })
            .then(() => {
                outgoing.delete(targetId!);
                native.showToast?.(`Cancelled friend request to ${targetId}.`);
            })
            .catch(() => native.showToast?.("Failed to cancel friend request."));
        return { cancel: true };
    },
});
