const { definePlugin, RestAPI, native } = equicord;

interface FriendInvite {
    code: string;
    expires_at: string;
    uses: number;
    max_uses: number;
}

definePlugin({
    name: "FriendInvites",
    description: "Create and manage friend invite links via slash commands (/create friend invite, /view friend invites, /revoke friend invites).",
    authors: [
        { name: "afn", id: "420043923822608384" },
        { name: "Dziurwa", id: "1001086404203389018" },
    ],
    tags: ["Friends", "Commands"],

    onBeforeMessageSend(_channelId, message) {
        const cmd = message.content?.trim().toLowerCase();
        if (cmd === "/create friend invite") {
            RestAPI.post<FriendInvite>({ url: "/users/@me/invites", body: {} })
                .then(res => {
                    const inv = res.body;
                    const exp = inv?.expires_at ? Math.round(Date.parse(inv.expires_at) / 1000) : 0;
                    native.showToast?.(`Friend invite: discord.gg/${inv?.code} (max uses: ${inv?.max_uses ?? "?"}, expires: ${exp})`);
                })
                .catch(err => native.showToast?.(`Failed to create friend invite: ${err?.message ?? err}`));
            return { cancel: true };
        }
        if (cmd === "/view friend invites") {
            RestAPI.get<FriendInvite[]>({ url: "/users/@me/invites" })
                .then(res => {
                    const list = Array.isArray(res.body) ? res.body : [];
                    if (list.length === 0) {
                        native.showToast?.("You have no active friend invites!");
                    } else {
                        const summary = list.map(i => `discord.gg/${i.code} (${i.uses}/${i.max_uses})`).join(", ");
                        native.showToast?.(`Friend invites: ${summary}`);
                    }
                })
                .catch(err => native.showToast?.(`Failed to load friend invites: ${err?.message ?? err}`));
            return { cancel: true };
        }
        if (cmd === "/revoke friend invites") {
            RestAPI.del({ url: "/users/@me/invites" })
                .then(() => native.showToast?.("All friend invites have been revoked."))
                .catch(err => native.showToast?.(`Failed to revoke friend invites: ${err?.message ?? err}`));
            return { cancel: true };
        }
    },
});
