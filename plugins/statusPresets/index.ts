const { OptionType, definePlugin, definePluginSettings, storage, RestAPI, native } = equicord;

interface StatusPreset {
    text: string;
    status: string;
    emojiName?: string;
}

const STORAGE_KEY = "presets";
let draftName = "";
let draftText = "";
let draftStatus = "online";

function loadPresets(): Record<string, StatusPreset> {
    const raw = storage.get<unknown>(STORAGE_KEY, {});
    return raw && typeof raw === "object" && !Array.isArray(raw) ? (raw as Record<string, StatusPreset>) : {};
}

function savePresets(map: Record<string, StatusPreset>): void {
    storage.set(STORAGE_KEY, map as unknown as Equicord.Json);
}

function applyPreset(name: string, preset: StatusPreset): void {
    const body: Record<string, Equicord.Json> = {
        status: preset.status || "online",
        custom_status: preset.text
            ? { text: preset.text, ...(preset.emojiName ? { emoji_name: preset.emojiName } : {}) }
            : null,
    };
    RestAPI.patch({ url: "/users/@me/settings", body })
        .then(() => native.showToast?.(`Applied status preset "${name}"`))
        .catch(() => native.showToast?.(`Failed to apply status preset "${name}"`));
}

const settings = definePluginSettings({
    StatusPresets: {
        type: OptionType.COMPONENT,
        description: "Status Presets",
        render: (): Equicord.UiNode => {
            const map = loadPresets();
            const entries = Object.entries(map);
            const children: Equicord.UiNode[] = [
                { type: "heading", title: "Saved Status Presets", description: "Save custom statuses and apply them here or with /status <preset>." },
                {
                    type: "row",
                    gap: 8,
                    children: [
                        { type: "input", id: "sp-name", value: draftName, placeholder: "Preset name (e.g. coding)", action: "draftName" },
                        { type: "input", id: "sp-text", value: draftText, placeholder: "Custom status text", action: "draftText" },
                    ],
                },
                {
                    type: "row",
                    gap: 8,
                    children: [
                        {
                            type: "select",
                            id: "sp-status",
                            value: draftStatus,
                            grow: true,
                            options: [
                                { label: "Online", value: "online" },
                                { label: "Idle", value: "idle" },
                                { label: "Do Not Disturb", value: "dnd" },
                                { label: "Invisible", value: "invisible" },
                            ],
                            action: "draftStatus",
                        },
                        { type: "button", id: "sp-save", label: "Save Preset", variant: "primary", size: "small", action: "save" },
                    ],
                },
            ];
            for (const [name, p] of entries) {
                children.push({
                    type: "row",
                    gap: 8,
                    children: [
                        { type: "text", text: `${name}: [${p.status}] ${p.text || "(no text)"}`, size: 13 },
                        { type: "button", id: `sp-apply-${name}`, label: "Apply", variant: "positive", size: "small", action: `apply:${name}` },
                        { type: "button", id: `sp-del-${name}`, label: "Delete", variant: "danger_secondary", size: "small", action: `delete:${name}` },
                    ],
                });
            }
            return { type: "card", gap: 8, padding: 10, bordered: true, children };
        },
        onAction: (action, value) => {
            if (action === "draftName") draftName = (value ?? "").trim();
            else if (action === "draftText") draftText = value ?? "";
            else if (action === "draftStatus" && value) draftStatus = value;
            else if (action === "save" && draftName) {
                const map = loadPresets();
                map[draftName] = { text: draftText.trim(), status: draftStatus };
                savePresets(map);
                draftName = "";
                draftText = "";
            } else if (action.startsWith("apply:")) {
                const key = action.slice("apply:".length);
                const preset = loadPresets()[key];
                if (preset) applyPreset(key, preset);
            } else if (action.startsWith("delete:")) {
                const key = action.slice("delete:".length);
                const map = loadPresets();
                delete map[key];
                savePresets(map);
            }
        },
    },
});

definePlugin({
    name: "StatusPresets",
    description: "Allows you to remember your statuses and set them later",
    authors: [{ name: "i am me", id: "984392761929256980" }],
    tags: ["Activity", "Utility"],
    settings,

    stop() {
        draftName = "";
        draftText = "";
        draftStatus = "online";
    },

    onBeforeMessageSend(_channelId, message) {
        const m = message.content?.trim().match(/^\/status\s+(.+)$/i);
        if (!m) return;
        const name = m[1].trim();
        const preset = loadPresets()[name];
        if (!preset) {
            native.showToast?.(`StatusPresets: unknown preset "${name}".`);
            return { cancel: true };
        }
        applyPreset(name, preset);
        return { cancel: true };
    },
});
