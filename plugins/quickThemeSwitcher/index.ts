const { OptionType, definePlugin, definePluginSettings, styles, messages, ui, native } = equicord;

const ACTIVE_STYLE_ID = "quick-theme-switcher-active";

interface ThemeItem {
    name: string;
    id: string;
    type: "local";
}

let themeList: ThemeItem[] = [];
let currentIndex = -1;
let activeThemeId: string | null = null;
let removeActiveStyle: (() => void) | undefined;
let removeHeaderBtn: (() => void) | undefined;
let fileWatcher: number | null = null;
let lastThemeCount = 0;

function getAllThemes(): ThemeItem[] {
    const themes: ThemeItem[] = [];
    if (settings.store.includeLocal) {
        const localThemes = styles.listThemes();
        for (const fileName of localThemes) {
            if (!fileName.endsWith(".css") || fileName === "source.theme.css") continue;
            themes.push({
                name: fileName.replace(/\.css$/, ""),
                id: fileName,
                type: "local",
            });
        }
    }

    const { sortOrder } = settings.store;
    if (sortOrder === "alphabetical") {
        themes.sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
    } else if (sortOrder === "reverse") {
        themes.sort((a, b) => b.name.localeCompare(a.name, undefined, { sensitivity: "base" }));
    }

    return themes;
}

function updateHeaderButton(): void {
    const active = Boolean(activeThemeId);
    const meta = {
        icon: "icons/PaintPalette.svg",
        tooltip: active ? `Quick Theme: ${activeThemeId!.replace(/\.css$/, "")} (click for next)` : "Quick Theme Switcher (click to cycle)",
        active,
        color: (active ? "brand" : "default") as "brand" | "default",
    };
    if (removeHeaderBtn) {
        ui.headerBar.update("quick-theme-switcher", meta);
    } else {
        removeHeaderBtn = ui.headerBar.add("quick-theme-switcher", {
            ...meta,
            onClick: () => {
                const switched = switchTheme("next");
                if (!switched) {
                    native.showToast?.("QuickThemeSwitcher: no local themes found.", "info");
                }
            },
        });
    }
}

function applyTheme(theme: ThemeItem | null): void {
    removeActiveStyle?.();
    removeActiveStyle = undefined;
    if (!theme) {
        activeThemeId = null;
        updateHeaderButton();
        return;
    }
    const css = styles.readTheme(theme.id);
    if (css) {
        removeActiveStyle = styles.register(ACTIVE_STYLE_ID, css);
        activeThemeId = theme.id;
    } else {
        activeThemeId = null;
    }
    updateHeaderButton();
}

function refreshThemeList(silent = false): void {
    const oldTheme = activeThemeId;
    const oldCount = themeList.length;
    themeList = getAllThemes();
    if (oldTheme) {
        const idx = themeList.findIndex(t => t.id === oldTheme);
        currentIndex = idx;
    } else if (currentIndex >= themeList.length) {
        currentIndex = themeList.length ? 0 : -1;
    }

    if (!silent && settings.store.showNotifications && themeList.length !== oldCount) {
        const diff = themeList.length - oldCount;
        const action = diff > 0 ? "Added" : "Removed";
        const count = Math.abs(diff);
        native.showToast?.(`${action} ${count} theme${count > 1 ? "s" : ""}`, "success");
    }
    lastThemeCount = themeList.length;
}

function switchTheme(direction: "next" | "prev"): ThemeItem | null {
    if (!themeList.length) refreshThemeList(true);
    if (!themeList.length) return null;

    if (currentIndex < 0) {
        currentIndex = direction === "next" ? 0 : themeList.length - 1;
    } else {
        currentIndex =
            direction === "next"
                ? (currentIndex + 1) % themeList.length
                : (currentIndex - 1 + themeList.length) % themeList.length;
    }
    const target = themeList[currentIndex];
    applyTheme(target);
    native.showToast?.(`Switched theme: ${target.name}`, "success");
    return target;
}

function restartWatcher(): void {
    if (fileWatcher !== null) {
        clearInterval(fileWatcher);
        fileWatcher = null;
    }
    if (settings.store.autoRefresh && settings.store.includeLocal) {
        fileWatcher = setInterval(() => {
            const currentCount = styles
                .listThemes()
                .filter(f => f.endsWith(".css") && f !== "source.theme.css").length;
            if (lastThemeCount && currentCount !== lastThemeCount) {
                refreshThemeList(false);
            }
            lastThemeCount = currentCount;
        }, 2000);
    }
}

