const { OptionType, definePlugin, definePluginSettings, stores, messages, styles, ui, native } = equicord;

const EPHEMERAL = 64;
const VENBOT_USER_ID = "1017176847865352332";
const EQUIBOT_USER_ID = "1243063117852835941";
const VC_SUPPORT_CATEGORY_ID = "1108135649699180705";
const SUPPORT_CHANNEL_ID = "1297590739911573585";
const MAX_CACHE = 2000;

const TEXT_DELETE_CSS = `.messagelogger-deleted, .messagelogger-deleted * { color: var(--status-danger, #f23f42) !important; }`;
const OVERLAY_DELETE_CSS = `.messagelogger-deleted { background-color: rgba(242, 63, 66, 0.14) !important; }`;

let removeStyle: (() => void) | null = null;
const cleanups: (() => void)[] = [];

function applyDeleteStyle(): void {
    removeStyle?.();
    removeStyle = styles.register(
        "ml-delete-style",
        settings.store.deleteStyle === "overlay" ? OVERLAY_DELETE_CSS : TEXT_DELETE_CSS,
    );
}

const settings = definePluginSettings({
    deleteStyle: {
        type: OptionType.SELECT,
        description: "The style of deleted messages",
        default: "text",
        options: [
            { label: "Red text", value: "text", default: true },
            { label: "Red overlay", value: "overlay" },
        ],
        onChange: () => applyDeleteStyle(),
    },
    logDeletes: {
        type: OptionType.BOOLEAN,
        description: "Whether to log deleted messages",
        default: true,
    },
    collapseDeleted: {
        type: OptionType.BOOLEAN,
        description: "Whether to collapse deleted messages, similar to blocked messages",
        default: false,
        restartNeeded: true,
    },
    logEdits: {
        type: OptionType.BOOLEAN,
        description: "Whether to log edited messages",
        default: true,
    },
    logDeletedAttachments: {
        type: OptionType.BOOLEAN,
        description: "Whether to log deleted attachments",
        default: true,
        restartNeeded: true,
    },
    inlineEdits: {
        type: OptionType.BOOLEAN,
        description: "Whether to display edit history as part of message content",
        default: true,
    },
    ignoreBots: {
        type: OptionType.BOOLEAN,
        description: "Whether to ignore messages by bots",
        default: true,
    },
    ignoreSelf: {
        type: OptionType.BOOLEAN,
        description: "Whether to ignore messages by yourself",
        default: false,
    },
    ignoreSelfEdits: {
        type: OptionType.BOOLEAN,
        description: "Whether to ignore edits by yourself",
        default: false,
    },
    ignoreUsers: {
        type: OptionType.STRING,
        description: "Comma-separated list of user IDs to ignore",
        default: "",
    },
    ignoreChannels: {
        type: OptionType.STRING,
        description: "Comma-separated list of channel IDs to ignore",
        default: "",
    },
    ignoreGuilds: {
        type: OptionType.STRING,
        description: "Comma-separated list of guild IDs to ignore",
        default: "",
    },
    showEditDiffs: {
        type: OptionType.BOOLEAN,
        description: "Show visual differences between edited message versions",
        default: false,
        onChange: (value: boolean) => {
            if (!value && settings.store.separatedDiffs) {
                settings.store.separatedDiffs = false;
            }
        },
    },
    separatedDiffs: {
        type: OptionType.BOOLEAN,
        description: "Separate addition and removals in diffs for a more readable differential",
        default: false,
    },
});

interface EditEntry {
    content: string;
    timestamp: number;
}

interface CachedMessage {
    id: string;
    channelId: string;
    guildId?: string;
    authorId?: string;
    authorBot: boolean;
    flags: number;
    content: string;
    deleted: boolean;
    history: EditEntry[];
    attachments: any[];
    deletedAttachmentIds: Set<string>;
}

interface ChannelMeta {
    guildId?: string;
    parentId?: string;
}

let selfId: string | null = null;
const cache = new Map<string, CachedMessage>();
const nonces = new Map<string, string>();
const channels = new Map<string, ChannelMeta>();
const disabledDiffMessages = new Set<string>();

function hasId(list: string, id: string | undefined): boolean {
    if (!list || !id) return false;
    return list.split(",").some(item => item.trim() === id);
}

function getSelfId(): string | null {
    return selfId ?? (typeof stores.me()?.id === "string" ? stores.me()!.id : null);
}

