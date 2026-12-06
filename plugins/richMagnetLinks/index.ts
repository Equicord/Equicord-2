const { definePlugin } = equicord;

const MAGNET_RE = /magnet:\?[^\s<>]+/gi;

function parseMagnet(uri: string): { name: string; hash: string; trackers: number } | null {
    const qIdx = uri.indexOf("?");
    if (qIdx === -1) return null;
    const params = new URLSearchParams(uri.slice(qIdx + 1));
    const xt = params.get("xt") ?? "";
    const hashMatch = xt.match(/urn:btih:([a-fA-F0-9]{32,40}|[a-zA-Z2-7]{32})/i);
    if (!hashMatch) return null;
    const dn = params.get("dn") || `Magnet (${hashMatch[1].slice(0, 10)}...)`;
    const trackers = params.getAll("tr").length;
    return { name: dn, hash: hashMatch[1].toLowerCase(), trackers };
}

definePlugin({
    name: "RichMagnetLinks",
    description: "Renders magnet links like message links",
    authors: [
        { name: "cassie", id: "280411966126948353" },
        { name: "mochie", id: "1043599230247374869" },
        { name: "secp192k1", id: "477497542205243392" },
    ],
    tags: ["Appearance", "Chat"],

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (typeof msg?.content !== "string" || !msg.content.includes("magnet:?")) return;
            MAGNET_RE.lastIndex = 0;
            let m: RegExpExecArray | null;
            let changed = false;
            while ((m = MAGNET_RE.exec(msg.content)) !== null) {
                const parsed = parseMagnet(m[0]);
                if (!parsed) continue;
                if (!Array.isArray(msg.embeds)) msg.embeds = [];
                msg.embeds.push({
                    type: "rich",
                    title: `🧲 ${parsed.name}`,
                    description: `InfoHash: \`${parsed.hash}\`${parsed.trackers > 0 ? ` · ${parsed.trackers} tracker(s)` : ""}`,
                    color: 0x5865f2,
                    footer: { text: "Magnet Link" },
                });
                changed = true;
            }
            if (changed) return msg;
        },
    },
});
