const { OptionType, definePlugin, definePluginSettings, storage, native, messages, ui, stores, notifications, files, RestAPI } = equicord;

const LOGS_KEY = "loggedMessages";
const EPHEMERAL = 64;

const BLOCKED_EXTS = new Set([
    "com", "exe", "dll", "ocx", "ps1", "ps1xml", "ps2", "ps2xml", "psc1", "psc2",
    "msh", "msh1", "msh2", "mshxml", "msh1xml", "msh2xml", "js", "jse", "vbs", "vb",
    "vbe", "cmd", "bat", "hta", "inf", "reg", "pif", "scr", "cpl", "scf", "msc", "pol",
    "hlp", "chm", "ws", "wsf", "wsc", "wsh", "jar", "z", "bz2", "cab", "tar", "ace",
    "msi", "msp", "mst", "msu", "ppkg", "bak", "tmp", "ost", "pst", "pkg", "iso", "img",
    "vhd", "vhdx", "application", "lock", "lck", "sln", "cs", "csproj", "resx", "config",
    "resources", "pdb", "manifest", "doc", "dot", "wbk", "xls", "xlt", "xlm", "xla",
    "ppt", "pot", "pps", "ade", "adp", "mdb", "cdb", "mda", "mdn", "mdt", "mdf", "mde",
    "ldb", "wps", "xlsb", "xlam", "xll", "xlw", "accda", "accdb",
]);

type LoggedEntry = {
    id: string;
    channelId: string;
    guildId?: string;
    authorId?: string;
    author: string;
    content: string;
    kind: "deleted" | "edited";
    ghostPing?: boolean;
    at: number;
};

interface CachedMsg {
    channelId: string;
    guildId?: string;
    authorId?: string;
    author: string;
    bot: boolean;
    webhookId?: string;
    flags: number;
    content: string;
    mentionsMe: boolean;
}

const recentCache = new Map<string, CachedMsg>();
const cleanups: (() => void)[] = [];
let didClearOnStartup = false;

function parseIdSet(raw: string): Set<string> {
    const out = new Set<string>();
    for (const part of String(raw || "").split(",")) {
        const s = part.trim();
        if (s) out.add(s);
    }
    return out;
}

function toggleListId(listType: "blacklistedIds" | "whitelistedIds", id: string): "added" | "removed" {
    const opposite = listType === "blacklistedIds" ? "whitelistedIds" : "blacklistedIds";
    const items = [...parseIdSet(settings.store[listType])];
    const oppItems = [...parseIdSet(settings.store[opposite])];

    const idx = items.indexOf(id);
    if (idx !== -1) {
        items.splice(idx, 1);
        settings.store[listType] = items.join(",");
        return "removed";
    }

    const oppIdx = oppItems.indexOf(id);
    if (oppIdx !== -1) {
        oppItems.splice(oppIdx, 1);
        settings.store[opposite] = oppItems.join(",");
    }
    items.push(id);
    settings.store[listType] = items.join(",");
    return "added";
}

function getLogs(): LoggedEntry[] {
    const arr = storage.get<LoggedEntry[]>(LOGS_KEY, []);
    return Array.isArray(arr) ? arr : [];
}

function saveLogs(logs: LoggedEntry[]): void {
    const limit = Number(settings.store.messageLimit) || 0;
    let next = logs;

    const cleanupMins = Number(settings.store.timeBasedCleanupMinutes) || 0;
    if (cleanupMins > 0) {
        const cutoff = Date.now() - cleanupMins * 60_000;
        next = next.filter(e => !e.guildId || e.at >= cutoff);
    }

    if (limit > 0 && next.length > limit) {
        next = next.slice(-limit);
    }
    storage.set(LOGS_KEY, next as Equicord.Json);
}

function appendLog(entry: LoggedEntry): void {
    if (!settings.store.saveMessages) return;
    const logs = getLogs();
    logs.push(entry);
    saveLogs(logs);
}