function recordChannel(ch: Record<string, any>, guildId?: string): void {
    if (!ch || typeof ch.id !== "string") return;
    channels.set(ch.id, {
        guildId: typeof ch.guild_id === "string" ? ch.guild_id : guildId,
        parentId: typeof ch.parent_id === "string" ? ch.parent_id : undefined,
    });
}

function getChannelMeta(channelId: string): ChannelMeta {
    const cached = channels.get(channelId);
    if (cached) return cached;
    const ch = stores.channel(channelId);
    return {
        guildId: typeof ch?.guild_id === "string" ? ch.guild_id : undefined,
        parentId: typeof ch?.parent_id === "string" ? ch.parent_id : undefined,
    };
}

function putCached(msg: CachedMessage): void {
    if (!cache.has(msg.id) && cache.size >= MAX_CACHE) {
        const oldest = cache.keys().next().value;
        if (oldest !== undefined) cache.delete(oldest);
    }
    cache.set(msg.id, msg);
}

function shouldIgnore(msg: { authorId?: string; authorBot?: boolean; channelId: string; guildId?: string; flags?: number }, isEdit: boolean): boolean {
    if (isEdit ? !settings.store.logEdits : !settings.store.logDeletes) return true;
    if (((msg.flags ?? 0) & EPHEMERAL) === EPHEMERAL) return true;
    if (settings.store.ignoreBots && msg.authorBot) return true;

    const myId = getSelfId();
    if (myId && settings.store.ignoreSelf && msg.authorId === myId) return true;
    if (myId && isEdit && settings.store.ignoreSelfEdits && msg.authorId === myId) return true;
    if (hasId(settings.store.ignoreUsers, msg.authorId)) return true;

    const meta = getChannelMeta(msg.channelId);
    const guildId = msg.guildId ?? meta.guildId;
    const parentId = meta.parentId;

    if (hasId(settings.store.ignoreChannels, msg.channelId)) return true;
    if (hasId(settings.store.ignoreChannels, parentId)) return true;
    if (hasId(settings.store.ignoreGuilds, guildId)) return true;
    if (msg.authorId === VENBOT_USER_ID && parentId === VC_SUPPORT_CATEGORY_ID) return true;
    if (msg.authorId === EQUIBOT_USER_ID && msg.channelId === SUPPORT_CHANNEL_ID) return true;

    return false;
}

interface DiffOp {
    type: "unchanged" | "removed" | "added";
    text: string;
}

function diffWords(oldText: string, newText: string): DiffOp[] {
    const oldTokens = oldText.split(/(\s+)/).filter(Boolean);
    const newTokens = newText.split(/(\s+)/).filter(Boolean);
    const n = oldTokens.length;
    const m = newTokens.length;

    if (n * m > 40_000) {
        const out: DiffOp[] = [];
        if (oldText) out.push({ type: "removed", text: oldText });
        if (newText) out.push({ type: "added", text: newText });
        return out;
    }

    const cols = m + 1;
    const dp = new Int32Array((n + 1) * cols);
    for (let i = 1; i <= n; i++) {
        for (let j = 1; j <= m; j++) {
            if (oldTokens[i - 1] === newTokens[j - 1]) {
                dp[i * cols + j] = dp[(i - 1) * cols + (j - 1)] + 1;
            } else {
                const up = dp[(i - 1) * cols + j];
                const left = dp[i * cols + (j - 1)];
                dp[i * cols + j] = up >= left ? up : left;
            }
        }
    }

    const rev: DiffOp[] = [];
    let i = n;
    let j = m;
    while (i > 0 || j > 0) {
        if (i > 0 && j > 0 && oldTokens[i - 1] === newTokens[j - 1]) {
            rev.push({ type: "unchanged", text: oldTokens[i - 1] });
            i--;
            j--;
        } else if (j > 0 && (i === 0 || dp[i * cols + (j - 1)] >= dp[(i - 1) * cols + j])) {
            rev.push({ type: "added", text: newTokens[j - 1] });
            j--;
        } else {
            rev.push({ type: "removed", text: oldTokens[i - 1] });
            i--;
        }
    }

    const merged: DiffOp[] = [];
    for (let k = rev.length - 1; k >= 0; k--) {
        const op = rev[k];
        const prev = merged[merged.length - 1];
        if (prev && prev.type === op.type) prev.text += op.text;
        else merged.push({ ...op });
    }
    return merged;
}

