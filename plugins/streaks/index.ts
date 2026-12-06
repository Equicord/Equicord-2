const { OptionType, definePlugin, definePluginSettings, storage } = equicord;

interface StreakRecord {
    count: number;
    lastDay: string;
    selfSentToday: boolean;
    otherSentToday: boolean;
    username: string;
}

const STORAGE_KEY = "dmStreaks";
const AUTH_KEY = "localTrackingEnabled";

let selfId: string | null = null;
const dmRecipients = new Map<string, string>(); // channelId -> other userId
const userNames = new Map<string, string>();

function dayKey(ts = Date.now()): string {
    return new Date(ts).toISOString().slice(0, 10);
}

function prevDayKey(day: string): string {
    const d = new Date(`${day}T00:00:00Z`);
    d.setUTCDate(d.getUTCDate() - 1);
    return d.toISOString().slice(0, 10);
}

function loadStreaks(): Record<string, StreakRecord> {
    const raw = storage.get<unknown>(STORAGE_KEY, {});
    return raw && typeof raw === "object" && !Array.isArray(raw) ? (raw as Record<string, StreakRecord>) : {};
}

function saveStreaks(map: Record<string, StreakRecord>): void {
    storage.set(STORAGE_KEY, map as unknown as Equicord.Json);
}

function recordDmExchange(otherId: string, fromSelf: boolean, now = Date.now()): void {
    const today = dayKey(now);
    const yesterday = prevDayKey(today);
    const map = loadStreaks();
    const rec: StreakRecord = map[otherId] ?? {
        count: 0,
        lastDay: "",
        selfSentToday: false,
        otherSentToday: false,
        username: userNames.get(otherId) ?? otherId,
    };

    if (rec.lastDay && rec.lastDay !== today && rec.lastDay !== yesterday) {
        rec.count = 0;
        rec.selfSentToday = false;
        rec.otherSentToday = false;
    } else if (rec.lastDay === yesterday) {
        rec.selfSentToday = false;
        rec.otherSentToday = false;
    }

    if (fromSelf) rec.selfSentToday = true;
    else rec.otherSentToday = true;

    if (rec.selfSentToday && rec.otherSentToday && rec.lastDay !== today) {
        rec.count = rec.lastDay === yesterday ? rec.count + 1 : 1;
        rec.lastDay = today;
    }
    if (userNames.has(otherId)) rec.username = userNames.get(otherId)!;

    map[otherId] = rec;
    saveStreaks(map);
}

const settings = definePluginSettings({
    account: {
        type: OptionType.COMPONENT,
        description: "Log in or out of the Streaks API.",
        render: (): Equicord.UiNode => {
            const active = storage.get<boolean>(AUTH_KEY, true);
            const entries = Object.entries(loadStreaks()).filter(([, r]) => r.count > 0);
            const children: Equicord.UiNode[] = [
                {
                    type: "row",
                    gap: 8,
                    children: [
                        {
                            type: "button",
                            id: "streaks-toggle",
                            label: active ? "Pause Streak Tracking" : "Enable Streak Tracking",
                            variant: active ? "danger_secondary" : "primary",
                            size: "small",
                            action: "toggle",
                        },
                        {
                            type: "button",
                            id: "streaks-clear",
                            label: "Clear Local Streaks",
                            variant: "secondary",
                            size: "small",
                            action: "clear",
                        },
                    ],
                },
            ];
            if (entries.length > 0) {
                children.push({
                    type: "text",
                    text: entries.map(([, r]) => `🔥 ${r.username}: ${r.count}d`).join(" · "),
                    size: 12,
                    color: "muted",
                });
            }
            return { type: "stack", gap: 6, children };
        },
        onAction: action => {
            if (action === "toggle") {
                storage.set(AUTH_KEY, !storage.get<boolean>(AUTH_KEY, true));
            } else if (action === "clear") {
                saveStreaks({});
            }
        },
    },
    showOnSelf: {
        type: OptionType.BOOLEAN,
        description: "Show the streak on your own messages in DMs",
        default: false,
    },
    showOutsideDMs: {
        type: OptionType.BOOLEAN,
        description: "Show streaks on messages outside DMs",
        default: true,
    },
    eliteColor: {
        type: OptionType.STRING,
        description: "Elite Streak Color (100+ days)",
        default: "#9b39fe",
    },
    diamondColor: {
        type: OptionType.STRING,
        description: "Diamond Streak Color (60+ days)",
        default: "#f7409c",
    },
    platinumColor: {
        type: OptionType.STRING,
        description: "Platinum Streak Color (45+ days)",
        default: "#856bfe",
    },
    goldColor: {
        type: OptionType.STRING,
        description: "Gold Streak Color (30+ days)",
        default: "#f75340",
    },
    silverColor: {
        type: OptionType.STRING,
        description: "Silver Streak Color (14+ days)",
        default: "#f57b0b",
    },
    bronzeColor: {
        type: OptionType.STRING,
        description: "Bronze Streak Color (7+ days)",
        default: "#b08d57",
    },
    defaultColor: {
        type: OptionType.STRING,
        description: "Default Streak Color (1+ days)",
        default: "#f59e0b",
    },
});

definePlugin({
    name: "Streaks",
    description: "Shows a streak next to a user when you exchange DMs with them on consecutive days.",
    authors: [
        { name: "Moowi", id: "246128594756173824" },
        { name: "thororen", id: "848339671629299742" },
    ],
    tags: ["Friends", "Fun"],
    settings,

    stop() {
        selfId = null;
        dmRecipients.clear();
        userNames.clear();
    },

    gateway: {
        READY(data: { user?: { id?: string }; private_channels?: { id?: string; type?: number; recipients?: { id?: string; username?: string; global_name?: string }[] }[] }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            dmRecipients.clear();
            if (Array.isArray(data?.private_channels)) {
                for (const ch of data.private_channels) {
                    if (ch?.type === 1 && typeof ch.id === "string" && Array.isArray(ch.recipients) && ch.recipients[0]?.id) {
                        dmRecipients.set(ch.id, ch.recipients[0].id);
                        userNames.set(ch.recipients[0].id, ch.recipients[0].global_name || ch.recipients[0].username || ch.recipients[0].id);
                    }
                }
            }
        },
        CHANNEL_CREATE(ch: { id?: string; type?: number; recipients?: { id?: string; username?: string; global_name?: string }[] }) {
            if (ch?.type === 1 && typeof ch.id === "string" && Array.isArray(ch.recipients) && ch.recipients[0]?.id) {
                dmRecipients.set(ch.id, ch.recipients[0].id);
                userNames.set(ch.recipients[0].id, ch.recipients[0].global_name || ch.recipients[0].username || ch.recipients[0].id);
            }
        },
        MESSAGE_CREATE(msg: { channel_id?: string; author?: { id?: string; username?: string; global_name?: string }; timestamp?: string }) {
            if (!storage.get<boolean>(AUTH_KEY, true)) return;
            if (!selfId || !msg?.channel_id || !msg?.author?.id) return;
            const otherId = dmRecipients.get(msg.channel_id);
            if (!otherId) return;
            if (msg.author.id === otherId) {
                userNames.set(otherId, msg.author.global_name || msg.author.username || otherId);
            }
            const ts = msg.timestamp ? Date.parse(msg.timestamp) : Date.now();
            recordDmExchange(otherId, msg.author.id === selfId, Number.isFinite(ts) ? ts : Date.now());
        },
    },
});
