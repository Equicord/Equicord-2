const { OptionType, definePlugin, definePluginSettings, RestAPI, storage, native } = equicord;

interface SavedSession {
    name: string;
    isNew: boolean;
}

interface AuthSession {
    id_hash: string;
    client_info?: { os?: string; platform?: string; location?: string };
}

const STORAGE_KEY = "savedSessions";
let pollTimer: number | null = null;

function loadSaved(): Record<string, SavedSession> {
    const raw = storage.get<unknown>(STORAGE_KEY, {});
    return raw && typeof raw === "object" && !Array.isArray(raw) ? (raw as Record<string, SavedSession>) : {};
}

function saveAll(map: Record<string, SavedSession>): void {
    storage.set(STORAGE_KEY, map as unknown as Equicord.Json);
}

async function checkNewSessions(): Promise<void> {
    try {
        const res = await RestAPI.get<{ user_sessions?: AuthSession[] }>({ url: "/auth/sessions" });
        const sessions = res.body?.user_sessions;
        if (!Array.isArray(sessions)) return;

        const saved = loadSaved();
        let changed = false;
        for (const s of sessions) {
            if (!s?.id_hash || saved[s.id_hash]) continue;
            saved[s.id_hash] = { name: "", isNew: true };
            changed = true;
            const info = s.client_info ?? {};
            native.showToast?.(
                `BetterSessions — New session: ${info.os ?? "Unknown OS"} · ${info.platform ?? "Unknown"} · ${info.location ?? "Unknown"}`,
            );
        }
        if (changed) saveAll(saved);
    } catch {
        // Ignore when signed out or offline.
    }
}

function scheduleCheck(): void {
    if (pollTimer !== null) {
        clearInterval(pollTimer);
        pollTimer = null;
    }
    if (!settings.store.backgroundCheck) return;
    const mins = Math.max(1, Number(settings.store.checkInterval) || 20);
    pollTimer = setInterval(() => {
        checkNewSessions();
    }, mins * 60_000);
}

const settings = definePluginSettings({
    backgroundCheck: {
        type: OptionType.BOOLEAN,
        description: "Check for new sessions in the background, and display notifications when they are detected",
        default: false,
        onChange: () => scheduleCheck(),
    },
    checkInterval: {
        description: "How often to check for new sessions in the background (if enabled), in minutes",
        type: OptionType.NUMBER,
        default: 20,
        onChange: () => scheduleCheck(),
    },
});

definePlugin({
    name: "BetterSessions",
    description: "Enhances the sessions (devices) menu. Allows you to view exact timestamps, give each session a custom name, and receive notifications about new sessions.",
    authors: [{ name: "amia", id: "142007603549962240" }],
    tags: ["Notifications", "Customisation", "Utility"],
    settings,

    start() {
        if (settings.store.backgroundCheck) {
            checkNewSessions();
            scheduleCheck();
        }
    },

    stop() {
        if (pollTimer !== null) {
            clearInterval(pollTimer);
            pollTimer = null;
        }
    },

    gateway: {
        READY() {
            if (settings.store.backgroundCheck) checkNewSessions();
        },
    },
});