function doesMentionMe(data: Record<string, any>): boolean {
    const myId = stores.me()?.id;
    if (!myId) return false;
    if (data?.author?.id === myId) return false;
    if (data?.mention_everyone) return true;
    if (Array.isArray(data?.mentions) && data.mentions.some((u: any) => String(u?.id ?? u) === myId)) {
        return true;
    }
    const content = typeof data?.content === "string" ? data.content : "";
    return content.includes(`<@${myId}>`) || content.includes(`<@!${myId}>`);
}

function shouldIgnore(msg: CachedMsg, isGhostPing: boolean): boolean {
    if ((msg.flags & EPHEMERAL) === EPHEMERAL) return true;

    const myId = stores.me()?.id;
    if (settings.store.ignoreSelf && myId && msg.authorId === myId) return true;

    const ch = stores.channel(msg.channelId);
    const guildId = msg.guildId ?? (typeof ch?.guild_id === "string" ? ch.guild_id : undefined);
    const isDM = ch?.type === 1 || ch?.type === 3 || guildId === undefined;
    if (settings.store.alwaysLogDirectMessages && isDM && !parseIdSet(settings.store.blacklistedIds).has(msg.authorId ?? "")) {
        return false;
    }

    const whitelisted = parseIdSet(settings.store.whitelistedIds);
    const blacklisted = parseIdSet(settings.store.blacklistedIds);

    const isAuthorW = Boolean(msg.authorId && whitelisted.has(msg.authorId));
    const isAuthorB = Boolean(msg.authorId && blacklisted.has(msg.authorId));
    const isChannelW = whitelisted.has(msg.channelId);
    const isChannelB = blacklisted.has(msg.channelId);
    const isGuildW = Boolean(guildId && whitelisted.has(guildId));
    const isGuildB = Boolean(guildId && blacklisted.has(guildId));

    if (settings.store.ignoreBots && msg.bot && !isAuthorW) return true;
    if (settings.store.ignoreWebhooks && msg.webhookId && !isAuthorW) return true;
    if (isGhostPing) return false;

    if (isAuthorW) return false;
    if (isAuthorB) return true;
    if (isChannelW) return false;
    if (isChannelB) return true;
    if (isGuildW) return false;
    if (isGuildB) return true;

    if (!settings.store.cacheMessagesFromServers && guildId != null && !isGuildW) {
        return true;
    }

    return false;
}

function openLogsModal(filter?: { channelId?: string; userId?: string; guildId?: string }): void {
    const logs = getLogs();
    const filtered = filter
        ? logs.filter(e =>
            (!filter.channelId || e.channelId === filter.channelId)
            && (!filter.userId || e.authorId === filter.userId)
            && (!filter.guildId || e.guildId === filter.guildId),
        )
        : logs;
    const source = filtered.length > 0 ? filtered : (filter ? [] : logs);

    if (!source.length) {
        native.showToast?.("No deleted or edited messages logged for this scope.", "info");
        return;
    }

    const ordered = settings.store.sortNewest ? [...source].reverse() : source;
    const maxShow = Math.min(Math.max(Number(settings.store.messagesToDisplayAtOnceInLogs) || 25, 1), 50);
    const lines = ordered.slice(0, maxShow).map(e => {
        const ch = e.channelId ? stores.channel(e.channelId) : undefined;
        const guild = e.guildId ? stores.guild(e.guildId) : undefined;
        const where = settings.store.ShowWhereMessageIsFrom
            ? ` (${guild?.name ? `${guild.name} / ` : ""}${ch?.name ? `#${ch.name}` : `<#${e.channelId}>`})`
            : "";
        const tag = e.ghostPing ? "ghost-ping" : e.kind;
        return `[${tag}] ${e.author}${where}: ${e.content}`;
    });

    const title = filter
        ? `Message Logs (${source.length} matching / ${logs.length} total)`
        : `Message Logs (${logs.length} total)`;

    ui.modals.confirm({
        title,
        body: lines.join("\n"),
        confirmText: "Copy Logs JSON",
        onConfirm() {
            native.copyToClipboard?.(JSON.stringify(ordered, null, 2));
            native.showToast?.(`Copied ${ordered.length} log entries to clipboard.`, "success");
        },
    });
}

