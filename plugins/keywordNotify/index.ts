const { OptionType, definePlugin, definePluginSettings, storage, native } = equicord;

type ListType = "BlackList" | "Whitelist";

interface KeywordEntry {
    id: string;
    regex: string;
    ignoreCase: boolean;
    ignoreBots: boolean;
    whitelist: string[];
    blacklist: string[];
    listPriority: ListType;
}

interface LoggedMessage {
    id: string;
    author: string;
    content: string;
    channelId: string;
    timestamp: string;
}

const ENTRIES_KEY = "keywordEntries";
const LOG_KEY = "keywordLog";

const PRIORITY_OPTIONS = [
    { label: "Blacklist Priority", value: "BlackList" },
    { label: "Whitelist Priority", value: "Whitelist" },
] as const;

let selfId: string | null = null;
const channelGuilds = new Map<string, string>();
const expanded = new Set<string>();
let nextId = 1;

function makeId(): string {
    return `kw-${Date.now().toString(36)}-${nextId++}`;
}

function loadEntries(): KeywordEntry[] {
    const raw = storage.get<unknown>(ENTRIES_KEY, []);
    if (!Array.isArray(raw)) return [];
    return raw
        .filter((e): e is Record<string, any> => Boolean(e && typeof e === "object"))
        .map((e, i) => ({
            id: typeof e.id === "string" && e.id ? e.id : `kw-${i}`,
            regex: typeof e.regex === "string" ? e.regex : "",
            ignoreCase: Boolean(e.ignoreCase),
            ignoreBots: e.ignoreBots !== undefined ? Boolean(e.ignoreBots) : true,
            whitelist: Array.isArray(e.whitelist) ? e.whitelist.map(String) : [],
            blacklist: Array.isArray(e.blacklist) ? e.blacklist.map(String) : [],
            listPriority: e.listPriority === "Whitelist" ? "Whitelist" : "BlackList",
        }));
}

function saveEntries(entries: KeywordEntry[]): void {
    storage.set(ENTRIES_KEY, entries as unknown as Equicord.Json);
}

function loadLog(): LoggedMessage[] {
    const raw = storage.get<unknown>(LOG_KEY, []);
    return Array.isArray(raw) ? (raw as LoggedMessage[]) : [];
}

function saveLog(entries: LoggedMessage[]): void {
    storage.set(LOG_KEY, entries as unknown as Equicord.Json);
}

function safeMatchesRegex(str: unknown, regex: string, flags: string): boolean {
    if (typeof str !== "string" || !regex) return false;
    try {
        return new RegExp(regex, flags).test(str);
    } catch {
        return false;
    }
}

function validateRegex(regex: string): string | null {
    if (!regex) return null;
    try {
        new RegExp(regex);
        return null;
    } catch (err: unknown) {
        return err instanceof Error ? err.message : String(err);
    }
}

function matchesEntries(msg: Record<string, any>): boolean {
    const entries = loadEntries();
    if (entries.length === 0) return false;

    const guildId: string | undefined =
        typeof msg.guild_id === "string" ? msg.guild_id : channelGuilds.get(msg.channel_id);
    const channelId: string = msg.channel_id ?? "";
    const authorId: string = msg.author?.id ?? "";
    const isBot = Boolean(msg.author?.bot);

    for (const entry of entries) {
        if (!entry.regex) continue;

        const wl = entry.whitelist.map(s => s.trim()).filter(Boolean);
        const bl = entry.blacklist.map(s => s.trim()).filter(Boolean);
        const inWhitelist = wl.some(id => id === channelId || id === authorId || (guildId && id === guildId));
        const inBlacklist = bl.some(id => id === channelId || id === authorId || (guildId && id === guildId));

        if (inWhitelist && inBlacklist) {
            if (entry.listPriority !== "Whitelist") continue;
        } else {
            if (wl.length > 0 && !inWhitelist) continue;
            if (inBlacklist) continue;
        }

        if (isBot && entry.ignoreBots && (wl.length === 0 || !wl.includes(authorId))) {
            continue;
        }

        const flags = entry.ignoreCase ? "i" : "";
        if (safeMatchesRegex(msg.content, entry.regex, flags)) return true;

        if (Array.isArray(msg.embeds)) {
            for (const embed of msg.embeds) {
                if (!embed) continue;
                if (safeMatchesRegex(embed.description, entry.regex, flags) || safeMatchesRegex(embed.title, entry.regex, flags)) {
                    return true;
                }
                if (Array.isArray(embed.fields)) {
                    for (const field of embed.fields) {
                        if (safeMatchesRegex(field?.value, entry.regex, flags) || safeMatchesRegex(field?.name, entry.regex, flags)) {
                            return true;
                        }
                    }
                }
            }
        }
    }

    return false;
}

