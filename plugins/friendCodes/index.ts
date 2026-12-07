const { definePlugin, messages, RestAPI, native } = equicord;

interface FriendInvite {
    code: string;
    expires_at?: string;
    uses?: number;
    max_uses?: number;
}

function formatInviteLine(inv: FriendInvite): string {
    const expSec = inv.expires_at ? Math.round(Date.parse(inv.expires_at) / 1000) : 0;
    const expPart = Number.isFinite(expSec) && expSec > 0 ? `Expires <t:${expSec}:R>` : "Expires soon";
    const usesPart = typeof inv.uses === "number" && typeof inv.max_uses === "number"
        ? ` • ${inv.uses}/${inv.max_uses} uses`
        : typeof inv.max_uses === "number"
            ? ` • max ${inv.max_uses} uses`
            : "";
    return `https://discord.gg/${inv.code} (${expPart}${usesPart})`;
}

definePlugin({
    name: "FriendCodes",
    description: "Generate FriendCodes to easily add friends",
    tags: ["Friends", "Utility"],
    authors: [{ name: "HypedDomi", id: "354191516979429376" }],

    commands: [
        {
            name: "friendcode",
            description: "Generate, list, or revoke your Discord FriendCode invite links",
            usage: "/friendcode [create|list|revoke]",
            execute(ctx) {
                const sub = (ctx.args[0] || "create").toLowerCase();
                if (sub === "list") {
                    void RestAPI.get<FriendInvite[]>("/users/@me/invites")
                        .then(res => {
                            const list = Array.isArray(res.body) ? res.body : [];
                            const lines = list.filter(i => i?.code).map(formatInviteLine);
                            messages.sendBotMessage(
                                ctx.channelId,
                                lines.length ? `Friend Codes (${lines.length}):\n${lines.join("\n")}` : "You don't have any friend codes yet.",
                            );
                        })
                        .catch(() => messages.sendBotMessage(ctx.channelId, "FriendCodes: failed to list invites."));
                } else if (sub === "revoke") {
                    void RestAPI.del("/users/@me/invites")
                        .then(() => {
                            messages.sendBotMessage(ctx.channelId, "Revoked all FriendCodes.");
                        })
                        .catch(() => messages.sendBotMessage(ctx.channelId, "FriendCodes: failed to revoke invites."));
                } else {
                    void RestAPI.post<FriendInvite>({ url: "/users/@me/invites", body: {} })
                        .then(res => {
                            const inv = res.body;
                            if (!inv?.code) {
                                messages.sendBotMessage(ctx.channelId, "FriendCodes: Discord did not return an invite code.");
                                return;
                            }
                            const url = `https://discord.gg/${inv.code}`;
                            native.copyToClipboard?.(url);
                            messages.sendBotMessage(ctx.channelId, `Generated FriendCode (copied): ${formatInviteLine(inv)}`);
                        })
                        .catch(() => messages.sendBotMessage(ctx.channelId, "FriendCodes: failed to create FriendCode."));
                }
                return { cancel: true };
            },
        },
    ],
});
