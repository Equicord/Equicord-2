const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages, native } = equicord;

const DEFAULT_BASE_URL = "https://decor.fieryflames.dev";
const DEFAULT_CDN_URL = "https://ugc.decor.fieryflames.dev";
const CACHE_KEY = "Decor_usersCache";
const AUTH_KEY = "decor-auth-tokens";
const DECORATION_FETCH_COOLDOWN = 1000 * 60 * 60 * 4; // 4 hours

interface DecorPreset {
    id: string;
    name: string;
    description: string | null;
    decorations: Array<{ hash: string; animated?: boolean; alt?: string | null }>;
}

let userDecorations: Record<string, string> = {};
const fetchedAt = new Map<string, number>();
const fetchQueue = new Set<string>();
let fetchTimer: number | undefined;
let removeSection: (() => void) | null = null;
let cdnUrl = DEFAULT_CDN_URL;
let presets: DecorPreset[] = [];
let selectedHash = "";
let authTokens: Record<string, string> = {};
let active = false;

function baseUrl(): string {
    return (settings.store.baseUrl || DEFAULT_BASE_URL).replace(/\/+$/, "");
}

function decorateUrl(hash: string): string {
    return `${cdnUrl}/${encodeURIComponent(hash)}.png`;
}

function getToken(): string {
    const meId = stores.me()?.id || "";
    return meId ? (authTokens[meId] || "") : "";
}

async function loadConfig(): Promise<void> {
    try {
        const response = await fetch(`${baseUrl()}/api/config`);
        if (!response.ok || !active) return;
        const config = await response.json<{ CDN_URL?: string }>();
        if (config.CDN_URL && /^https:\/\//i.test(config.CDN_URL)) {
            cdnUrl = config.CDN_URL.replace(/\/+$/, "");
        }
    } catch {
        // Retain the default CDN when offline.
    }
}

async function fetchDecorUsers(ids: string[]): Promise<void> {
    if (!ids.length) return;
    try {
        const res = await fetch(`${baseUrl()}/api/users?ids=${encodeURIComponent(JSON.stringify(ids))}`);
        if (!res.ok || !active) return;
        const map = await res.json<Record<string, string | null>>();
        if (map && typeof map === "object") {
            const now = Date.now();
            for (const uid of ids) {
                fetchedAt.set(uid, now);
                const hash = map[uid];
                if (typeof hash === "string" && hash) userDecorations[uid] = hash;
                else if (hash === null) delete userDecorations[uid];
            }
            await dataStore.set(CACHE_KEY, userDecorations);
        }
    } catch {
        // Offline / unreachable
    }
}

function queueUserFetch(userId: string, force = false): void {
    if (!userId || !active) return;
    const last = fetchedAt.get(userId);
    if (!force && last && Date.now() - last < DECORATION_FETCH_COOLDOWN) return;
    fetchQueue.add(userId);
    if (fetchTimer === undefined) {
        fetchTimer = setTimeout(() => {
            fetchTimer = undefined;
            const batch = [...fetchQueue];
            fetchQueue.clear();
            if (batch.length) void fetchDecorUsers(batch);
        }, 300);
    }
}

async function loadPresets(): Promise<void> {
    try {
        const res = await fetch(`${baseUrl()}/api/decorations/presets`);
        if (!res.ok || !active) {
            native.showToast?.("Failed to load Decor presets.", "warning");
            return;
        }
        const list = await res.json<DecorPreset[]>();
        if (Array.isArray(list)) {
            presets = list;
            if (!selectedHash && list[0]?.decorations?.[0]?.hash) {
                selectedHash = list[0].decorations[0].hash;
            }
            native.showToast?.(`Loaded ${list.length} Decor preset packs.`, "success");
        }
    } catch {
        native.showToast?.("Could not reach Decor API.", "danger");
    }
}