function renderKeywordsUi(): Equicord.UiNode {
    const entries = loadEntries();
    const logs = loadLog();
    const children: Equicord.UiNode[] = [
        { type: "heading", title: "Keyword Entries", description: "Configure regex/keyword filters and channel/user/server allowlists or blocklists." },
    ];

    entries.forEach((entry, index) => {
        const isOpen = expanded.has(entry.id);
        const title = entry.regex ? `Keyword ${index + 1}: ${entry.regex}` : `Keyword Entry ${index + 1}`;
        const cardChildren: Equicord.UiNode[] = [
            {
                type: "row",
                gap: 8,
                justify: "between",
                children: [
                    { type: "text", text: title, size: 14, weight: 600, color: "text" },
                    {
                        type: "button",
                        id: `kw-toggle-${entry.id}`,
                        label: isOpen ? "Hide" : "Edit",
                        variant: isOpen ? "primary" : "secondary",
                        size: "small",
                        action: `toggle:${entry.id}`,
                    },
                ],
            },
        ];

        if (isOpen) {
            cardChildren.push(
                {
                    type: "row",
                    gap: 12,
                    children: [
                        { type: "text", text: "Keyword / Regex", size: 13, weight: 600, color: "muted", width: 136 },
                        {
                            type: "input",
                            id: `kw-regex-${entry.id}`,
                            value: entry.regex,
                            placeholder: "example|regex",
                            action: `regex:${index}`,
                        },
                    ],
                },
                {
                    type: "row",
                    gap: 12,
                    children: [
                        { type: "text", text: "Whitelist IDs", size: 13, weight: 600, color: "muted", width: 136 },
                        {
                            type: "input",
                            id: `kw-wl-${entry.id}`,
                            value: entry.whitelist.join(", "),
                            placeholder: "Comma-separated channel, server, or user IDs",
                            action: `whitelist:${index}`,
                        },
                    ],
                },
                {
                    type: "row",
                    gap: 12,
                    children: [
                        { type: "text", text: "Blacklist IDs", size: 13, weight: 600, color: "muted", width: 136 },
                        {
                            type: "input",
                            id: `kw-bl-${entry.id}`,
                            value: entry.blacklist.join(", "),
                            placeholder: "Comma-separated channel, server, or user IDs",
                            action: `blacklist:${index}`,
                        },
                    ],
                },
                {
                    type: "row",
                    gap: 12,
                    children: [
                        { type: "text", text: "List Priority", size: 13, weight: 600, color: "muted", width: 136 },
                        {
                            type: "select",
                            id: `kw-prio-${entry.id}`,
                            value: entry.listPriority,
                            options: PRIORITY_OPTIONS,
                            grow: true,
                            action: `priority:${index}`,
                        },
                    ],
                },
                {
                    type: "switch",
                    id: `kw-case-${entry.id}`,
                    label: "Ignore Case",
                    description: "Match case-insensitively",
                    value: entry.ignoreCase,
                    action: `ignoreCase:${index}`,
                },
                {
                    type: "switch",
                    id: `kw-bots-${entry.id}`,
                    label: "Ignore Bots",
                    description: "Skip messages sent by bot accounts",
                    value: entry.ignoreBots,
                    action: `ignoreBots:${index}`,
                },
            );

            const err = validateRegex(entry.regex);
            if (err) {
                cardChildren.push({ type: "notice", color: "danger", text: err });
            }

            cardChildren.push({
                type: "row",
                gap: 8,
                justify: "end",
                children: [
                    {
                        type: "button",
                        id: `kw-del-${entry.id}`,
                        label: "Delete Entry",
                        variant: "danger",
                        size: "small",
                        action: `delete:${index}`,
                    },
                ],
            });
        }

        children.push({ type: "card", gap: 8, padding: 10, bordered: true, children: cardChildren });
    });

    children.push({
        type: "row",
        gap: 8,
        children: [
            {
                type: "button",
                id: "kw-add",
                label: "Add Keyword Entry",
                variant: "primary",
                size: "small",
                action: "add",
            },
            {
                type: "button",
                id: "kw-clear-log",
                label: `Clear Log (${logs.length})`,
                variant: "danger_secondary",
                size: "small",
                disabled: logs.length === 0,
                action: "clearLog",
            },
        ],
    });

    if (logs.length > 0) {
        children.push({ type: "divider" });
        children.push({ type: "heading", title: `Recent Matches (${logs.length})` });
        for (const item of logs.slice(0, 10)) {
            children.push({
                type: "card",
                gap: 2,
                padding: 8,
                bordered: true,
                children: [
                    { type: "text", text: item.author, size: 12, weight: 700, color: "text" },
                    { type: "text", text: item.content.slice(0, 180), size: 12, color: "muted" },
                ],
            });
        }
    }

    return { type: "stack", gap: 10, children };
}

