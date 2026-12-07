import { soundTypes } from "./sounds";

const { OptionType, definePlugin, definePluginSettings, storage, native, audio, files } = equicord;

const OVERRIDES_KEY = "soundOverrides";
const soundOptions = soundTypes.map(sound => ({ label: sound.name, value: sound.id }));
const names = new Map(soundTypes.flatMap(sound => [sound.id, ...(sound.seasonal ?? [])].map(name => [name, sound] as const)));

interface Override {
    enabled: boolean;
    url: string;
    volume: number;
}

type Overrides = Record<string, Override>;

const defaults: Override = { enabled: false, url: "", volume: 100 };
let overrides: Overrides = {};
let activeSound = "message1";
let unregister: (() => void) | undefined;
let previewPlayer: ReturnType<typeof audio.createPlayer> | undefined;
let heardUrls = new Map<string, string>();

function normalize(raw: unknown): Overrides {
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) throw new Error("Expected sound overrides keyed by sound ID.");
    const results: [string, Override][] = [];
    for (const [name, value] of Object.entries(raw)) {
        if (!name.trim()) continue;
        if (typeof value === "string" && value.startsWith("https://")) {
            results.push([name, { ...defaults, enabled: true, url: value }]);
        } else if (value && typeof value === "object") {
            const { enabled, url, volume } = value as Partial<Override>;
            results.push([name, {
                enabled: enabled === true,
                url: typeof url === "string" && url.startsWith("https://") ? url : "",
                volume: typeof volume === "number" && Number.isFinite(volume) ? Math.min(200, Math.max(0, volume)) : 100,
            }]);
        }
    }
    return Object.fromEntries(results);
}

function syncRules() {
    audio.clearRules();
    for (const [id, override] of Object.entries(overrides)) {
        if (!override.enabled || !override.url) continue;
        const sound = names.get(id);
        if (sound) {
            for (const name of [sound.id, ...(sound.seasonal ?? [])]) audio.setUrlRewrite(`/${name}.`, override.url);
        } else {
            audio.setUrlRewrite(id, override.url);
        }
    }
}

function save(next: Overrides) {
    overrides = next;
    storage.set(OVERRIDES_KEY, overrides as unknown as Equicord.Json);
    syncRules();
}

function updateOverride(patch: Partial<Override>) {
    save({ ...overrides, [activeSound]: { ...defaults, ...overrides[activeSound], ...patch } });
}

