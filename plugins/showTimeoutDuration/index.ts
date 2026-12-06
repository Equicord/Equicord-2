const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    displayStyle: {
        description: "How to display the timeout duration",
        type: OptionType.SELECT,
        options: [
            { label: "In the Tooltip", value: "tooltip" },
            { label: "Next to the timeout icon", value: "ssalggnikool", default: true },
        ],
    },
});

const timeouts = new Map<string, number>(); // guildId:userId -> epoch ms

function recordMember(guildId: string, m: Record<string, any>): void {
    const uid = m?.user?.id;
    if (typeof uid !== "string") return;
    const key = `${guildId}:${uid}`;
    if (typeof m.communication_disabled_until === "string") {
        const until = Date.parse(m.communication_disabled_until);
        if (Number.isFinite(until) && until > Date.now()) {
            timeouts.set(key, until);
            return;
        }
    }
    timeouts.delete(key);
}

function formatRemaining(ms: number): string {
    const sec = Math.max(1, Math.floor(ms / 1000));
    const d = Math.floor(sec / 86400);
    const h = Math.floor((sec % 86400) / 3600);
    const m = Math.floor((sec % 3600) / 60);
    const s = sec % 60;
    if (d > 0) return `${d}d ${h}h`;
    if (h > 0) return `${h}h ${m}m`;
    if (m > 0) return `${m}m ${s}s`;
    return `${s}s`;
}

definePlugin({
    name: "ShowTimeoutDuration",
    description: "Shows how much longer a user's timeout will last, either in the timeout icon tooltip or next to it",
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Sqaaakoi", id: "259558259491340288" },
    ],
    tags: ["Servers", "Utility"],
    settings,

    stop() {
        timeouts.clear();
    },

    gateway: {
        READY(data: { guilds?: Record<string, any>[] }) {
            if (!Array.isArray(data?.guilds)) return;
            for (const g of data.guilds) {
                if (typeof g?.id === "string" && Array.isArray(g.members)) {
                    for (const m of g.members) recordMember(g.id, m);
                }
            }
        },
        GUILD_CREATE(g: Record<string, any>) {
            if (typeof g?.id === "string" && Array.isArray(g.members)) {
                for (const m of g.members) recordMember(g.id, m);
            }
        },
        GUILD_MEMBER_UPDATE(m: Record<string, any>) {
            if (typeof m?.guild_id === "string") recordMember(m.guild_id, m);
        },
    },

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (typeof msg?.guild_id !== "string" || typeof msg?.author?.id !== "string") return;
            const until = timeouts.get(`${msg.guild_id}:${msg.author.id}`);
            if (!until) return;
            const rem = until - Date.now();
            if (rem <= 0) {
                timeouts.delete(`${msg.guild_id}:${msg.author.id}`);
                return;
            }
            const badge = `[timed out: ${formatRemaining(rem)}]`;
            if (msg.member && typeof msg.member === "object") {
                const base = msg.member.nick || msg.author.global_name || msg.author.username || "";
                if (base && !base.includes("[timed out:")) {
                    msg.member.nick = `${base} ${badge}`;
                    return msg;
                }
            }
        },
    },
});
