const { OptionType, definePlugin, definePluginSettings, storage, stores, ui, native, messages, cloud } = equicord;

const HOTKEY_KEY = "hotkey";
const DEFAULT_HOTKEY = ["Control", "Shift", "P"];
let removeHeaderBtn: (() => void) | null = null;

function getHotkey(): string[] {
    const keys = storage.get<string[]>(HOTKEY_KEY, DEFAULT_HOTKEY);
    return Array.isArray(keys) && keys.length > 0 ? keys : DEFAULT_HOTKEY;
}

function formatHotkey(): string {
    return getHotkey().map(k => k.charAt(0).toUpperCase() + k.slice(1)).join(" + ");
}

function normalizeUrl(raw: string): string | null {
    const trimmed = raw.trim();
    if (!trimmed) return null;
    const candidate = /^https?:\/\//i.test(trimmed) ? trimmed : `https://${trimmed}`;
    try {
        return new URL(candidate).toString();
    } catch {
        return null;
    }
}

function runPaletteAction(action: string, arg = ""): string {
    switch (action) {
        case "git":
        case "gitinfo": {
            const info = native.getDebugInfo?.();
            const text = info
                ? `version: ${info.equicordVersion}\ngitHash: ${info.gitHash}\nos: ${info.os}/${info.arch}`
                : "Equicord debug info unavailable";
            native.copyToClipboard?.(text);
            native.showToast?.("Copied git info to clipboard!", "success");
            return text;
        }
        case "github": {
            native.openExternal?.("https://github.com/Equicord/Equicord");
            return "Opened Equicord GitHub repository.";
        }
        case "devtools": {
            const ok = native.toggleDevTools?.();
            return ok ? "Toggled DevTools." : "DevTools toggle unavailable on this build.";
        }
        case "cloud-push": {
            cloud.push();
            native.showToast?.("Triggered cloud settings push.", "info");
            return "Triggered cloud settings push.";
        }
        case "cloud-pull": {
            cloud.pull();
            native.showToast?.("Triggered cloud settings pull.", "info");
            return "Triggered cloud settings pull.";
        }
        case "open": {
            const url = normalizeUrl(arg);
            if (!url) {
                native.showToast?.("Invalid URL", "danger");
                return "Invalid URL. Usage: /palette open <url>";
            }
            native.openExternal?.(url);
            return `Opened ${url}`;
        }
        case "fetch": {
            const url = normalizeUrl(arg);
            if (!url || !url.startsWith("https://")) {
                native.showToast?.("Invalid HTTPS URL", "danger");
                return "Invalid HTTPS URL. Usage: /palette fetch <https://...>";
            }
            void fetch(url)
                .then(res => res.text())
                .then(text => {
                    native.copyToClipboard?.(text);
                    native.showToast?.("Copied response to clipboard!", "success");
                })
                .catch(() => {
                    native.showToast?.("Issue fetching URL", "danger");
                });
            return `Fetching ${url}...`;
        }
        case "server": {
            const query = arg.trim().toLowerCase();
            if (!query) return "Usage: /palette server <name or ID>";
            const guild = stores.guilds().find(
                g => String(g?.id) === arg.trim() || String(g?.name ?? "").toLowerCase().includes(query),
            );
            if (!guild?.id) return `No server matching "${arg.trim()}" found.`;
            native.openExternal?.(`discord://-/channels/${guild.id}`);
            return `Navigating to ${guild.name || guild.id}...`;
        }
        default:
            return [
                `KeyboardNavigation Command Palette (hotkey: ${formatHotkey()})`,
                "Available /palette actions:",
                "• /palette git — Copy version & git hash",
                "• /palette github — Open Equicord on GitHub",
                "• /palette open <url> — Open URL in browser",
                "• /palette fetch <https-url> — Quick GET & copy response",
                "• /palette server <name|id> — Navigate to a server",
                "• /palette cloud-push | cloud-pull — Sync cloud settings",
                "• /palette devtools — Toggle DevTools",
            ].join("\n");
    }
}

const settings = definePluginSettings({
    hotkey: {
        description: "The hotkey to open the command palette.",
        type: OptionType.COMPONENT,
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            {
                                type: "input",
                                id: "kb-nav-hotkey",
                                value: formatHotkey(),
                                placeholder: "Control + Shift + P",
                                action: "set-hotkey",
                            },
                            {
                                type: "button",
                                id: "kb-nav-reset",
                                label: "Reset",
                                variant: "secondary",
                                size: "small",
                                action: "reset-hotkey",
                            },
                        ],
                    },
                    {
                        type: "row",
                        gap: 6,
                        wrap: true,
                        children: [
                            {
                                type: "button",
                                id: "kb-nav-git",
                                label: "Copy Git Info",
                                variant: "secondary",
                                size: "small",
                                action: "run:git",
                            },
                            {
                                type: "button",
                                id: "kb-nav-github",
                                label: "Open GitHub",
                                variant: "secondary",
                                size: "small",
                                action: "run:github",
                            },
                            {
                                type: "button",
                                id: "kb-nav-devtools",
                                label: "Toggle DevTools",
                                variant: "secondary",
                                size: "small",
                                action: "run:devtools",
                            },
                        ],
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-hotkey" && typeof value === "string") {
                const parsed = value.split("+").map(s => s.trim()).filter(Boolean);
                storage.set(HOTKEY_KEY, parsed.length ? parsed : DEFAULT_HOTKEY);
                if (removeHeaderBtn) {
                    ui.headerBar.update("keyboard-navigation-palette", {
                        tooltip: `Command Palette (${formatHotkey()})`,
                    });
                }
            } else if (action === "reset-hotkey") {
                storage.set(HOTKEY_KEY, DEFAULT_HOTKEY);
                if (removeHeaderBtn) {
                    ui.headerBar.update("keyboard-navigation-palette", {
                        tooltip: `Command Palette (${formatHotkey()})`,
                    });
                }
            } else if (action.startsWith("run:")) {
                runPaletteAction(action.slice(4));
            }
        },
    },
    allowMouseControl: {
        description: "Allow the mouse to control the command palette.",
        type: OptionType.BOOLEAN,
        default: true,
    },
});

definePlugin({
    name: "KeyboardNavigation",
    description: "Allows you to navigate the UI with a keyboard.",
    tags: ["Accessibility", "Shortcuts"],
    authors: [{ name: "Ethan", id: "721717126523781240" }],
    settings,

    start() {
        removeHeaderBtn = ui.headerBar.add("keyboard-navigation-palette", {
            icon: "icons/Keyboard.svg",
            tooltip: `Command Palette (${formatHotkey()})`,
            onClick() {
                ui.modals.alert("KeyboardNavigation — Command Palette", runPaletteAction("help"));
            },
        });
    },

    stop() {
        removeHeaderBtn?.();
        removeHeaderBtn = null;
    },

    commands: [
        {
            name: "palette",
            description: "Run a KeyboardNavigation command palette action",
            usage: "/palette <git|github|open|fetch|server|cloud-push|cloud-pull|devtools> [arg]",
            execute(ctx) {
                const action = (ctx.args[0] || "help").toLowerCase();
                const arg = ctx.args.slice(1).join(" ");
                const result = runPaletteAction(action, arg);
                messages.sendBotMessage(ctx.channelId, result);
                return { cancel: true };
            },
        },
    ],
});