function rewriteSound({ url, volume }: { url: string; volume: number }) {
    const match = /\/([^/?#]+)\.[a-z0-9]+(?:[?#]|$)/i.exec(url);
    const sound = match && names.get(match[1]);
    if (!match || !sound) return;
    heardUrls.set(sound.id, url);

    const override = overrides[sound.id];
    if (override?.enabled) return { url: override.url || url, volume: override.volume / 100 * volume };

    const pack = settings.store.soundpack;
    let target = match[1];
    if (pack === "classic") target = sound.id;
    if (pack === "halloween") target = sound.seasonal?.find(name => name.startsWith("halloween_")) ?? sound.id;
    if (pack === "winter_holiday") target = sound.seasonal?.find(name => name.startsWith("winter_")) ?? sound.id;
    if (pack === "classic" && sound.id === "message1") target = "bit_message1";
    if (pack === "discodo" && sound.id === "message1") target = "discodo";
    if (target !== match[1]) return { url: url.replace(`/${match[1]}.`, `/${target}.`) };
}

async function performAction(action: string, value?: string) {
    switch (action) {
        case "select":
            if (value && names.has(value)) activeSound = value;
            break;
        case "enabled":
            updateOverride({ enabled: value === "true" });
            break;
        case "url": {
            const url = value?.trim() ?? "";
            if (url && !url.startsWith("https://")) throw new Error("Use an HTTPS audio URL.");
            updateOverride({ url });
            break;
        }
        case "volume": {
            const volume = Number(value);
            if (!value?.trim() || !Number.isFinite(volume) || volume < 0 || volume > 200) throw new Error("Enter a volume from 0 to 200.");
            updateOverride({ volume });
            break;
        }
        case "preview": {
            const override = overrides[activeSound];
            const url = heardUrls.get(activeSound) ?? override?.url;
            if (!url) throw new Error("Set a custom URL or let the original sound play first.");
            previewPlayer?.delete();
            previewPlayer = audio.createPlayer(url);
            previewPlayer.play();
            break;
        }
        case "import": {
            const contents = await files.pickJson();
            if (contents !== null) save(normalize(JSON.parse(contents)));
            break;
        }
        case "export":
            await files.saveJson("custom-sounds.json", JSON.stringify(overrides, null, 2));
            break;
        case "reset":
            save({});
            break;
    }
}

const settings = definePluginSettings({
    soundpack: {
        type: OptionType.SELECT,
        description: "Soundpack to use instead of the one set in Discord.",
        options: [
            { label: "Discord Default", value: "", default: true },
            { label: "Classic", value: "classic" },
            { label: "Halloween", value: "halloween" },
            { label: "Winter Holiday", value: "winter_holiday" },
            { label: "Discodo", value: "discodo" },
        ],
    },
    overrides: {
        type: OptionType.COMPONENT,
        description: "Custom sound overrides",
        render(): Equicord.UiNode {
            const override = overrides[activeSound] ?? defaults;
            return {
                type: "stack",
                children: [
                    { type: "select", id: "cs-sound", value: activeSound, options: soundOptions, action: "select" },
                    { type: "switch", id: "cs-enabled", label: "Enable override", value: override.enabled, action: "enabled" },
                    { type: "input", id: "cs-url", value: override.url, placeholder: "HTTPS audio URL", action: "url" },
                    { type: "input", id: "cs-volume", value: String(override.volume), placeholder: "Volume percent (0–200)", action: "volume" },
                    { type: "row", children: [
                        { type: "button", id: "cs-preview", label: "Preview", action: "preview" },
                        { type: "button", id: "cs-import", label: "Import", action: "import" },
                        { type: "button", id: "cs-export", label: "Export", action: "export" },
                        { type: "button", id: "cs-reset", label: "Reset All Overrides", variant: "danger", action: "reset" },
                    ] },
                ],
            };
        },
        onAction(action, value) {
            void performAction(action, value).catch(error => native.showToast?.(error.message, "warning"));
        },
    },
});

definePlugin({
    name: "CustomSounds",
    description: "Customize Discord's sounds.",
    tags: ["Customisation", "Notifications", "Voice"],
    authors: [
        { name: "ScattrdBlade", id: "678007540608532491" },
        { name: "TheKodeToad", id: "706152404072267788" },
    ],
    settings,

    start() {
        overrides = normalize(storage.get(OVERRIDES_KEY, {}));
        unregister = audio.registerProcessor("sounds", rewriteSound);
        syncRules();
    },

    stop() {
        previewPlayer?.delete();
        previewPlayer = undefined;
        unregister?.();
        unregister = undefined;
        heardUrls.clear();
        audio.clearRules();
    },

    commands: [{
        name: "customsound",
        description: "Set or clear a custom sound override",
        usage: "/customsound <set <sound> <https-url> [volume]|clear [sound]>",
        execute(ctx) {
            const [action, name, url, level] = ctx.args;
            if (action === "clear") {
                if (!name) save({});
                else save(Object.fromEntries(Object.entries(overrides).filter(([id]) => id !== name)));
                return { reply: name ? `Cleared the ${name} override.` : "Cleared all custom sound overrides." };
            }
            if (action !== "set" || !name || !url?.startsWith("https://")) return { reply: "Usage: /customsound set <sound> <https-url> [volume]" };
            const volume = level === undefined ? 100 : Number(level);
            if (!Number.isFinite(volume) || volume < 0 || volume > 200) return { reply: "Enter a volume from 0 to 200." };
            save({ ...overrides, [name]: { enabled: true, url, volume } });
            return { reply: `Custom sound override saved for "${name}".` };
        },
    }],
});