async function equipDecoration(hash: string | null): Promise<void> {
    const token = getToken();
    if (!token) {
        native.showToast?.("Set your Decor authorization token first to change your decoration.", "warning");
        return;
    }
    const boundary = `----EquicordDecor${Date.now().toString(36)}`;
    const body =
        `--${boundary}\r\n` +
        `Content-Disposition: form-data; name="hash"\r\n\r\n` +
        `${hash ?? "null"}\r\n` +
        `--${boundary}--\r\n`;
    try {
        const res = await fetch(`${baseUrl()}/api/users/@me/decoration`, {
            method: "PUT",
            headers: {
                Authorization: `Bearer ${token}`,
                "Content-Type": `multipart/form-data; boundary=${boundary}`,
            },
            body,
        });
        if (!res.ok) {
            native.showToast?.(`Decor update failed (${res.status}).`, "danger");
            return;
        }
        const meId = stores.me()?.id || "";
        if (meId) {
            if (hash) userDecorations[meId] = hash;
            else delete userDecorations[meId];
            await dataStore.set(CACHE_KEY, userDecorations);
        }
        native.showToast?.(hash ? "Decor avatar decoration updated." : "Decor avatar decoration removed.", "success");
    } catch {
        native.showToast?.("Failed to update Decor decoration.", "danger");
    }
}

async function inspectDecorForUser(userId: string): Promise<void> {
    const user = stores.user(userId);
    const displayName = user?.global_name || user?.username || userId;
    await fetchDecorUsers([userId]);
    if (!active) return;
    const hash = userDecorations[userId];
    if (!hash) {
        native.showToast?.(`No Decor avatar decoration found for ${displayName}.`, "info");
        return;
    }
    const cdn = decorateUrl(hash);
    native.copyToClipboard?.(cdn);
    native.showToast?.(`Copied Decor decoration URL for ${displayName}.`, "success");
    ui.modals.confirm({
        title: `Decor — ${displayName}`,
        body: `Avatar decoration hash: ${hash}\nCDN URL copied to clipboard:\n${cdn}`,
        confirmText: "Open in Browser",
        onConfirm() {
            native.openExternal?.(cdn);
        },
    });
}

const settings = definePluginSettings({
    changeDecoration: {
        type: OptionType.COMPONENT,
        description: "Manage your Decor avatar decoration",
        render(): Equicord.UiNode {
            const meId = stores.me()?.id || "";
            const current = meId ? userDecorations[meId] : undefined;
            const presetOptions: Array<{ label: string; value: string }> = [];
            for (const preset of presets) {
                for (const dec of preset.decorations ?? []) {
                    presetOptions.push({
                        label: `${preset.name}: ${dec.alt || dec.hash}`,
                        value: dec.hash,
                    });
                }
            }

            const children: Equicord.UiNode[] = [
                {
                    type: "text",
                    text: current
                        ? `Current Decor decoration: ${current}`
                        : "No Decor decoration set (or not fetched yet). Use /decor <userId> to look up any user's decoration.",
                    color: current ? "text" : "muted",
                },
                {
                    type: "row",
                    gap: 8,
                    wrap: true,
                    children: [
                        { type: "button", id: "decor-refresh", label: "Refresh", icon: "icons/Refresh.svg", variant: "secondary", action: "refresh" },
                        { type: "button", id: "decor-presets", label: "Load Presets", icon: "icons/Sparkles.svg", variant: "primary", action: "load-presets" },
                        ...(current
                            ? [
                                { type: "button" as const, id: "decor-copy", label: "Copy CDN URL", icon: "icons/Copy.svg", variant: "secondary" as const, action: "copy-current" },
                                { type: "button" as const, id: "decor-open", label: "Preview", icon: "icons/LinkExternalSmall.svg", variant: "secondary" as const, action: "open-current" },
                            ]
                            : []),
                    ],
                },
            ];

            if (presetOptions.length > 0) {
                children.push(
                    {
                        type: "select",
                        id: "decor-preset-select",
                        value: selectedHash || presetOptions[0].value,
                        options: presetOptions.slice(0, 60),
                        action: "select-preset",
                    },
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            { type: "button", id: "decor-equip", label: "Equip Selected", icon: "icons/ImageSparkle.svg", variant: "positive", action: "equip-selected" },
                            { type: "button", id: "decor-remove", label: "Remove Decoration", icon: "icons/Trash.svg", variant: "danger_secondary", action: "remove" },
                        ],
                    },
                );
            }

            children.push({
                type: "input",
                id: "decor-token",
                value: getToken(),
                placeholder: "Decor Bearer token (optional, for equipping decorations)",
                action: "set-token",
            });

            return { type: "stack", gap: 8, children };
        },
        onAction(action: string, value?: string) {
            const meId = stores.me()?.id || "";
            if (action === "refresh" && meId) {
                void fetchDecorUsers([meId]).then(() => native.showToast?.("Decor: refreshed current user.", "info"));
            } else if (action === "load-presets") {
                void loadPresets();
            } else if (action === "select-preset" && value) {
                selectedHash = value;
            } else if (action === "equip-selected" && selectedHash) {
                void equipDecoration(selectedHash);
            } else if (action === "remove") {
                void equipDecoration(null);
            } else if (action === "copy-current" && meId && userDecorations[meId]) {
                native.copyToClipboard?.(decorateUrl(userDecorations[meId]));
                native.showToast?.("Copied Decor CDN URL.", "success");
            } else if (action === "open-current" && meId && userDecorations[meId]) {
                native.openExternal?.(decorateUrl(userDecorations[meId]));
            } else if (action === "set-token" && meId) {
                const tok = (value ?? "").trim();
                if (tok) authTokens[meId] = tok;
                else delete authTokens[meId];
                void dataStore.set(AUTH_KEY, authTokens);
            }
        },
    },
    baseUrl: {
        type: OptionType.STRING,
        hidden: true,
        description: "Decor api url",
        default: DEFAULT_BASE_URL,
    },
    agreedToGuidelines: {
        type: OptionType.BOOLEAN,
        description: "Agreed to guidelines",
        hidden: true,
        default: false,
    },
});

