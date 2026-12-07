const { OptionType, definePlugin, definePluginSettings, dataStore, native, messages, notifications, stores, styles } = equicord;

const TOKEN_KEY = "ThemeLibrary_uniqueToken";
const API_URL = "https://themes.equicord.org/api";
const OAUTH_URL =
    "https://discord.com/oauth2/authorize?client_id=1464006702125940736&response_type=code&redirect_uri=https%3A%2F%2Fthemes.equicord.org%2Fapi%2Fuser%2Fauth&scope=identify+connections";
const REMOVAL_URL =
    "https://github.com/Faf4a/plugins/issues/new?labels=removal&projects=&template=request_removal.yml&title=Theme+Removal";

interface ThemeAuthor {
    discord_name?: string;
    discord_snowflake?: string;
}

interface ThemeEntry {
    id?: string;
    name?: string;
    description?: string;
    release_date?: string;
    tags?: string[];
    author?: ThemeAuthor | ThemeAuthor[];
}

function formatAuthors(author?: ThemeAuthor | ThemeAuthor[]): string {
    if (!author) return "unknown";
    if (Array.isArray(author)) {
        const names = author.map(a => a?.discord_name).filter(Boolean);
        return names.length ? names.join(", ") : "unknown";
    }
    return author.discord_name || "unknown";
}

async function fetchAllThemes(): Promise<ThemeEntry[]> {
    const res = await fetch(`${API_URL}/themes`);
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = await res.json();
    const list: ThemeEntry[] = Array.isArray(data)
        ? data
        : data && typeof data === "object"
            ? Object.values(data)
            : [];
    return list.sort((a, b) => {
        const ta = a.release_date ? Date.parse(a.release_date) : 0;
        const tb = b.release_date ? Date.parse(b.release_date) : 0;
        return (Number.isFinite(tb) ? tb : 0) - (Number.isFinite(ta) ? ta : 0);
    });
}

async function copyToken(): Promise<void> {
    const token = await dataStore.get<string>(TOKEN_KEY);
    if (!token) {
        native.showToast?.("No token to copy, try authorizing first!", "critical");
        return;
    }
    native.copyToClipboard?.(String(token));
    native.showToast?.("Copied to Clipboard!", "success");
}

async function deauthorizeUser(): Promise<void> {
    const token = await dataStore.get<string>(TOKEN_KEY);
    if (!token) {
        native.showToast?.("No uniqueToken present, try authorizing first!", "critical");
        return;
    }
    try {
        const userId = stores.me()?.id;
        const res = await fetch(`${API_URL}/user/revoke`, {
            method: "DELETE",
            headers: {
                "Content-Type": "application/json",
                Authorization: `Bearer ${token}`,
            },
            body: JSON.stringify({ userId }),
        });
        await dataStore.del(TOKEN_KEY);
        if (res.ok) {
            notifications.show({
                title: "ThemeLibrary",
                body: "Successfully deauthorized from ThemeLibrary!",
            });
        } else {
            native.showToast?.("Deauthorized ThemeLibrary locally.", "warning");
        }
    } catch {
        try {
            await dataStore.del(TOKEN_KEY);
            native.showToast?.("Deauthorized ThemeLibrary locally.", "warning");
        } catch {
            notifications.show({
                title: "ThemeLibrary",
                body: "Failed to deauthorize, check console",
            });
        }
    }
}

