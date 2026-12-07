const { OptionType, definePlugin, definePluginSettings, storage, stores, native, ui } = equicord;

const STORAGE_KEY = "hiddenGuildIds";
const INDICATOR_ID = "hide-servers-indicator";

let active = false;
let draftGuildId = "";
let removeIndicator: (() => void) | null = null;
const cleanups: (() => void)[] = [];
const knownGuildNames = new Map<string, string>();

function loadHidden(): string[] {
    const raw = storage.get<unknown>(STORAGE_KEY, []);
    return Array.isArray(raw) ? raw.filter((x): x is string => typeof x === "string" && x.length > 0) : [];
}

function indicatorMeta() {
    const hidden = loadHidden();
    return {
        icon: "icons/EyeSlash.svg",
        tooltip: hidden.length ? `Hidden Servers (${hidden.length})` : "Hidden Servers",
        active: hidden.length > 0,
        color: hidden.length > 0 ? "brand" : "default",
    };
}

function updateIndicator() {
    if (!active) return;
    if (settings.store.showIndicator) {
        if (!removeIndicator) {
            removeIndicator = ui.serverList.add(INDICATOR_ID, {
                ...indicatorMeta(),
                onClick() {
                    const hidden = loadHidden();
                    if (!hidden.length) {
                        native.showToast?.("No hidden servers.", "info");
                        return;
                    }
                    const lines = hidden.map(id => {
                        const name = knownGuildNames.get(id) || stores.guild(id)?.name;
                        return name ? `• ${name} (${id})` : `• ${id}`;
                    });
                    ui.modals.confirm({
                        title: `Hidden Servers (${hidden.length})`,
                        body: `${lines.join("\n")}\n\nUnhide individual servers in HideServers settings, or reset all below.`,
                        confirmText: "Reset Hidden Servers",
                        onConfirm() {
                            saveHidden([]);
                            native.showToast?.("Cleared all hidden servers.", "success");
                        },
                    });
                },
            });
        } else {
            ui.serverList.update(INDICATOR_ID, indicatorMeta());
        }
    } else if (removeIndicator) {
        removeIndicator();
        removeIndicator = null;
    }
}

function saveHidden(ids: string[]): void {
    storage.set(STORAGE_KEY, [...new Set(ids)]);
    updateIndicator();
}

function toggleGuildHidden(guildId: string) {
    const hidden = loadHidden();
    const name = knownGuildNames.get(guildId) || stores.guild(guildId)?.name || guildId;
    if (hidden.includes(guildId)) {
        saveHidden(hidden.filter(id => id !== guildId));
        native.showToast?.(`Unhid server ${name}.`, "info");
    } else {
        saveHidden([...hidden, guildId]);
        native.showToast?.(`Hid server ${name}. Takes effect on next READY/session refresh.`, "info");
    }
}

const settings = definePluginSettings({
    showIndicator: {
        type: OptionType.BOOLEAN,
        description: "Show menu to unhide servers at the bottom of the list",
        default: true,
        onChange: updateIndicator,
    },
    guildsList: {
        type: OptionType.COMPONENT,
        description: "Remove hidden servers",
        render: (): Equicord.UiNode => {
            const hidden = loadHidden();
            const children: Equicord.UiNode[] = [
                {
                    type: "row",
                    gap: 8,
                    children: [
                        { type: "input", id: "hs-add-input", value: draftGuildId, placeholder: "Server ID to hide", action: "draft" },
                        { type: "button", id: "hs-add-btn", label: "Hide Server", icon: "icons/EyeSlash.svg", variant: "primary", size: "small", action: "add" },
                    ],
                },
            ];
            if (hidden.length === 0) {
                children.push({ type: "text", text: "No servers hidden.", size: 12, color: "muted" });
            } else {
                for (const id of hidden) {
                    const name = knownGuildNames.get(id) || stores.guild(id)?.name;
                    const label = name ? `${name} (${id})` : id;
                    children.push({
                        type: "row",
                        gap: 8,
                        children: [
                            { type: "text", text: label, size: 13 },
                            { type: "button", id: `hs-unhide-${id}`, label: "Unhide", icon: "icons/Eye.svg", variant: "secondary", size: "small", action: `unhide:${id}` },
                        ],
                    });
                }
            }
            return { type: "card", gap: 8, padding: 10, bordered: true, children };
        },
        onAction: (action, value) => {
            if (action === "draft") {
                draftGuildId = (value ?? "").trim();
            } else if (action === "add" && draftGuildId) {
                saveHidden([...loadHidden(), draftGuildId]);
                draftGuildId = "";
            } else if (action.startsWith("unhide:")) {
                const target = action.slice("unhide:".length);
                saveHidden(loadHidden().filter(id => id !== target));
            }
        },
    },
    resetHidden: {
        type: OptionType.COMPONENT,
        description: "Remove all hidden guilds from the list",
        render: (): Equicord.UiNode => ({
            type: "row",
            gap: 8,
            children: [
                { type: "button", id: "hs-reset", label: "Reset Hidden Servers", icon: "icons/Trash.svg", variant: "danger", size: "small", action: "reset" },
            ],
        }),
        onAction: action => {
            if (action === "reset") {
                saveHidden([]);
                native.showToast?.("Cleared all hidden servers.");
            }
        },
    },
});

definePlugin({
    name: "HideServers",
    description: "Allows you to hide servers from the guild list and quick switcher by right clicking them",
    authors: [
        { name: "bep", id: "0" },
        { name: "Panniku", id: "703634705152606318" },
    ],
    tags: ["Servers", "Utility"],
    settings,

    start() {
        active = true;
        for (const g of stores.guilds()) {
            if (typeof g?.id === "string" && typeof g?.name === "string") {
                knownGuildNames.set(g.id, g.name);
            }
        }
        const onGuildMenu = (event: Equicord.UiClickEvent) => {
            const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined) || "";
            if (!guildId) {
                native.showToast?.("No server in context.", "warning");
                return;
            }
            toggleGuildHidden(guildId);
        };
        for (const navId of ["guild-context", "guild-header-popout"] as const) {
            cleanups.push(
                ui.contextMenus.add(navId, {
                    id: "vc-hide-server",
                    label: "Hide / Unhide Server",
                    icon: "icons/EyeSlash.svg",
                    onClick: onGuildMenu,
                }),
            );
        }
        updateIndicator();
    },

    stop() {
        active = false;
        removeIndicator?.();
        removeIndicator = null;
        while (cleanups.length) cleanups.pop()?.();
        knownGuildNames.clear();
        draftGuildId = "";
    },

    gatewayBefore: {
        READY(data: Record<string, any>) {
            if (!Array.isArray(data?.guilds)) return;
            for (const g of data.guilds) {
                if (typeof g?.id === "string" && typeof g?.name === "string") knownGuildNames.set(g.id, g.name);
            }
            const hidden = new Set(loadHidden());
            if (hidden.size === 0) return;
            const before = data.guilds.length;
            data.guilds = data.guilds.filter((g: any) => !hidden.has(String(g?.id ?? "")));
            if (data.guilds.length !== before) return data;
        },
        GUILD_CREATE(g: Record<string, any>) {
            if (typeof g?.id === "string" && typeof g?.name === "string") knownGuildNames.set(g.id, g.name);
            if (typeof g?.id === "string" && loadHidden().includes(g.id)) return false;
        },
    },
});
