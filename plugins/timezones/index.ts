import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages, native } = equicord;

const STORE_KEY = "timezones-local-map";
let localZones: Record<string, string> = {};
let databaseZones: Record<string, { timezone?: string | null; }> = {};
let loadedDatabase = "";
let pendingDatabase: Promise<void> | undefined;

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
    },
    useDatabase: {
        type: OptionType.BOOLEAN,
        description: "Enable database for getting user timezones",
        default: true,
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
        default: "https://timezone.creations.works",
    },
    databaseUrlPermission: {
        type: OptionType.COMPONENT,
        description: "Timezone database notice",
        render(): Equicord.UiNode {
            return {
                type: "notice",
                color: "info",
                text: `Timezone database URL: ${settings.store.databaseUrl || "https://timezone.creations.works"}`,
            };
        },
    },
    setDatabaseTimezone: {
        description: "Set your local timezone override",
        type: OptionType.COMPONENT,
        render(): Equicord.UiNode {
            const meId = stores.me()?.id || "self";
            return {
                type: "row",
                gap: 8,
                children: [
                    { type: "text", text: `Local timezone: ${localZones[meId] || "not set"}`, color: "muted" },
                    { type: "button", id: "set-utc", label: "Set UTC", variant: "primary", action: "set-utc" },
                ],
            };
        },
        onAction(action: string) {
            if (action === "set-utc") {
                const meId = stores.me()?.id || "self";
                localZones[meId] = "UTC";
                void dataStore.set(STORE_KEY, localZones);
                native.showToast?.("Timezones: set local timezone to UTC");
            }
        },
    },
    resetDatabaseTimezone: {
        description: "Reset your local timezone override",
        type: OptionType.COMPONENT,
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "reset-tz",
                label: "Reset Local Timezone",
                variant: "danger",
                action: "reset-tz",
            };
        },
        onAction(action: string) {
            if (action === "reset-tz") {
                const meId = stores.me()?.id || "self";
                delete localZones[meId];
                void dataStore.set(STORE_KEY, localZones);
                native.showToast?.("Timezones: reset your stored timezone");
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

function formatTimeForZone(tz: string, date = new Date()): string | null {
    try {
        const fmt = new Intl.DateTimeFormat("en-US", {
            timeZone: tz,
            hour: "2-digit",
            minute: "2-digit",
            hour12: !settings.store.twentyFourHourFormat,
        });
        const formatted = fmt.format(date);
        if (!settings.store.showTimezoneInfo) return formatted;
        return tz === getSystemTimezone() && !settings.store.showLocalTimezone
            ? `${formatted} (local)`
            : `${formatted} (${tz})`;
    } catch {
        return null;
    }
}

function getSystemTimezone(): string {
    try {
        return Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
    } catch {
        return "UTC";
    }
}

async function loadDatabaseZones(): Promise<void> {
    const root = settings.store.databaseUrl.replace(/\/+$/, "");
    if (!settings.store.useDatabase || loadedDatabase === root) return;
    if (pendingDatabase) return pendingDatabase;
    pendingDatabase = (async () => {
        try {
            const response = await fetch(`${root}/list`, { headers: { Accept: "application/json" } });
            if (!response.ok) throw new Error(`Timezone database HTTP ${response.status}`);
            databaseZones = await response.json<typeof databaseZones>();
            loadedDatabase = root;
        } catch (error) {
            equicord.log.warn("Could not refresh timezone database", error);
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
        const remote = loadedDatabase === settings.store.databaseUrl.replace(/\/+$/, "")
            ? databaseZones?.[userId]?.timezone
            : undefined;
        if (typeof remote === "string" && formatTimeForZone(remote)) return remote;
    }
    return local || (userId === me ? getSystemTimezone() : null);
}

const cleanups: (() => void)[] = [];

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
        const saved = await dataStore.get<Record<string, string>>(STORE_KEY);
        if (saved && typeof saved === "object") localZones = { ...saved };
        cleanups.push(
            ui.contextMenus.add("user-context", {
                icon: "icons/Clock.svg",
                id: "vc-set-timezone",
                label: "Set Timezone",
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
                                void dataStore.set(STORE_KEY, localZones);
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
                                void dataStore.set(STORE_KEY, localZones);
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
                            void dataStore.set(STORE_KEY, localZones);
                            native.showToast?.(`Timezones: set ${displayName} to ${sysTz}.`, "success");
                        },
                    });
                },
            }),
        );
        if (settings.store.showMessageHeaderTime) {
            cleanups.push(ui.messageDecorations.add("timezones-header", {
                icon: "icons/Clock.svg",
                label: "Local Time",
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
            }));
        }
        if (settings.store.showProfileTime) {
            cleanups.push(ui.profileSections.add("timezones-profile", {
                icon: "icons/Clock.svg",
                label: "Local Time",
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
                                void dataStore.set(STORE_KEY, localZones);
                                native.showToast?.(`Timezones: set ${displayName} to ${sysTz}.`, "success");
                            },
                        });
                        return;
                    }
                    const formatted = formatTimeForZone(zone) || zone;
                    ui.modals.confirm({
                        title: `Local Time — ${displayName}`,
                        body: `Current time: ${formatted}\nTimezone: ${zone}\nFormat: ${settings.store.twentyFourHourFormat ? "24-hour" : "12-hour"}`,
                        confirmText: "Copy Local Time",
                        onConfirm() {
                            native.copyToClipboard?.(`${displayName}: ${formatted}`);
                            native.showToast?.(`Copied local time for ${displayName}.`, "success");
                        },
                    });
                },
            }));
        }
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "tz",
            description: "Get or set a user's local timezone (e.g. /tz 12345 America/New_York)",
            usage: "/tz [userId] [IANA_timezone|clear]",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                const zone = ctx.args[1];
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /tz <userId> [IANA_timezone|clear]");
                    return { cancel: true };
                }
                if (zone === "clear") {
                    delete localZones[userId];
                    void dataStore.set(STORE_KEY, localZones);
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
                    void dataStore.set(STORE_KEY, localZones);
                    messages.sendBotMessage(ctx.channelId, `Set timezone for ${userId} to ${zone} — local time: ${preview}`);
                    return { cancel: true };
                }
                const saved = localZones[userId];
                if (!saved) {
                    messages.sendBotMessage(ctx.channelId, `No local timezone stored for ${userId}.`);
                    return { cancel: true };
                }
                const formatted = formatTimeForZone(saved) || saved;
                messages.sendBotMessage(ctx.channelId, `Local time for ${userId}: ${formatted}`);
                return { cancel: true };
            },
        },
    ],
});
