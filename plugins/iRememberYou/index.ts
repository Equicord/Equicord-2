const { definePlugin, storage } = equicord;

interface RememberedUser {
    id: string;
    username: string;
    globalName?: string;
    guildName?: string;
    lastSeen: number;
}

const STORAGE_KEY = "usersCollection";
const MAX_USERS = 1500;
const usersMap = new Map<string, RememberedUser>();
const guildNames = new Map<string, string>();
let dirty = false;
let saveTimer: number | null = null;

function loadStored(): void {
    usersMap.clear();
    const raw = storage.get<unknown>(STORAGE_KEY, {});
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) return;
    for (const [id, entry] of Object.entries(raw as Record<string, any>)) {
        if (entry && typeof entry.username === "string") {
            usersMap.set(id, {
                id,
                username: entry.username,
                globalName: typeof entry.globalName === "string" ? entry.globalName : undefined,
                guildName: typeof entry.guildName === "string" ? entry.guildName : undefined,
                lastSeen: typeof entry.lastSeen === "number" ? entry.lastSeen : 0,
            });
        }
    }
}

function flush(): void {
    if (!dirty) return;
    dirty = false;
    const obj: Record<string, RememberedUser> = {};
    for (const [id, entry] of usersMap) obj[id] = entry;
    storage.set(STORAGE_KEY, obj as unknown as Equicord.Json);
}

function remember(user: any, guildId?: string): void {
    if (!user || typeof user.id !== "string" || !user.username) return;
    if (usersMap.size >= MAX_USERS && !usersMap.has(user.id)) {
        const oldest = usersMap.keys().next().value;
        if (oldest !== undefined) usersMap.delete(oldest);
    }
    const prev = usersMap.get(user.id);
    usersMap.set(user.id, {
        id: user.id,
        username: user.username,
        globalName: typeof user.global_name === "string" ? user.global_name : prev?.globalName,
        guildName: (guildId ? guildNames.get(guildId) : undefined) ?? prev?.guildName,
        lastSeen: Date.now(),
    });
    dirty = true;
}

definePlugin({
    name: "IRememberYou",
    description: "Locally saves everyone you've been communicating with (including servers), in case of lose",
    authors: [
        { name: "zoodogood", id: "921403577539387454" },
        { name: "Key", id: "1230319937155760131" },
        { name: "_.tt", id: "497966466617049089" },
    ],
    tags: ["Chat", "Servers"],

    start() {
        loadStored();
        saveTimer = setInterval(flush, 30_000);
    },

    stop() {
        flush();
        if (saveTimer !== null) {
            clearInterval(saveTimer);
            saveTimer = null;
        }
        usersMap.clear();
        guildNames.clear();
    },

    gateway: {
        READY(data: Record<string, any>) {
            if (Array.isArray(data?.users)) {
                for (const u of data.users) remember(u);
            }
            if (Array.isArray(data?.private_channels)) {
                for (const ch of data.private_channels) {
                    if (Array.isArray(ch?.recipients)) {
                        for (const u of ch.recipients) remember(u);
                    }
                }
            }
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (typeof g?.id === "string" && typeof g?.name === "string") guildNames.set(g.id, g.name);
                    if (Array.isArray(g?.members)) {
                        for (const m of g.members) remember(m?.user, g.id);
                    }
                }
            }
            flush();
        },
        GUILD_CREATE(g: Record<string, any>) {
            if (typeof g?.id === "string" && typeof g?.name === "string") guildNames.set(g.id, g.name);
            if (Array.isArray(g?.members)) {
                for (const m of g.members) remember(m?.user, g.id);
            }
        },
        MESSAGE_CREATE(msg: { author?: any; guild_id?: string }) {
            if (msg?.author) remember(msg.author, msg.guild_id);
        },
    },
});
