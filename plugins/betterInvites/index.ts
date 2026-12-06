const { definePlugin, RestAPI } = equicord;

const INVITE_RE = /https?:\/\/(?:discord\.gg|discord(?:app)?\.com\/invite)\/([a-zA-Z0-9-]{2,32})/gi;

interface InviteInfo {
    code: string;
    guildName: string;
    inviter?: string;
    expiresAt?: string;
    memberCount?: number;
    onlineCount?: number;
}

const inviteCache = new Map<string, InviteInfo>();
const inFlight = new Set<string>();

function prefetchInvite(code: string): void {
    if (inviteCache.has(code) || inFlight.has(code)) return;
    inFlight.add(code);
    RestAPI.get<any>({ url: `/invites/${code}?with_counts=true&with_expiration=true` })
        .then(res => {
            const d = res.body;
            if (!d || typeof d.code !== "string") return;
            inviteCache.set(code, {
                code: d.code,
                guildName: d.guild?.name ?? "Unknown Server",
                inviter: d.inviter ? (d.inviter.global_name || d.inviter.username) : undefined,
                expiresAt: typeof d.expires_at === "string" ? d.expires_at : undefined,
                memberCount: typeof d.approximate_member_count === "number" ? d.approximate_member_count : undefined,
                onlineCount: typeof d.approximate_presence_count === "number" ? d.approximate_presence_count : undefined,
            });
        })
        .catch(() => {})
        .finally(() => inFlight.delete(code));
}

definePlugin({
    name: "BetterInvites",
    description: "See invites expiration date, view inviter profile and preview servers before joining by clicking the name",
    authors: [
        { name: "i am me", id: "984392761929256980" },
        { name: "thororen", id: "848339671629299742" },
    ],
    tags: ["Appearance", "Customisation", "Chat", "Servers"],

    stop() {
        inviteCache.clear();
        inFlight.clear();
    },

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (typeof msg?.content !== "string" || (!msg.content.includes("discord.gg/") && !msg.content.includes("/invite/"))) {
                return;
            }
            INVITE_RE.lastIndex = 0;
            let m: RegExpExecArray | null;
            let changed = false;
            while ((m = INVITE_RE.exec(msg.content)) !== null) {
                const code = m[1];
                const info = inviteCache.get(code);
                if (!info) {
                    prefetchInvite(code);
                    continue;
                }
                const details: string[] = [];
                if (info.inviter) details.push(`Invited by **${info.inviter}**`);
                if (info.expiresAt) {
                    const unix = Math.floor(Date.parse(info.expiresAt) / 1000);
                    if (Number.isFinite(unix)) details.push(`Expires <t:${unix}:R>`);
                } else {
                    details.push("Never expires");
                }
                if (info.memberCount !== undefined) {
                    details.push(`${info.onlineCount ?? 0} online · ${info.memberCount} members`);
                }
                if (!Array.isArray(msg.embeds)) msg.embeds = [];
                msg.embeds.push({
                    type: "rich",
                    title: `Invite: ${info.guildName}`,
                    description: details.join(" · "),
                    url: `https://discord.gg/${info.code}`,
                    color: 0x5865f2,
                    footer: { text: `BetterInvites · ${info.code}` },
                });
                changed = true;
            }
            if (changed) return msg;
        },
    },
});
