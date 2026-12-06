const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages, native } = equicord;

const STORE_KEY = "timezones-local-map";
let localZones: Record<string, string> = {};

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
        description: "Set your timezone on the database",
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

function formatTimeForZone(tz: string): string | null {
    try {
        const fmt = new Intl.DateTimeFormat("en-US", {
            timeZone: tz,
            hour: "2-digit",
            minute: "2-digit",
            hour12: !settings.store.twentyFourHourFormat,
        });
        const formatted = fmt.format(new Date());
        return settings.store.showTimezoneInfo ? `${formatted} (${tz})` : formatted;
    } catch {
        return null;
    }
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
            ui.contextMenus.add("user-context", { id: "vc-set-timezone", label: "Set Timezone" }),
        );
        if (settings.store.showMessageHeaderTime) {
            cleanups.push(ui.messageDecorations.add("timezones-header", { label: "Local Time" }));
        }
        if (settings.store.showProfileTime) {
            cleanups.push(ui.profileSections.add("timezones-profile", { label: "Local Time" }));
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