function handleAction(action: string, value?: string): void {
    if (action === "clearLog") {
        saveLog([]);
        return;
    }
    const entries = loadEntries();
    if (action === "add") {
        const entry: KeywordEntry = {
            id: makeId(),
            regex: "",
            ignoreCase: false,
            ignoreBots: settings.store.ignoreBots,
            whitelist: [],
            blacklist: [],
            listPriority: "BlackList",
        };
        entries.push(entry);
        expanded.add(entry.id);
        saveEntries(entries);
        return;
    }
    if (action.startsWith("toggle:")) {
        const id = action.slice("toggle:".length);
        if (expanded.has(id)) expanded.delete(id);
        else expanded.add(id);
        return;
    }
    const [op, idxRaw] = action.split(":");
    const idx = Number(idxRaw);
    if (!Number.isInteger(idx) || idx < 0 || idx >= entries.length) return;
    const entry = entries[idx];

    if (op === "delete") {
        expanded.delete(entry.id);
        entries.splice(idx, 1);
    } else if (op === "regex") {
        entry.regex = value ?? "";
    } else if (op === "whitelist") {
        entry.whitelist = (value ?? "").split(",").map(s => s.trim()).filter(Boolean);
    } else if (op === "blacklist") {
        entry.blacklist = (value ?? "").split(",").map(s => s.trim()).filter(Boolean);
    } else if (op === "priority") {
        entry.listPriority = value === "Whitelist" ? "Whitelist" : "BlackList";
    } else if (op === "ignoreCase") {
        entry.ignoreCase = value === "true";
    } else if (op === "ignoreBots") {
        entry.ignoreBots = value === "true";
    }
    saveEntries(entries);
}

const settings = definePluginSettings({
    ignoreBots: {
        type: OptionType.BOOLEAN,
        description: "Ignore messages from bots",
        default: true,
    },
    amountToKeep: {
        type: OptionType.NUMBER,
        description: "Amount of messages to keep in the log",
        default: 50,
    },
    keywords: {
        type: OptionType.COMPONENT,
        description: "Manage keywords",
        render: () => renderKeywordsUi(),
        onAction: (action, value) => handleAction(action, value),
    },
});

definePlugin({
    name: "KeywordNotify",
    description: "Sends a notification if a given message matches certain keywords or regexes",
    authors: [
        { name: "camila314", id: "738592270617542716" },
        { name: "x3rt", id: "131602100332396544" },
        { name: "benjas333", id: "456577284464443394" },
    ],
    tags: ["Chat", "Notifications"],
    settings,

    stop() {
        selfId = null;
        channelGuilds.clear();
    },

    gateway: {
        READY(data: { user?: { id?: string }; guilds?: { id?: string; channels?: { id?: string }[] }[] }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (typeof g?.id !== "string" || !Array.isArray(g.channels)) continue;
                    for (const ch of g.channels) {
                        if (typeof ch?.id === "string") channelGuilds.set(ch.id, g.id);
                    }
                }
            }
        },
        GUILD_CREATE(data: { id?: string; channels?: { id?: string }[] }) {
            if (typeof data?.id !== "string" || !Array.isArray(data.channels)) return;
            for (const ch of data.channels) {
                if (typeof ch?.id === "string") channelGuilds.set(ch.id, data.id);
            }
        },
        CHANNEL_CREATE(ch: { id?: string; guild_id?: string }) {
            if (typeof ch?.id === "string" && typeof ch.guild_id === "string") {
                channelGuilds.set(ch.id, ch.guild_id);
            }
        },
    },

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (!data || !matchesEntries(data)) return;
            if (selfId) {
                if (!Array.isArray(data.mentions)) data.mentions = [];
                if (!data.mentions.some((u: any) => u?.id === selfId)) {
                    data.mentions.push({ id: selfId });
                }
            }
            if (data.author?.id !== selfId) {
                const author = data.author?.global_name || data.author?.username || "Unknown";
                const content = typeof data.content === "string" ? data.content : "";
                const limit = Math.max(1, Number(settings.store.amountToKeep) || 50);
                const logs = loadLog();
                if (!logs.some(l => l.id === data.id)) {
                    logs.unshift({
                        id: String(data.id ?? Date.now()),
                        author,
                        content,
                        channelId: String(data.channel_id ?? ""),
                        timestamp: String(data.timestamp ?? new Date().toISOString()),
                    });
                    if (logs.length > limit) logs.length = limit;
                    saveLog(logs);
                }
                native.showToast?.(`Keyword match from ${author}: ${content.slice(0, 120)}`);
            }
            return data;
        },
    },
});
