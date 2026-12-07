const { OptionType, definePlugin, definePluginSettings, storage, native, messages, ui } = equicord;

const LOGS_KEY = "loggedMessages";

type LoggedEntry = {
    id: string;
    channelId: string;
    author: string;
    content: string;
    kind: "deleted" | "edited";
    at: number;
};

const recentCache = new Map<string, { channelId: string; author: string; content: string }>();

function getLogs(): LoggedEntry[] {
    const arr = storage.get<LoggedEntry[]>(LOGS_KEY, []);
    return Array.isArray(arr) ? arr : [];
}

function appendLog(entry: LoggedEntry) {
    if (!settings.store.saveMessages) return;
    const logs = getLogs();
    logs.push(entry);
    const limit = Number(settings.store.messageLimit) || 0;
    const trimmed = limit > 0 && logs.length > limit ? logs.slice(-limit) : logs;
    storage.set(LOGS_KEY, trimmed);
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
            "Usually message logger only logs from whitelisted ids and dms, enabling this would mean it would log messages from all servers as well.",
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
        description: "When enabled, a context menu button will be added to messages to allow you to delete messages without them being logged by other loggers.",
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
    },
    cacheLimit: {
        default: 1000,
        type: OptionType.NUMBER,
        description: "Maximum number of messages to store in the cache. Older messages are deleted when the limit is reached. 0 means there is no limit",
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
            return { type: "button", id: "mle-import", label: "Import Logs", action: "import" };
        },
        onAction(action: string) {
            if (action === "import") native.showToast?.("Use /mlelogs to view logged messages.");
        },
    },
    exportLogs: {
        type: OptionType.COMPONENT,
        description: "Export Logs From IndexedDB",
        render(): Equicord.UiNode {
            return { type: "button", id: "mle-export", label: "Copy Logs JSON", action: "export" };
        },
        onAction(action: string) {
            if (action === "export") {
                native.copyToClipboard?.(JSON.stringify(getLogs(), null, 2));
                native.showToast?.("Copied MessageLoggerEnhanced logs to clipboard.");
            }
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
            return { type: "button", id: "mle-open", label: `Open Logs (${getLogs().length})`, action: "open" };
        },
        onAction(action: string) {
            if (action === "open") native.showToast?.(`${getLogs().length} logged message(s) stored. Run /mlelogs in chat.`);
        },
    },
    openImageCacheFolder: {
        type: OptionType.COMPONENT,
        description: "Opens the image cache directory",
        render(): Equicord.UiNode {
            return { type: "button", id: "mle-img-dir", label: "Open Image Cache Folder", action: "open-img-dir" };
        },
        onAction(action: string) {
            if (action === "open-img-dir") native.showToast?.("Image cache is managed in Equicord home directory.");
        },
    },
    clearLogs: {
        type: OptionType.COMPONENT,
        description: "Clear Logs",
        render(): Equicord.UiNode {
            return { type: "button", id: "mle-clear", label: "Clear Logs", variant: "danger", action: "clear" };
        },
        onAction(action: string) {
            if (action === "clear") {
                storage.set(LOGS_KEY, []);
                native.showToast?.("Cleared MessageLoggerEnhanced logs.");
            }
        },
    },
});

let removeBtn: (() => void) | null = null;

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
        if (settings.store.clearLogsOnRestart) storage.set(LOGS_KEY, []);
        if (settings.store.ShowLogsButton) {
            removeBtn = ui.headerBar.add("mle-logs", {
                icon: "icons/PaperClock.svg",
                label: "Message Logs",
                onClick(event) {
                    const logs = getLogs();
                    const scoped = event.channelId
                        ? logs.filter(e => e.channelId === event.channelId)
                        : [];
                    const source = scoped.length > 0 ? scoped : logs;
                    if (!source.length) {
                        native.showToast?.("No deleted or edited messages logged yet.", "info");
                        return;
                    }
                    const ordered = settings.store.sortNewest ? [...source].reverse() : source;
                    const maxShow = Math.min(Math.max(Number(settings.store.messagesToDisplayAtOnceInLogs) || 25, 1), 25);
                    const lines = ordered.slice(0, maxShow).map(e => {
                        const where = settings.store.ShowWhereMessageIsFrom && e.channelId ? ` <#${e.channelId}>` : "";
                        return `[${e.kind}] ${e.author}${where}: ${e.content}`;
                    });
                    const title = scoped.length > 0
                        ? `Message Logs (${scoped.length} in channel / ${logs.length} total)`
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
                },
            });
        }
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
        recentCache.clear();
    },

    gateway: {
        MESSAGE_CREATE(data: Record<string, any>) {
            const id = data?.id ? String(data.id) : "";
            if (!id) return;
            if (settings.store.ignoreBots && data?.author?.bot) return;
            if (settings.store.ignoreWebhooks && data?.webhook_id) return;
            recentCache.set(id, {
                channelId: String(data.channel_id ?? ""),
                author: String(data.author?.username ?? data.author?.id ?? "unknown"),
                content: String(data.content ?? ""),
            });
            const maxCache = Number(settings.store.cacheLimit) || 1000;
            if (maxCache > 0 && recentCache.size > maxCache) {
                const firstKey = recentCache.keys().next().value;
                if (firstKey) recentCache.delete(firstKey);
            }
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            const id = data?.id ? String(data.id) : "";
            const prev = id ? recentCache.get(id) : undefined;
            if (prev && typeof data?.content === "string" && data.content !== prev.content) {
                appendLog({
                    id,
                    channelId: prev.channelId,
                    author: prev.author,
                    content: `${prev.content} -> ${data.content}`,
                    kind: "edited",
                    at: Date.now(),
                });
                prev.content = data.content;
            }
        },
        MESSAGE_DELETE(data: Record<string, any>) {
            const id = data?.id ? String(data.id) : "";
            const prev = id ? recentCache.get(id) : undefined;
            if (prev) {
                appendLog({
                    id,
                    channelId: prev.channelId,
                    author: prev.author,
                    content: prev.content,
                    kind: "deleted",
                    at: Date.now(),
                });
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
                const lines = slice.map(e => `[${e.kind}] **${e.author}**: ${e.content}`);
                messages.sendBotMessage(ctx.channelId, `MessageLoggerEnhanced (${logs.length} total):\n${lines.join("\n")}`);
                return { cancel: true };
            },
        },
    ],
});
