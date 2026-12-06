const { OptionType, definePlugin, definePluginSettings, storage, native } = equicord;

const STORAGE_KEY = "hiddenGuildIds";
let draftGuildId = "";
const knownGuildNames = new Map<string, string>();

function loadHidden(): string[] {
    const raw = storage.get<unknown>(STORAGE_KEY, []);
    return Array.isArray(raw) ? raw.filter((x): x is string => typeof x === "string" && x.length > 0) : [];
}

function saveHidden(ids: string[]): void {
    storage.set(STORAGE_KEY, [...new Set(ids)]);
}

const settings = definePluginSettings({
    showIndicator: {
        type: OptionType.BOOLEAN,
        description: "Show menu to unhide servers at the bottom of the list",
        default: true,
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
                        { type: "button", id: "hs-add-btn", label: "Hide Server", variant: "primary", size: "small", action: "add" },
                    ],
                },
            ];
            if (hidden.length === 0) {
                children.push({ type: "text", text: "No servers hidden.", size: 12, color: "muted" });
            } else {
                for (const id of hidden) {
                    const label = knownGuildNames.get(id) ? `${knownGuildNames.get(id)} (${id})` : id;
                    children.push({
                        type: "row",
                        gap: 8,
                        children: [
                            { type: "text", text: label, size: 13 },
                            { type: "button", id: `hs-unhide-${id}`, label: "Unhide", variant: "secondary", size: "small", action: `unhide:${id}` },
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
                { type: "button", id: "hs-reset", label: "Reset Hidden Servers", variant: "danger", size: "small", action: "reset" },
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

    stop() {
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
