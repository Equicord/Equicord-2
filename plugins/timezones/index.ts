import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages, native, notifications } = equicord;

const STORE_KEY = "timezones-local-map";
const UPSTREAM_STORE_KEY = "vencord-timezones";
const DEFAULT_DB_URL = "https://timezone.creations.works";
const OAUTH_CLIENT_ID = "1377021506810417173";

let localZones: Record<string, string> = {};
let databaseZones: Record<string, { timezone?: string | null; }> = {};
let loadedDatabase = "";
let pendingDatabase: Promise<boolean> | undefined;
let customZoneInput = "";
let started = false;

let disposeUserContext: (() => void) | null = null;
let disposeMessageHeader: (() => void) | null = null;
let disposeProfileSection: (() => void) | null = null;

function getSystemTimezone(): string {
    try {
        return Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
    } catch {
        return "UTC";
    }
}

function getTimezoneAbbreviation(tz: string, date: Date): string {
    try {
        const parts = new Intl.DateTimeFormat("en-US", {
            timeZone: tz,
            timeZoneName: "short",
        }).formatToParts(date);
        return parts.find(p => p.type === "timeZoneName")?.value || "";
    } catch {
        return "";
    }
}

function formatTimeForZone(tz: string, date = new Date()): string | null {
    try {
        const fmt = new Intl.DateTimeFormat("en-US", {
            timeZone: tz,
            hour: "numeric",
            minute: "2-digit",
            hour12: !settings.store.twentyFourHourFormat,
        });
        const formatted = fmt.format(date);
        if (!settings.store.showTimezoneInfo) return formatted;
        const isLocal = tz === getSystemTimezone() && !settings.store.showLocalTimezone;
        if (isLocal) return `${formatted} (local)`;
        const abbr = getTimezoneAbbreviation(tz, date);
        return abbr && abbr !== tz ? `${formatted} ${abbr} (${tz})` : `${formatted} (${tz})`;
    } catch {
        return null;
    }
}

function formatLongTimeForZone(tz: string, date = new Date()): string | null {
    try {
        return new Intl.DateTimeFormat("en-US", {
            timeZone: tz,
            weekday: "long",
            year: "numeric",
            month: "long",
            day: "numeric",
            hour: "numeric",
            minute: "numeric",
            hour12: !settings.store.twentyFourHourFormat,
        }).format(date);
    } catch {
        return null;
    }
}

function getDatabaseRoot(): string {
    return (settings.store.databaseUrl || DEFAULT_DB_URL).replace(/\/+$/, "");
}

function getDatabaseOAuthUrl(): string {
    const redirectUri = `${getDatabaseRoot()}/auth/discord/callback`;
    return `https://discord.com/oauth2/authorize?client_id=${OAUTH_CLIENT_ID}&response_type=code&redirect_uri=${encodeURIComponent(redirectUri)}&scope=identify`;
}

async function persistLocalZones(): Promise<void> {
    await dataStore.set(STORE_KEY, localZones);
    await dataStore.set(UPSTREAM_STORE_KEY, localZones);
}

async function syncDatabaseSet(tz: string): Promise<boolean> {
    if (!settings.store.useDatabase) return false;
    try {
        const body = new URLSearchParams();
        body.append("timezone", tz);
        const res = await fetch(`${getDatabaseRoot()}/set`, {
            method: "POST",
            headers: {
                "Content-Type": "application/x-www-form-urlencoded",
                Accept: "application/json",
            },
            body: body.toString(),
        });
        return res.ok;
    } catch {
        return false;
    }
}

async function syncDatabaseDelete(): Promise<boolean> {
    if (!settings.store.useDatabase) return false;
    try {
        const res = await fetch(`${getDatabaseRoot()}/delete`, {
            method: "DELETE",
            headers: { Accept: "application/json" },
        });
        return res.ok;
    } catch {
        return false;
    }
}