function formatDiffLine(oldText: string, newText: string, messageId?: string): string {
    if (!settings.store.showEditDiffs || (messageId && disabledDiffMessages.has(messageId))) {
        return `-# ~~${oldText}~~ (edited)`;
    }

    const parts = diffWords(oldText, newText);
    if (settings.store.separatedDiffs) {
        const removedView = parts
            .filter(p => p.type !== "added")
            .map(p => (p.type === "removed" && p.text.trim() ? `~~${p.text}~~` : p.text))
            .join("");
        return `-# [- ] ${removedView} (edited)`;
    }

    const inline = parts
        .map(p => {
            if (!p.text.trim()) return p.text;
            if (p.type === "removed") return `~~${p.text}~~`;
            if (p.type === "added") return `+${p.text}`;
            return p.text;
        })
        .join("");
    return `-# ${inline || `~~${oldText}~~`} (edited)`;
}

function buildInlineContent(entry: CachedMessage): string {
    if (!settings.store.inlineEdits || entry.history.length === 0) return entry.content;
    const historyLines = entry.history.map((h, idx) => {
        const nextContent = idx === entry.history.length - 1 ? entry.content : entry.history[idx + 1].content;
        return formatDiffLine(h.content, nextContent, entry.id);
    });
    return `${historyLines.join("\n")}\n${entry.content}`;
}

function doesHaveHistory(entry: CachedMessage | undefined): boolean {
    if (!entry) return false;
    return entry.deleted || entry.history.length > 0 || entry.deletedAttachmentIds.size > 0;
}

function clearMessageHistory(entry: CachedMessage): void {
    entry.history = [];
    entry.attachments = entry.attachments.filter(a => !entry.deletedAttachmentIds.has(String(a?.id ?? "")));
    entry.deletedAttachmentIds.clear();
    entry.deleted = false;
    messages.updateMessage(entry.channelId, entry.id, {
        content: entry.content,
        attachments: entry.attachments,
    });
}

function formatHistoryModalBody(entry: CachedMessage): string {
    const lines: string[] = [];
    if (entry.deleted) lines.push("[Deleted Message]");
    entry.history.forEach((h, i) => {
        lines.push(`Edit #${i + 1} (${new Date(h.timestamp).toLocaleTimeString()}): ${h.content}`);
    });
    lines.push(`Current: ${entry.content}`);
    if (entry.deletedAttachmentIds.size > 0) {
        lines.push(`Deleted attachments: ${entry.deletedAttachmentIds.size}`);
    }
    return lines.join("\n");
}