const settings = definePluginSettings({
    includeLocal: {
        type: OptionType.BOOLEAN,
        description: "Include local themes",
        default: true,
        onChange: () => {
            refreshThemeList(true);
            restartWatcher();
        },
    },
    includeOnline: {
        type: OptionType.BOOLEAN,
        description: "Include online themes",
        default: true,
        onChange: () => refreshThemeList(true),
    },
    sortOrder: {
        type: OptionType.SELECT,
        description: "Sort method",
        options: [
            { label: "A-Z", value: "alphabetical", default: true },
            { label: "Z-A", value: "reverse" },
            { label: "Recent", value: "recent" },
        ],
        onChange: () => refreshThemeList(true),
    },
    autoRefresh: {
        type: OptionType.BOOLEAN,
        description: "Auto-refresh theme list when changes are detected",
        default: true,
        onChange: () => restartWatcher(),
    },
    showNotifications: {
        type: OptionType.BOOLEAN,
        description: "Show notifications when themes are added/removed",
        default: true,
    },
});

definePlugin({
    name: "QuickThemeSwitcher",
    description: "Quickly switch between themes using keyboard shortcuts.",
    tags: ["Appearance", "Utility"],
    authors: [{ name: "prism", id: "390884143749136386" }],
    settings,

    start() {
        refreshThemeList(true);
        updateHeaderButton();
        restartWatcher();
    },

    stop() {
        if (fileWatcher !== null) {
            clearInterval(fileWatcher);
            fileWatcher = null;
        }
        removeHeaderBtn?.();
        removeHeaderBtn = undefined;
        applyTheme(null);
        themeList = [];
        currentIndex = -1;
        lastThemeCount = 0;
    },

    commands: [
        {
            name: "themeswitch",
            description: "List, cycle, enable, disable, or reload local themes",
            usage: "/themeswitch [next|prev|on|off|reload|<themeName>]",
            execute(ctx) {
                const arg = (ctx.args[0] || "").trim().toLowerCase();
                if (!arg || arg === "list") {
                    refreshThemeList(true);
                    messages.sendBotMessage(
                        ctx.channelId,
                        themeList.length
                            ? `Available local themes (${themeList.length}): ${themeList.map(t => (t.id === activeThemeId ? `${t.name} [active]` : t.name)).join(", ")}`
                            : "No local themes found.",
                    );
                } else if (arg === "next" || arg === "prev") {
                    const switched = switchTheme(arg);
                    messages.sendBotMessage(
                        ctx.channelId,
                        switched ? `Applied theme "${switched.name}".` : "No local themes found.",
                    );
                } else if (arg === "off" || arg === "disable") {
                    applyTheme(null);
                    messages.sendBotMessage(ctx.channelId, "Disabled active QuickThemeSwitcher theme.");
                } else if (arg === "on" || arg === "enable") {
                    refreshThemeList(true);
                    const target = themeList[Math.max(0, currentIndex)];
                    if (target) {
                        applyTheme(target);
                        messages.sendBotMessage(ctx.channelId, `Enabled theme "${target.name}".`);
                    } else {
                        messages.sendBotMessage(ctx.channelId, "No local themes found.");
                    }
                } else if (arg === "reload") {
                    refreshThemeList(true);
                    messages.sendBotMessage(ctx.channelId, `Reloaded ${themeList.length} themes.`);
                } else {
                    refreshThemeList(true);
                    const query = ctx.rawArgs.trim().toLowerCase();
                    const idx = themeList.findIndex(t => t.name.toLowerCase() === query || t.id.toLowerCase() === query);
                    if (idx === -1) {
                        messages.sendBotMessage(ctx.channelId, `Theme "${ctx.rawArgs.trim()}" not found.`);
                    } else {
                        currentIndex = idx;
                        applyTheme(themeList[idx]);
                        messages.sendBotMessage(ctx.channelId, `Applied theme "${themeList[idx].name}".`);
                    }
                }
                return { cancel: true };
            },
        },
    ],
});
