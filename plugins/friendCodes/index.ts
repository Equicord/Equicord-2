const { definePlugin, messages, RestAPI, native } = equicord;

definePlugin({
    name: "FriendCodes",
    description: "Generate FriendCodes to easily add friends",
    tags: ["Friends", "Utility"],
    authors: [{ name: "HypedDomi", id: "354191516979429376" }],

    commands: [
        {
            name: "friendcode",
            description: "Generate or list your Discord FriendCode invite links",
            usage: "/friendcode [create|list]",
            execute(ctx) {
                const sub = (ctx.args[0] || "create").toLowerCase();
                if (sub === "list") {
                    void RestAPI.get<any[]>("/users/@me/invites")
                        .then(res => {
                            const list = Array.isArray(res.body) ? res.body : [];
                            const urls = list.map(i => `https://discord.gg/${i.code}`);
                            messages.sendBotMessage(
                                ctx.channelId,
                                urls.length ? `Active FriendCodes:\n${urls.join("\n")}` : "No active FriendCodes.",
                            );
                        })
                        .catch(() => messages.sendBotMessage(ctx.channelId, "FriendCodes: failed to list invites."));
                } else {
                    void RestAPI.post<any>({ url: "/users/@me/invites", body: {} })
                        .then(res => {
                            const code = res.body?.code;
                            if (!code) {
                                messages.sendBotMessage(ctx.channelId, "FriendCodes: Discord did not return an invite code.");
                                return;
                            }
                            const url = `https://discord.gg/${code}`;
                            native.copyToClipboard?.(url);
                            messages.sendBotMessage(ctx.channelId, `Generated FriendCode (copied): ${url}`);
                        })
                        .catch(() => messages.sendBotMessage(ctx.channelId, "FriendCodes: failed to create FriendCode."));
                }
                return { cancel: true };
            },
        },
    ],
});