const settings = definePluginSettings({
    hideWarningCard: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Hide the warning card displayed at the top of the theme library tab",
        restartNeeded: false,
    },
    buttons: {
        type: OptionType.COMPONENT,
        description: "ThemeLibrary Buttons",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 10,
                children: [
                    { type: "heading", title: "ThemeLibrary Auth" },
                    {
                        type: "row",
                        gap: 8,
                        wrap: true,
                        children: [
                            { type: "button", id: "tl-auth", label: "Authorize with ThemeLibrary", icon: "icons/Key.svg", variant: "primary", action: "authorize" },
                            { type: "button", id: "tl-copy", label: "Copy ThemeLibrary Token", icon: "icons/Copy.svg", variant: "secondary", action: "copy-token" },
                            { type: "button", id: "tl-deauth", label: "Deauthorize ThemeLibrary", icon: "icons/Trash.svg", variant: "danger", action: "deauth" },
                        ],
                    },
                    {
                        type: "heading",
                        title: "Theme Removal",
                        description: "All Theme Authors are given credit in the theme info, no source has been modified, if you wish your theme to be removed anyway, open an Issue by clicking below.",
                    },
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            { type: "button", id: "tl-removal", label: "Request Theme Removal", icon: "icons/LinkExternalSmall.svg", variant: "secondary", action: "request-removal" },
                        ],
                    },
                ],
            };
        },
        onAction(action: string) {
            if (action === "authorize") {
                native.openExternal?.(OAUTH_URL);
            } else if (action === "copy-token") {
                void copyToken();
            } else if (action === "deauth") {
                void deauthorizeUser();
            } else if (action === "request-removal") {
                native.openExternal?.(REMOVAL_URL);
            }
        },
    },
});

definePlugin({
    name: "ThemeLibrary",
    description: "A library of themes for Vencord.",
    tags: ["Appearance", "Customisation"],
    authors: [{ name: "Fafa", id: "428188716641812481" }],
    settings,

    commands: [
        {
            name: "themelib",
            description: "Search or install ThemeLibrary themes",
            usage: "/themelib [query | list | install <id-or-name>]",
            execute(ctx) {
                const raw = ctx.rawArgs.trim();
                const lower = raw.toLowerCase();

                if (lower === "list") {
                    const local = styles.listThemes();
                    messages.sendBotMessage(
                        ctx.channelId,
                        local.length
                            ? `Installed themes:\n${local.map(t => `- ${t}`).join("\n")}`
                            : "No local themes installed.",
                    );
                    return { cancel: true };
                }

                if (lower.startsWith("install ")) {
                    const target = raw.slice("install ".length).trim();
                    if (!target) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /themelib install <id-or-name>");
                        return { cancel: true };
                    }
                    void (async () => {
                        try {
                            const themes = await fetchAllThemes();
                            const targetLower = target.toLowerCase();
                            const found = themes.find(
                                t => String(t.id ?? "").toLowerCase() === targetLower
                                    || String(t.name ?? "").toLowerCase() === targetLower,
                            );
                            if (!found?.id || !found?.name) {
                                messages.sendBotMessage(ctx.channelId, `Theme "${target}" not found in ThemeLibrary.`);
                                return;
                            }
                            const dl = await fetch(`${API_URL}/download/${encodeURIComponent(found.id)}`);
                            if (!dl.ok) {
                                messages.sendBotMessage(ctx.channelId, `Failed to download "${found.name}" (HTTP ${dl.status}).`);
                                return;
                            }
                            const css = await dl.text();
                            const safeName = found.name.replace(/[/\\:*?"<>|]/g, "_");
                            styles.writeTheme(`${safeName}.theme.css`, css);
                            messages.sendBotMessage(ctx.channelId, `Installed theme **${found.name}** (${safeName}.theme.css).`);
                        } catch {
                            messages.sendBotMessage(ctx.channelId, "Could not download theme from ThemeLibrary.");
                        }
                    })();
                    return { cancel: true };
                }

                void fetchAllThemes().then(items => {
                    const matches = items
                        .filter(t => !lower
                            || String(t.name ?? "").toLowerCase().includes(lower)
                            || String(t.description ?? "").toLowerCase().includes(lower)
                            || formatAuthors(t.author).toLowerCase().includes(lower)
                            || (Array.isArray(t.tags) && t.tags.some(tag => String(tag).toLowerCase().includes(lower))))
                        .slice(0, 8);
                    if (!matches.length) {
                        messages.sendBotMessage(ctx.channelId, `No themes matched "${raw}".`);
                        return;
                    }
                    const lines = matches.map(t => `- **${t.name || "Untitled"}** (id: \`${t.id ?? "?"}\`) by ${formatAuthors(t.author)}`);
                    messages.sendBotMessage(ctx.channelId, `ThemeLibrary results:\n${lines.join("\n")}`);
                }).catch(() => {
                    messages.sendBotMessage(ctx.channelId, "Could not reach ThemeLibrary API.");
                });
                return { cancel: true };
            },
        },
    ],
});