definePlugin({
    name: "MessageLogger",
    description: "Temporarily logs deleted and edited messages.",
    authors: [
        { name: "rushii", id: "295190422244950017" },
        { name: "V", id: "343383572805058560" },
        { name: "AutumnVN", id: "393694671383166998" },
        { name: "Nickyux", id: "427146305651998721" },
        { name: "Kyuuhachi", id: "236588665420251137" },
        { name: "sadan", id: "521819891141967883" },
        { name: "justjxke", id: "852558183087472640" },
        { name: "f3tch", id: "1016388460929626174" },
    ],
    tags: ["Chat", "Utility"],
    settings,

    start() {
        cache.clear();
        nonces.clear();
        channels.clear();
        disabledDiffMessages.clear();
        const me = stores.me();
        selfId = typeof me?.id === "string" ? me.id : null;
        applyDeleteStyle();

        const onClearChannel = (event: Equicord.UiClickEvent) => {
            if (!event.channelId && !event.userId) return;
            let cleared = 0;
            for (const entry of cache.values()) {
                const matchesChannel = Boolean(event.channelId && entry.channelId === event.channelId);
                const matchesUser = Boolean(!event.channelId && event.userId && entry.authorId === event.userId);
                if ((matchesChannel || matchesUser) && doesHaveHistory(entry)) {
                    clearMessageHistory(entry);
                    cleared++;
                }
            }
            native.showToast?.(
                cleared > 0 ? `Cleared message log for ${cleared} message(s).` : "No logged message history in this channel.",
                "info",
            );
        };

        cleanups.push(
            ui.messagePopover.add("ml-clear-history", {
                icon: "icons/PaperClock.svg",
                label: "Clear history",
                tooltip: "View or clear MessageLogger history",
                onClick(event) {
                    const entry = event.messageId ? cache.get(event.messageId) : undefined;
                    if (!doesHaveHistory(entry) || !entry) {
                        native.showToast?.("No logged edit or delete history for this message.", "info");
                        return;
                    }
                    ui.modals.confirm({
                        title: "Message History",
                        body: formatHistoryModalBody(entry),
                        confirmText: "Clear History",
                        onConfirm() {
                            clearMessageHistory(entry);
                            native.showToast?.("Cleared message history.", "success");
                        },
                    });
                },
            }),
            ui.contextMenus.add("message", {
                id: "ml-toggle-diff",
                icon: "icons/Eye.svg",
                label: "Toggle Diff View",
                onClick(event) {
                    if (!settings.store.showEditDiffs) {
                        native.showToast?.("Enable 'showEditDiffs' in MessageLogger settings to use diff view.", "info");
                        return;
                    }
                    const entry = event.messageId ? cache.get(event.messageId) : undefined;
                    if (!entry || entry.history.length === 0) {
                        native.showToast?.("This message has no logged edit history.", "info");
                        return;
                    }
                    if (disabledDiffMessages.has(entry.id)) {
                        disabledDiffMessages.delete(entry.id);
                        native.showToast?.("Enabled diff view for this message.", "info");
                    } else {
                        disabledDiffMessages.add(entry.id);
                        native.showToast?.("Disabled diff view for this message.", "info");
                    }
                    if (settings.store.inlineEdits) {
                        messages.updateMessage(entry.channelId, entry.id, { content: buildInlineContent(entry) });
                    }
                },
            }),
            ui.contextMenus.add("message", {
                id: "ml-remove-history",
                icon: "icons/PaperClock.svg",
                label: "Clear Message History",
                danger: true,
                onClick(event) {
                    const entry = event.messageId ? cache.get(event.messageId) : undefined;
                    if (!doesHaveHistory(entry) || !entry) {
                        native.showToast?.("This message has no logged history.", "info");
                        return;
                    }
                    clearMessageHistory(entry);
                    native.showToast?.("Cleared message history.", "success");
                },
            }),
            ui.contextMenus.add("channel-context", {
                id: "vc-ml-clear-channel",
                icon: "icons/Trash.svg",
                label: "Clear Message Log",
                danger: true,
                onClick: onClearChannel,
            }),
            ui.contextMenus.add("thread-context", {
                id: "vc-ml-clear-thread",
                icon: "icons/Trash.svg",
                label: "Clear Message Log",
                danger: true,
                onClick: onClearChannel,
            }),
            ui.contextMenus.add("user-context", {
                id: "vc-ml-clear-user",
                icon: "icons/Trash.svg",
                label: "Clear Message Log",
                danger: true,
                onClick: onClearChannel,
            }),
            ui.contextMenus.add("gdm-context", {
                id: "vc-ml-clear-gdm",
                icon: "icons/Trash.svg",
                label: "Clear Message Log",
                danger: true,
                onClick: onClearChannel,
            }),
        );
    },

    stop() {
        removeStyle?.();
        removeStyle = null;
        while (cleanups.length) cleanups.pop()?.();
        cache.clear();
        nonces.clear();
        channels.clear();
        disabledDiffMessages.clear();
        selfId = null;
    },

    gateway: {
        READY(data: { user?: { id?: string }; guilds?: { id?: string; channels?: Record<string, any>[] }[] }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (Array.isArray(g?.channels)) {
                        for (const ch of g.channels) recordChannel(ch, g.id);
                    }
                }
            }
        },
        GUILD_CREATE(g: { id?: string; channels?: Record<string, any>[] }) {
            if (Array.isArray(g?.channels)) {
                for (const ch of g.channels) recordChannel(ch, g.id);
            }
        },
        CHANNEL_CREATE(ch: Record<string, any>) {
            recordChannel(ch);
        },
    },

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (!data || typeof data.id !== "string" || typeof data.channel_id !== "string") return;

            let mutated = false;
            const myId = getSelfId();
            if (data.nonce && data.author?.id && data.author.id !== myId) {
                const nonceKey = `${data.channel_id}:${String(data.nonce)}`;
                const prevId = nonces.get(nonceKey);
                if (prevId && prevId !== data.id) {
                    delete data.nonce;
                    mutated = true;
                } else {
                    if (nonces.size >= MAX_CACHE) {
                        const first = nonces.keys().next().value;
                        if (first !== undefined) nonces.delete(first);
                    }
                    nonces.set(nonceKey, data.id);
                }
            }

            putCached({
                id: data.id,
                channelId: data.channel_id,
                guildId: typeof data.guild_id === "string" ? data.guild_id : undefined,
                authorId: typeof data.author?.id === "string" ? data.author.id : undefined,
                authorBot: Boolean(data.author?.bot),
                flags: Number(data.flags) || 0,
                content: typeof data.content === "string" ? data.content : "",
                deleted: false,
                history: [],
                attachments: Array.isArray(data.attachments) ? data.attachments.slice() : [],
                deletedAttachmentIds: new Set(),
            });

            if (mutated) return data;
        },

        MESSAGE_UPDATE(data: Record<string, any>) {
            if (!data || typeof data.id !== "string") return;
            let prev = cache.get(data.id);
            if (!prev && typeof data.channel_id === "string") {
                const fromStore = stores.message(data.channel_id, data.id);
                if (fromStore) {
                    prev = {
                        id: data.id,
                        channelId: data.channel_id,
                        guildId: typeof fromStore.guild_id === "string" ? fromStore.guild_id : undefined,
                        authorId: typeof fromStore.author?.id === "string" ? fromStore.author.id : undefined,
                        authorBot: Boolean(fromStore.author?.bot),
                        flags: Number(fromStore.flags) || 0,
                        content: typeof fromStore.content === "string" ? fromStore.content : "",
                        deleted: false,
                        history: [],
                        attachments: Array.isArray(fromStore.attachments) ? fromStore.attachments.slice() : [],
                        deletedAttachmentIds: new Set(),
                    };
                    putCached(prev);
                }
            }
            if (!prev) return;

            const ignore = shouldIgnore(prev, true);
            let mutated = false;

            if (!ignore && typeof data.content === "string" && data.content !== prev.content) {
                const ts = typeof data.edited_timestamp === "string" ? Date.parse(data.edited_timestamp) : Date.now();
                prev.history.push({ content: prev.content, timestamp: Number.isFinite(ts) ? ts : Date.now() });
                prev.content = data.content;
                if (settings.store.inlineEdits) {
                    data.content = buildInlineContent(prev);
                    mutated = true;
                }
            }

            if (!ignore && settings.store.logDeletedAttachments && Array.isArray(data.attachments) && prev.attachments.length > 0) {
                const currentIds = new Set(data.attachments.map((a: any) => a?.id));
                const missing = prev.attachments.filter(a => a && !currentIds.has(a.id));
                if (missing.length > 0) {
                    for (const a of missing) {
                        if (a?.id) prev.deletedAttachmentIds.add(String(a.id));
                    }
                    data.attachments = [...missing, ...data.attachments];
                    mutated = true;
                }
                prev.attachments = data.attachments.slice();
            }

            if (mutated) return data;
        },

        MESSAGE_DELETE(data: { id?: string; channel_id?: string; guild_id?: string }) {
            if (!data || typeof data.id !== "string" || typeof data.channel_id !== "string") return;
            const prev = cache.get(data.id) ?? {
                id: data.id,
                channelId: data.channel_id,
                guildId: data.guild_id,
                authorId: undefined,
                authorBot: false,
                flags: 0,
                content: "",
                deleted: false,
                history: [],
                attachments: [],
                deletedAttachmentIds: new Set<string>(),
            };
            if (!shouldIgnore(prev, false)) {
                prev.deleted = true;
                for (const a of prev.attachments) {
                    if (a?.id) prev.deletedAttachmentIds.add(String(a.id));
                }
                putCached(prev);
                return false;
            }
            cache.delete(data.id);
        },

        MESSAGE_DELETE_BULK(data: { ids?: string[]; channel_id?: string; guild_id?: string }) {
            if (!data || !Array.isArray(data.ids) || typeof data.channel_id !== "string") return;
            const remaining: string[] = [];
            let kept = 0;
            for (const id of data.ids) {
                const prev = cache.get(id) ?? {
                    id,
                    channelId: data.channel_id,
                    guildId: data.guild_id,
                    authorId: undefined,
                    authorBot: false,
                    flags: 0,
                    content: "",
                    deleted: false,
                    history: [],
                    attachments: [],
                    deletedAttachmentIds: new Set<string>(),
                };
                if (!shouldIgnore(prev, false)) {
                    prev.deleted = true;
                    for (const a of prev.attachments) {
                        if (a?.id) prev.deletedAttachmentIds.add(String(a.id));
                    }
                    putCached(prev);
                    kept++;
                } else {
                    remaining.push(id);
                    cache.delete(id);
                }
            }
            if (kept === 0) return;
            if (remaining.length === 0) return false;
            data.ids = remaining;
            return data;
        },
    },
});