definePlugin({
    name: "Decor",
    description: "Create and use your own custom avatar decorations, or pick your favorite from the presets.",
    tags: ["Appearance", "Customisation"],
    authors: [{ name: "Fiery", id: "890228870559698955" }],
    settings,

    async start() {
        active = true;
        const [saved, savedTokens] = await Promise.all([
            dataStore.get<Record<string, string>>(CACHE_KEY),
            dataStore.get<Record<string, string>>(AUTH_KEY),
        ]);
        if (!active) return;

        if (saved && typeof saved === "object") userDecorations = { ...saved };
        if (savedTokens && typeof savedTokens === "object") authTokens = { ...savedTokens };

        removeSection = ui.profileSections.add("decor-avatar-decoration", {
            icon: "icons/ImageSparkle.svg",
            label: "Decor Avatar Decoration",
            tooltip: "Look up this user's Decor decoration",
            onClick(event) {
                const userId = event.userId || stores.me()?.id || "";
                if (!userId) {
                    native.showToast?.("No user selected to inspect Decor decoration.", "warning");
                    return;
                }
                void inspectDecorForUser(userId);
            },
        });

        await loadConfig();
        if (!active) return;
        const meId = stores.me()?.id;
        if (meId) queueUserFetch(meId, true);
    },

    stop() {
        active = false;
        if (fetchTimer !== undefined) {
            clearTimeout(fetchTimer);
            fetchTimer = undefined;
        }
        fetchQueue.clear();
        removeSection?.();
        removeSection = null;
    },

    gateway: {
        READY() {
            const meId = stores.me()?.id;
            if (meId) queueUserFetch(meId, true);
        },
        MESSAGE_CREATE(data) {
            if (data?.author?.id) queueUserFetch(String(data.author.id));
        },
    },

    commands: [
        {
            name: "decor",
            description: "Look up a user's Decor custom avatar decoration",
            usage: "/decor [userId]",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /decor <userId>");
                    return { cancel: true };
                }
                const hash = userDecorations[userId];
                if (hash) {
                    const cdn = decorateUrl(hash);
                    messages.sendBotMessage(ctx.channelId, `Decor for ${userId}: ${cdn}`);
                    return { cancel: true };
                }
                void fetchDecorUsers([userId]).then(() => {
                    const found = userDecorations[userId];
                    messages.sendBotMessage(
                        ctx.channelId,
                        found ? `Decor for ${userId}: ${decorateUrl(found)}` : `No Decor decoration for ${userId}.`,
                    );
                });
                return { cancel: true };
            },
        },
    ],
});