async function handleImportLogs(): Promise<void> {
    try {
        const raw = await files.pickJson();
        if (!raw) return;
        const parsed = JSON.parse(raw);
        const incoming: any[] = Array.isArray(parsed)
            ? parsed
            : Array.isArray(parsed?.messages)
                ? parsed.messages
                : [];
        if (!incoming.length) {
            native.showToast?.("No log entries found in selected JSON file.", "warning");
            return;
        }
        const existing = getLogs();
        const existingKeys = new Set(existing.map(e => `${e.id}:${e.kind}:${e.at}`));
        let imported = 0;
        for (const item of incoming) {
            const msg = item?.message ?? item;
            const id = String(msg?.id ?? item?.message_id ?? "");
            if (!id) continue;
            const entry: LoggedEntry = {
                id,
                channelId: String(msg?.channelId ?? msg?.channel_id ?? ""),
                guildId: msg?.guildId ?? msg?.guild_id,
                authorId: msg?.authorId ?? msg?.author?.id,
                author: typeof msg?.author === "string" ? msg.author : String(msg?.author?.username ?? "unknown"),
                content: String(msg?.content ?? ""),
                kind: msg?.kind === "edited" || item?.status === "EDITED" ? "edited" : "deleted",
                at: typeof msg?.at === "number" ? msg.at : Date.now(),
            };
            const key = `${entry.id}:${entry.kind}:${entry.at}`;
            if (!existingKeys.has(key)) {
                existing.push(entry);
                existingKeys.add(key);
                imported++;
            }
        }
        saveLogs(existing);
        native.showToast?.(`Imported ${imported} message log(s).`, "success");
    } catch {
        native.showToast?.("Failed to import logs: invalid JSON file.", "danger");
    }
}

async function handleExportLogs(): Promise<void> {
    const logs = getLogs();
    const payload = JSON.stringify(logs, null, 2);
    try {
        const saved = await files.saveJson("message-logger-logs.json", payload);
        if (saved) {
            native.showToast?.(`Exported ${logs.length} log(s) to JSON file.`, "success");
            return;
        }
    } catch {
        // Fallback to clipboard below
    }
    native.copyToClipboard?.(payload);
    native.showToast?.(`Copied ${logs.length} log(s) to clipboard.`, "info");
}