async function loadDatabaseZones(force = false): Promise<boolean> {
    const root = getDatabaseRoot();
    if (!settings.store.useDatabase) return false;
    if (!force && loadedDatabase === root) return true;
    if (pendingDatabase) return pendingDatabase;
    pendingDatabase = (async () => {
        try {
            const response = await fetch(`${root}/list`, { headers: { Accept: "application/json" } });
            if (!response.ok) throw new Error(`Timezone database HTTP ${response.status}`);
            const data = await response.json<typeof databaseZones>();
            if (!started) return false;
            databaseZones = data && typeof data === "object" ? data : {};
            loadedDatabase = root;
            return true;
        } catch (error) {
            equicord.log.warn("Could not refresh timezone database", error);
            return false;
        } finally {
            pendingDatabase = undefined;
        }
    })();
    return pendingDatabase;
}

async function resolveEffectiveZone(userId: string): Promise<string | null> {
    const me = stores.me()?.id;
    if (userId === me && !settings.store.showOwnTimezone) return null;
    const local = localZones[userId];
    if (settings.store.useDatabase && (!local || settings.store.preferDatabaseOverLocal)) {
        await loadDatabaseZones();
        const remote = loadedDatabase === getDatabaseRoot()
            ? databaseZones?.[userId]?.timezone
            : undefined;
        if (typeof remote === "string" && formatTimeForZone(remote)) return remote;
    }
    return local || (userId === me ? getSystemTimezone() : null);
}

function syncMessageHeaderSlot(): void {
    disposeMessageHeader?.();
    disposeMessageHeader = null;
    if (!started || !settings.store.showMessageHeaderTime) return;
    disposeMessageHeader = ui.messageDecorations.add("timezones-header", {
        icon: "icons/Clock.svg",
        label: "Local Time",
        tooltip: "Show author's local time",
        async onClick(event) {
            const message = await getContextMessage(event);
            let userId = message?.author?.id;
            if (userId && userId === stores.me()?.id && settings.store.recipientTimezoneInDms && event.channelId) {
                const channel = stores.channel(event.channelId);
                if (channel?.type === 1) userId = channel.recipients?.[0]?.id ?? channel.recipient_ids?.[0] ?? userId;
            }
            if (!userId) {
                native.showToast?.("Timezones: could not determine message author.", "warning");
                return;
            }
            const user = stores.user(userId);
            const displayName = user?.global_name || user?.username || userId;
            const zone = await resolveEffectiveZone(userId);
            if (!zone) {
                native.showToast?.(`No timezone saved for ${displayName}. Use /tz ${userId} <IANA_zone>.`, "info");
                return;
            }
            const sentAt = typeof message?.timestamp === "string" ? new Date(message.timestamp) : new Date();
            const formatted = formatTimeForZone(zone, sentAt) || zone;
            native.showToast?.(`${displayName}: ${formatted}`, "info");
        },
    });
}

function syncProfileSlot(): void {
    disposeProfileSection?.();
    disposeProfileSection = null;
    if (!started || !settings.store.showProfileTime) return;
    disposeProfileSection = ui.profileSections.add("timezones-profile", {
        icon: "icons/Clock.svg",
        label: "Local Time",
        tooltip: "Show user's local time",
        async onClick(event) {
            const userId = event.userId;
            if (!userId) {
                native.showToast?.("Timezones: no user selected.", "warning");
                return;
            }
            const user = stores.user(userId);
            const displayName = user?.global_name || user?.username || userId;
            const zone = await resolveEffectiveZone(userId);
            if (!zone) {
                const sysTz = getSystemTimezone();
                ui.modals.confirm({
                    title: `Local Time — ${displayName}`,
                    body: `No timezone stored for ${displayName}.\nUse /tz ${userId} <IANA_zone> or set to ${sysTz}.`,
                    confirmText: `Set ${sysTz}`,
                    onConfirm() {
                        localZones[userId] = sysTz;
                        void persistLocalZones();
                        native.showToast?.(`Timezones: set ${displayName} to ${sysTz}.`, "success");
                    },
                });
                return;
            }
            const formatted = formatTimeForZone(zone) || zone;
            const longDate = formatLongTimeForZone(zone);
            const isLocal = zone === getSystemTimezone() && !settings.store.showLocalTimezone;
            const detailLine = longDate ? `\nFull date: ${longDate}${isLocal ? " (Your local timezone)" : ""}` : "";
            ui.modals.confirm({
                title: `Local Time — ${displayName}`,
                body: `Current time: ${formatted}${detailLine}\nTimezone: ${zone}\nFormat: ${settings.store.twentyFourHourFormat ? "24-hour" : "12-hour"}`,
                confirmText: "Copy Local Time",
                onConfirm() {
                    native.copyToClipboard?.(`${displayName}: ${formatted}`);
                    native.showToast?.(`Copied local time for ${displayName}.`, "success");
                },
            });
        },
    });
}

const settings = definePluginSettings({
    showOwnTimezone: {
        type: OptionType.BOOLEAN,
        description: "Show your own timezone in profiles and message headers",
        default: true,
    },
    twentyFourHourFormat: {
        type: OptionType.BOOLEAN,
        description: "Show time in 24h format",
        default: false,
    },
    showTimezoneInfo: {
        type: OptionType.BOOLEAN,
        description: "Show timezone info next to time",
        default: true,
    },
    showMessageHeaderTime: {
        type: OptionType.BOOLEAN,
        description: "Show time in message headers",
        default: true,
        onChange() {
            syncMessageHeaderSlot();
        },
    },
    recipientTimezoneInDms: {
        type: OptionType.BOOLEAN,
        description: "In DMs, show the recipient's timezone on your messages",
        default: false,
    },
    showProfileTime: {
        type: OptionType.BOOLEAN,
        description: "Show time in profiles",
        default: true,
        onChange() {
            syncProfileSlot();
        },
    },
    useDatabase: {
        type: OptionType.BOOLEAN,
        description: "Enable database for getting user timezones",
        default: true,
        onChange(enabled) {
            if (enabled && started) void loadDatabaseZones();
        },
    },
    preferDatabaseOverLocal: {
        type: OptionType.BOOLEAN,
        description: "Prefer database over local storage for timezones",
        default: true,
    },
    showLocalTimezone: {
        type: OptionType.BOOLEAN,
        description: "Show Local Timezone instead of just local",
        default: false,
    },
    databaseUrl: {
        type: OptionType.STRING,
        description: "Database URL for timezone storage",
        default: DEFAULT_DB_URL,
        onChange() {
            loadedDatabase = "";
            databaseZones = {};
            if (started && settings.store.useDatabase) void loadDatabaseZones(true);
        },
    },
    databaseUrlPermission: {
        type: OptionType.COMPONENT,
        description: "Timezone database notice",
        render(): Equicord.UiNode {
            return {
                type: "notice",
                color: "info",
                text: `Timezone database URL: ${settings.store.databaseUrl || DEFAULT_DB_URL}`,
            };
        },
    },
    setDatabaseTimezone: {
        description: "Set your timezone on the database",
        type: OptionType.COMPONENT,
        render(): Equicord.UiNode {
            const meId = stores.me()?.id || "self";
            const current = localZones[meId] || databaseZones[meId]?.timezone || "not set";
            return {
                type: "stack",
                gap: 8,
                children: [
                    { type: "text", text: `Current timezone: ${current}`, size: 12, color: "muted" },
                    {
                        type: "row",
                        gap: 8,
                        wrap: true,
                        children: [
                            {
                                type: "input",
                                id: "tz-input",
                                value: customZoneInput,
                                placeholder: `IANA timezone (e.g. ${getSystemTimezone()})`,
                                action: "tz-input",
                            },
                            { type: "button", id: "set-custom-tz", label: "Save Timezone", icon: "icons/Clock.svg", variant: "primary", size: "small", action: "set-custom" },
                            { type: "button", id: "set-system-tz", label: "Use System", variant: "secondary", size: "small", action: "set-system" },
                            { type: "button", id: "set-utc", label: "Set UTC", variant: "secondary", size: "small", action: "set-utc" },
                            { type: "button", id: "refresh-db", label: "Refresh Database", icon: "icons/Refresh.svg", variant: "secondary", size: "small", action: "refresh-db" },
                            { type: "button", id: "auth-db", label: "Authorize DB", icon: "icons/LinkExternalSmall.svg", variant: "secondary", size: "small", action: "auth-db" },
                        ],
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            const meId = stores.me()?.id || "self";
            if (action === "tz-input") {
                customZoneInput = value ?? "";
            } else if (action === "set-custom") {
                const tz = customZoneInput.trim();
                const preview = tz ? formatTimeForZone(tz) : null;
                if (!preview) {
                    native.showToast?.(`Invalid IANA timezone "${tz}". Example: America/New_York`, "critical");
                    return;
                }
                localZones[meId] = tz;
                databaseZones[meId] = { timezone: tz };
                void persistLocalZones();
                void syncDatabaseSet(tz);
                native.showToast?.(`Timezones: set timezone to ${tz} (${preview})`, "success");
            } else if (action === "set-system") {
                const sysTz = getSystemTimezone();
                localZones[meId] = sysTz;
                databaseZones[meId] = { timezone: sysTz };
                customZoneInput = sysTz;
                void persistLocalZones();
                void syncDatabaseSet(sysTz);
                native.showToast?.(`Timezones: set local timezone to ${sysTz}`, "success");
            } else if (action === "set-utc") {
                localZones[meId] = "UTC";
                databaseZones[meId] = { timezone: "UTC" };
                customZoneInput = "UTC";
                void persistLocalZones();
                void syncDatabaseSet("UTC");
                native.showToast?.("Timezones: set local timezone to UTC", "success");
            } else if (action === "refresh-db") {
                void loadDatabaseZones(true).then(ok => {
                    native.showToast?.(
                        ok ? "Timezones refreshed successfully!" : "Timezones failed to refresh!",
                        ok ? "success" : "critical",
                    );
                });
            } else if (action === "auth-db") {
                native.openExternal?.(getDatabaseOAuthUrl());
            }
        },
    },
    resetDatabaseTimezone: {
        description: "Reset your timezone on the database",
        type: OptionType.COMPONENT,
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "reset-tz",
                label: "Reset Database Timezone",
                variant: "danger",
                action: "reset-tz",
            };
        },
        onAction(action: string) {
            if (action === "reset-tz") {
                const meId = stores.me()?.id || "self";
                delete localZones[meId];
                delete databaseZones[meId];
                customZoneInput = "";
                void persistLocalZones();
                void syncDatabaseDelete();
                native.showToast?.("Timezones: reset your stored timezone", "info");
            }
        },
    },
    askedTimezone: {
        type: OptionType.BOOLEAN,
        description: "Whether the user has been asked to set their timezone",
        hidden: true,
        default: false,
    },
});

definePlugin({
    name: "Timezones",
    description: "Shows the local time of users in profiles and message headers",
    tags: ["Appearance", "Chat", "Utility"],
    authors: [
        { name: "Syncxv", id: "549244932213309442" },
        { name: "creations", id: "209830981060788225" },
    ],
    settings,

    async start() {
        started = true;
        const saved = (await dataStore.get<Record<string, string>>(STORE_KEY))
            ?? (await dataStore.get<Record<string, string>>(UPSTREAM_STORE_KEY));
        if (saved && typeof saved === "object") localZones = { ...saved };

        if (settings.store.useDatabase) {
            void loadDatabaseZones();
            if (!settings.store.askedTimezone) {
                notifications.show({
                    title: "Timezones",
                    body: "Want to save your timezone to the database? Configure it in Timezones settings or run /tz.",
                    noPersist: true,
                });
                settings.store.askedTimezone = true;
            }
        }

        disposeUserContext = ui.contextMenus.add("user-context", {
            icon: "icons/Clock.svg",
            id: "set-timezone",
            label: "Set Local Timezone",
            onClick(event) {
                const userId = event.userId;
                if (!userId) {
                    native.showToast?.("Timezones: no user selected.", "warning");
                    return;
                }
                const user = stores.user(userId);
                const displayName = user?.global_name || user?.username || userId;
                const clip = (native.readClipboard?.() || "").trim();
                const clipPreview = clip && !clip.includes(" ") ? formatTimeForZone(clip) : null;
                if (clipPreview) {
                    ui.modals.confirm({
                        title: `Set Timezone — ${displayName}`,
                        body: `Assign clipboard timezone "${clip}"?\nCurrent local time: ${clipPreview}`,
                        confirmText: `Set to ${clip}`,
                        onConfirm() {
                            localZones[userId] = clip;
                            void persistLocalZones();
                            native.showToast?.(`Timezones: set ${displayName} to ${clip} (${clipPreview}).`, "success");
                        },
                    });
                    return;
                }
                const existing = localZones[userId];
                if (existing) {
                    const formatted = formatTimeForZone(existing) || existing;
                    ui.modals.confirm({
                        title: `Timezone — ${displayName}`,
                        body: `Stored timezone: ${existing}\nLocal time: ${formatted}\n\nTip: copy an IANA timezone (e.g. America/New_York) or run /tz ${userId} <zone> to change it.`,
                        confirmText: "Clear Timezone",
                        onConfirm() {
                            delete localZones[userId];
                            void persistLocalZones();
                            native.showToast?.(`Timezones: cleared timezone for ${displayName}.`, "info");
                        },
                    });
                    return;
                }
                const sysTz = getSystemTimezone();
                const sysPreview = formatTimeForZone(sysTz) || sysTz;
                ui.modals.confirm({
                    title: `Set Timezone — ${displayName}`,
                    body: `No timezone saved for ${displayName}.\nSet to your system timezone (${sysTz} — ${sysPreview}), or use /tz ${userId} <IANA_zone>.`,
                    confirmText: `Set ${sysTz}`,
                    onConfirm() {
                        localZones[userId] = sysTz;
                        void persistLocalZones();
                        native.showToast?.(`Timezones: set ${displayName} to ${sysTz}.`, "success");
                    },
                });
            },
        });

        syncMessageHeaderSlot();
        syncProfileSlot();
    },

    stop() {
        started = false;
        disposeUserContext?.();
        disposeUserContext = null;
        disposeMessageHeader?.();
        disposeMessageHeader = null;
        disposeProfileSection?.();
        disposeProfileSection = null;
        databaseZones = {};
        loadedDatabase = "";
        pendingDatabase = undefined;
        customZoneInput = "";
    },

    commands: [
        {
            name: "tz",
            description: "Get or set a user's local timezone (e.g. /tz 12345 America/New_York)",
            usage: "/tz [userId|refresh] [IANA_timezone|clear]",
            execute(ctx) {
                if (ctx.args[0]?.toLowerCase() === "refresh") {
                    void loadDatabaseZones(true).then(ok => {
                        messages.sendBotMessage(
                            ctx.channelId,
                            ok ? "Timezones database refreshed successfully." : "Failed to refresh timezones database.",
                        );
                    });
                    return { cancel: true };
                }
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                const zone = ctx.args[1];
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /tz <userId> [IANA_timezone|clear]");
                    return { cancel: true };
                }
                if (zone === "clear") {
                    delete localZones[userId];
                    void persistLocalZones();
                    messages.sendBotMessage(ctx.channelId, `Cleared timezone for ${userId}.`);
                    return { cancel: true };
                }
                if (zone) {
                    const preview = formatTimeForZone(zone);
                    if (!preview) {
                        messages.sendBotMessage(ctx.channelId, `Invalid timezone "${zone}". Example: UTC, America/New_York, Europe/London`);
                        return { cancel: true };
                    }
                    localZones[userId] = zone;
                    void persistLocalZones();
                    messages.sendBotMessage(ctx.channelId, `Set timezone for ${userId} to ${zone} — local time: ${preview}`);
                    return { cancel: true };
                }
                const savedLocal = localZones[userId];
                if (savedLocal && (!settings.store.useDatabase || !settings.store.preferDatabaseOverLocal)) {
                    const formatted = formatTimeForZone(savedLocal) || savedLocal;
                    messages.sendBotMessage(ctx.channelId, `Local time for ${userId}: ${formatted}`);
                    return { cancel: true };
                }
                void resolveEffectiveZone(userId).then(resolved => {
                    if (!resolved) {
                        messages.sendBotMessage(ctx.channelId, `No timezone stored for ${userId}.`);
                        return;
                    }
                    const formatted = formatTimeForZone(resolved) || resolved;
                    messages.sendBotMessage(ctx.channelId, `Local time for ${userId}: ${formatted}`);
                });
                return { cancel: true };
            },
        },
    ],
});