const settings = definePluginSettings({
    saveMessages: {
        default: true,
        type: OptionType.BOOLEAN,
        description: "Whether to save the deleted and edited messages.",
    },
    saveImages: {
        type: OptionType.BOOLEAN,
        description: "Save deleted attachments.",
        default: false,
    },
    sortNewest: {
        default: true,
        type: OptionType.BOOLEAN,
        description: "Sort logs by newest.",
    },
    cacheMessagesFromServers: {
        default: false,
        type: OptionType.BOOLEAN,
        description:
            "Usually message logger only logs from whitelisted ids and dms, enabling this would mean it would log messages from all servers as well. Note that this may cause the cache to exceed its limit, resulting in some messages being missed. If you are in a lot of servers, this may significantly increase the chances of messages being logged, which can result in a large message record and the inclusion of irrelevant messages.",
    },
    ignoreBots: {
        type: OptionType.BOOLEAN,
        description: "Whether to ignore messages by bots",
        default: false,
    },
    ignoreWebhooks: {
        type: OptionType.BOOLEAN,
        description: "Whether to ignore messages by webhooks",
        default: false,
    },
    ignoreSelf: {
        type: OptionType.BOOLEAN,
        description: "Whether to ignore messages by yourself",
        default: false,
    },
    ignoreMutedGuilds: {
        default: false,
        type: OptionType.BOOLEAN,
        description: "Messages in muted guilds will not be logged. Whitelisted users/channels in muted guilds will still be logged.",
    },
    ignoreMutedCategories: {
        default: false,
        type: OptionType.BOOLEAN,
        description: "Messages in channels belonging to muted categories will not be logged. Whitelisted users/channels in muted guilds will still be logged.",
    },
    ignoreMutedChannels: {
        default: false,
        type: OptionType.BOOLEAN,
        description: "Messages in muted channels will not be logged. Whitelisted users/channels in muted guilds will still be logged.",
    },
    alwaysLogDirectMessages: {
        default: true,
        type: OptionType.BOOLEAN,
        description: "Always log DMs",
    },
    alwaysLogCurrentChannel: {
        default: true,
        type: OptionType.BOOLEAN,
        description: "Always log current selected channel. Blacklisted channels/users will still be ignored.",
    },
    permanentlyRemoveLogByDefault: {
        default: false,
        type: OptionType.BOOLEAN,
        description: "Vencord's base MessageLogger remove log button wiil delete logs permanently",
    },
    hideMessageFromMessageLoggers: {
        default: false,
        type: OptionType.BOOLEAN,
        description: "When enabled, a context menu button will be added to messages to allow you to delete messages without them being logged by other loggers. Might not be safe, use at your own risk.",
    },
    ShowLogsButton: {
        default: true,
        type: OptionType.BOOLEAN,
        description: "Toggle to whenever show the toolbox or not",
        restartNeeded: true,
    },
    ShowWhereMessageIsFrom: {
        default: false,
        type: OptionType.BOOLEAN,
        description: "Show message channel/author name and server name",
    },
    messagesToDisplayAtOnceInLogs: {
        default: 100,
        type: OptionType.NUMBER,
        description: "Number of messages to display at once in logs & number of messages to load when loading more messages in logs.",
    },
    hideMessageFromMessageLoggersDeletedMessage: {
        default: "redacted eh",
        type: OptionType.STRING,
        description: "The message content to replace the message with when using the hide message from message loggers feature.",
    },
    messageLimit: {
        default: 200,
        type: OptionType.NUMBER,
        description: "Maximum number of messages to save. Older messages are deleted when the limit is reached. 0 means there is no limit",
    },
    attachmentSizeLimitInMegabytes: {
        default: 12,
        type: OptionType.NUMBER,
        description: "Maximum size of an attachment in megabytes to save. Attachments larger than this size will not be saved.",
    },
    attachmentFileExtensions: {
        default: "png,jpg,jpeg,gif,webp,mp4,webm,mp3,ogg,wav",
        type: OptionType.STRING,
        description: "Comma separated list of file extensions to save. Attachments with file extensions not in this list will not be saved.",
        onChange(value: string) {
            if (!value) return;
            const exts = value.split(",").map(ext => ext.trim().toLowerCase()).filter(Boolean);
            const invalid = exts.filter(ext => BLOCKED_EXTS.has(ext));
            if (invalid.length > 0) {
                const cleaned = exts.filter(ext => !BLOCKED_EXTS.has(ext)).join(",");
                settings.store.attachmentFileExtensions = cleaned;
                native.showToast?.(`Rejected blocked extensions: ${invalid.join(", ")}`, "warning");
            }
        },
    },
    cacheLimit: {
        default: 1000,
        type: OptionType.NUMBER,
        description: "Maximum number of messages to store in the cache. Older messages are deleted when the limit is reached. This helps reduce memory usage and improve performance. 0 means there is no limit",
    },
    timeBasedCleanupMinutes: {
        default: 0,
        type: OptionType.NUMBER,
        description: "Automatically remove messages from servers that are older than this many minutes. Set to 0 to disable time-based cleanup.",
    },
    preserveCurrentChannel: {
        default: true,
        type: OptionType.BOOLEAN,
        description: "When enabled, messages in your currently selected channel are not affected by time-based cleanup.",
    },
    whitelistedIds: {
        default: "",
        type: OptionType.STRING,
        description: "Server, channel, or user IDs to always show in message log.",
    },
    blacklistedIds: {
        default: "",
        type: OptionType.STRING,
        description: "Server, channel, or user IDs to never show in message log.",
    },
    imageCacheDir: {
        type: OptionType.COMPONENT,
        description: "Select saved images directory",
        render(): Equicord.UiNode {
            return { type: "text", text: "Image cache stored in Equicord data directory.", size: 12, color: "muted" };
        },
    },
    logsDir: {
        type: OptionType.COMPONENT,
        description: "Select logs directory",
        render(): Equicord.UiNode {
            return { type: "text", text: "Message logs stored in Equicord plugin storage.", size: 12, color: "muted" };
        },
    },
    importLogs: {
        type: OptionType.COMPONENT,
        description: "Import Logs From File",
        render(): Equicord.UiNode {
            return { type: "button", id: "mle-import", label: "Import Logs", icon: "icons/Upload.svg", variant: "secondary", action: "import" };
        },
        onAction(action: string) {
            if (action === "import") void handleImportLogs();
        },
    },
    exportLogs: {
        type: OptionType.COMPONENT,
        description: "Export Logs From IndexedDB",
        render(): Equicord.UiNode {
            return { type: "button", id: "mle-export", label: "Export Logs", icon: "icons/Download.svg", variant: "secondary", action: "export" };
        },
        onAction(action: string) {
            if (action === "export") void handleExportLogs();
        },
    },
    clearLogsOnRestart: {
        type: OptionType.BOOLEAN,
        description: "Clear logs when Discord restarts.",
        default: false,
        restartNeeded: true,
    },
    openLogs: {
        type: OptionType.COMPONENT,
        description: "Open Logs",
        render(): Equicord.UiNode {
            return { type: "button", id: "mle-open", label: `Open Logs (${getLogs().length})`, icon: "icons/PaperClock.svg", variant: "primary", action: "open" };
        },
        onAction(action: string) {
            if (action === "open") openLogsModal();
        },
    },
    openImageCacheFolder: {
        type: OptionType.COMPONENT,
        description: "Opens the image cache directory",
        render(): Equicord.UiNode {
            return { type: "button", id: "mle-img-dir", label: "Open Image Cache Folder", icon: "icons/Folder.svg", variant: "secondary", action: "open-img-dir" };
        },
        onAction(action: string) {
            if (action === "open-img-dir") native.showToast?.("Image cache is managed in the Equicord data directory.", "info");
        },
    },
    clearLogs: {
        type: OptionType.COMPONENT,
        description: "Clear Logs",
        render(): Equicord.UiNode {
            return { type: "button", id: "mle-clear", label: "Clear Logs", icon: "icons/Trash.svg", variant: "danger", action: "clear" };
        },
        onAction(action: string) {
            if (action === "clear") {
                ui.modals.confirm({
                    title: "Clear Message Logs",
                    body: `Are you sure you want to permanently clear all ${getLogs().length} logged message(s)?`,
                    confirmText: "Clear Logs",
                    onConfirm() {
                        storage.set(LOGS_KEY, []);
                        recentCache.clear();
                        native.showToast?.("Cleared MessageLoggerEnhanced logs.", "success");
                    },
                });
            }
        },
    },
});

function handleDeleteId(id: string): void {
    const prev = recentCache.get(id);
    if (!prev) return;
    if (shouldIgnore(prev, prev.mentionsMe)) return;

    appendLog({
        id,
        channelId: prev.channelId,
        guildId: prev.guildId,
        authorId: prev.authorId,
        author: prev.author,
        content: prev.content,
        kind: "deleted",
        ...(prev.mentionsMe ? { ghostPing: true } : {}),
        at: Date.now(),
    });

    if (prev.mentionsMe) {
        notifications.show({
            title: "Ghost Ping Detected",
            body: `${prev.author} deleted a message mentioning you: ${prev.content || "(empty)"}`,
        });
    }
}

definePlugin({
    name: "MessageLoggerEnhanced",
    description: "Improves MessageLogger with edited message history, ghost ping detection and more",
    tags: ["Chat", "Servers"],
    authors: [
        { name: "Syncxv", id: "549244932213309442" },
        { name: "Key", id: "1230319937155760131" },
    ],
    settings,

    start() {
        if (settings.store.clearLogsOnRestart && !didClearOnStartup) {
            storage.set(LOGS_KEY, []);
            didClearOnStartup = true;
        }

        if (settings.store.ShowLogsButton) {
            cleanups.push(
                ui.headerBar.add("mle-logs", {
                    icon: "icons/PaperClock.svg",
                    label: "Message Logs",
                    tooltip: "Open Message Logs",
                    onClick(event) {
                        const logs = getLogs();
                        const hasChannelLogs = Boolean(event.channelId && logs.some(e => e.channelId === event.channelId));
                        openLogsModal(hasChannelLogs && event.channelId ? { channelId: event.channelId } : undefined);
                    },
                }),
            );
        }

        cleanups.push(
            ui.contextMenus.add("channel-context", {
                id: "mle-open-channel-logs",
                icon: "icons/PaperClock.svg",
                label: "Open Logs For Channel",
                onClick(event) {
                    if (event.channelId) openLogsModal({ channelId: event.channelId });
                },
            }),
            ui.contextMenus.add("channel-context", {
                id: "mle-blacklist-channel",
                icon: "icons/Filter.svg",
                label: "Toggle Channel Blacklist (MessageLogger)",
                onClick(event) {
                    if (!event.channelId) return;
                    const res = toggleListId("blacklistedIds", event.channelId);
                    native.showToast?.(`Channel ${res === "added" ? "added to" : "removed from"} MessageLogger blacklist.`, "info");
                },
            }),
            ui.contextMenus.add("user-context", {
                id: "mle-open-user-logs",
                icon: "icons/PaperClock.svg",
                label: "Open Logs For User",
                onClick(event) {
                    if (event.userId) openLogsModal({ userId: event.userId });
                },
            }),
            ui.contextMenus.add("user-context", {
                id: "mle-whitelist-user",
                icon: "icons/ListView.svg",
                label: "Toggle User Whitelist (MessageLogger)",
                onClick(event) {
                    if (!event.userId) return;
                    const res = toggleListId("whitelistedIds", event.userId);
                    native.showToast?.(`User ${res === "added" ? "added to" : "removed from"} MessageLogger whitelist.`, "info");
                },
            }),
            ui.contextMenus.add("guild-context", {
                id: "mle-open-guild-logs",
                icon: "icons/PaperClock.svg",
                label: "Open Logs For Server",
                onClick(event) {
                    if (event.guildId) openLogsModal({ guildId: event.guildId });
                },
            }),
            ui.contextMenus.add("gdm-context", {
                id: "mle-open-gdm-logs",
                icon: "icons/PaperClock.svg",
                label: "Open Logs For Channel",
                onClick(event) {
                    if (event.channelId) openLogsModal({ channelId: event.channelId });
                },
            }),
            ui.contextMenus.add("message", {
                id: "mle-hide-from-loggers",
                icon: "icons/EyeSlash.svg",
                label: "Delete Message (Hide From Message Loggers)",
                danger: true,
                async onClick(event) {
                    if (!settings.store.hideMessageFromMessageLoggers) {
                        native.showToast?.("Enable 'hideMessageFromMessageLoggers' in MessageLoggerEnhanced settings first.", "warning");
                        return;
                    }
                    if (!event.channelId || !event.messageId) return;
                    try {
                        await RestAPI.del({ url: `/channels/${event.channelId}/messages/${event.messageId}` });
                        await RestAPI.post({
                            url: `/channels/${event.channelId}/messages`,
                            body: {
                                content: settings.store.hideMessageFromMessageLoggersDeletedMessage || "redacted eh",
                                tts: false,
                                nonce: event.messageId,
                            },
                        });
                        native.showToast?.("Deleted and replaced message via nonce.", "success");
                    } catch {
                        native.showToast?.("Failed to hide message from message loggers.", "danger");
                    }
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
        recentCache.clear();
    },

    gateway: {
        MESSAGE_CREATE(data: Record<string, any>) {
            const id = data?.id ? String(data.id) : "";
            if (!id) return;

            const guildId = typeof data.guild_id === "string" ? data.guild_id : undefined;
            const channelId = String(data.channel_id ?? "");
            const authorId = typeof data.author?.id === "string" ? data.author.id : undefined;

            if (!settings.store.cacheMessagesFromServers && guildId != null) {
                const whitelisted = parseIdSet(settings.store.whitelistedIds);
                const isWhitelisted = whitelisted.has(channelId)
                    || (authorId ? whitelisted.has(authorId) : false)
                    || whitelisted.has(guildId);
                if (!isWhitelisted && !doesMentionMe(data)) return;
            }

            if (settings.store.ignoreBots && data?.author?.bot) return;
            if (settings.store.ignoreWebhooks && data?.webhook_id) return;

            recentCache.set(id, {
                channelId,
                guildId,
                authorId,
                author: String(data.author?.username ?? data.author?.id ?? "unknown"),
                bot: Boolean(data.author?.bot),
                webhookId: typeof data.webhook_id === "string" ? data.webhook_id : undefined,
                flags: Number(data.flags) || 0,
                content: String(data.content ?? ""),
                mentionsMe: doesMentionMe(data),
            });

            const maxCache = Number(settings.store.cacheLimit) || 0;
            if (maxCache > 0 && recentCache.size > maxCache) {
                const firstKey = recentCache.keys().next().value;
                if (firstKey) recentCache.delete(firstKey);
            }
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            const id = data?.id ? String(data.id) : "";
            const prev = id ? recentCache.get(id) : undefined;
            if (!prev || typeof data?.content !== "string" || data.content === prev.content) return;
            if (shouldIgnore(prev, prev.mentionsMe)) return;

            appendLog({
                id,
                channelId: prev.channelId,
                guildId: prev.guildId,
                authorId: prev.authorId,
                author: prev.author,
                content: `${prev.content} -> ${data.content}`,
                kind: "edited",
                at: Date.now(),
            });
            prev.content = data.content;
        },
        MESSAGE_DELETE(data: Record<string, any>) {
            const id = data?.id ? String(data.id) : "";
            if (id) handleDeleteId(id);
        },
        MESSAGE_DELETE_BULK(data: { ids?: string[] }) {
            if (!Array.isArray(data?.ids)) return;
            for (const id of data.ids) {
                if (typeof id === "string") handleDeleteId(id);
            }
        },
    },

    commands: [
        {
            name: "mlelogs",
            description: "Show recent deleted and edited messages captured by MessageLoggerEnhanced",
            execute(ctx) {
                const logs = getLogs();
                const ordered = settings.store.sortNewest ? [...logs].reverse() : logs;
                const slice = ordered.slice(0, 10);
                if (!slice.length) {
                    messages.sendBotMessage(ctx.channelId, "No deleted or edited messages logged yet.");
                    return { cancel: true };
                }
                const lines = slice.map(e => `[${e.ghostPing ? "ghost-ping" : e.kind}] **${e.author}**: ${e.content}`);
                messages.sendBotMessage(ctx.channelId, `MessageLoggerEnhanced (${logs.length} total):\n${lines.join("\n")}`);
                return { cancel: true };
            },
        },
    ],
});
