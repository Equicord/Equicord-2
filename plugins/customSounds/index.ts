import { soundTypes } from "./sounds";

const { OptionType, definePlugin, definePluginSettings, storage, native, audio, files } = equicord;

const OVERRIDES_KEY = "soundOverrides";
const names = new Map(soundTypes.flatMap(sound => [sound.id, ...(sound.seasonal ?? [])].map(name => [name, sound] as const)));

interface Override {
    enabled: boolean;
    selectedSound: string;
    url: string;
    volume: number;
}

type Overrides = Record<string, Override>;

const defaults: Override = { enabled: false, selectedSound: "default", url: "", volume: 100 };
let overrides: Overrides = {};
let activeSound = "message1";
let searchQuery = "";
let unregister: (() => void) | undefined;
let previewPlayer: ReturnType<typeof audio.createPlayer> | undefined;
const heardUrls = new Map<string, string>();

const capitalizeWords = (str: string): string =>
    str.replace(/_/g, " ").replace(/\b\w/g, c => c.toUpperCase());

function normalize(raw: unknown): Overrides {
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
        throw new Error("Expected sound overrides keyed by sound ID or an { overrides: [...] } payload.");
    }
    const obj = raw as Record<string, any>;
    const results: [string, Override][] = [];

    // Support upstream export format: { overrides: [{ id, enabled, selectedSound, volume }] }
    if (Array.isArray(obj.overrides)) {
        for (const item of obj.overrides) {
            if (!item || typeof item !== "object" || typeof item.id !== "string" || !item.id.trim()) continue;
            const url = typeof item.url === "string" && item.url.startsWith("https://") ? item.url : "";
            const selectedSound = typeof item.selectedSound === "string" && item.selectedSound.trim()
                ? item.selectedSound.trim()
                : (url ? "custom" : "default");
            const volume = typeof item.volume === "number" && Number.isFinite(item.volume)
                ? Math.min(200, Math.max(0, item.volume))
                : 100;
            results.push([item.id, { enabled: item.enabled === true, selectedSound, url, volume }]);
        }
        return Object.fromEntries(results);
    }

    for (const [name, value] of Object.entries(obj)) {
        if (!name.trim()) continue;
        if (typeof value === "string" && value.startsWith("https://")) {
            results.push([name, { ...defaults, enabled: true, selectedSound: "custom", url: value }]);
        } else if (value && typeof value === "object") {
            const { enabled, selectedSound, url, volume } = value as Partial<Override>;
            const validUrl = typeof url === "string" && url.startsWith("https://") ? url : "";
            const resolvedSource = typeof selectedSound === "string" && selectedSound.trim()
                ? selectedSound.trim()
                : (validUrl ? "custom" : "default");
            results.push([name, {
                enabled: enabled === true,
                selectedSound: resolvedSource,
                url: validUrl,
                volume: typeof volume === "number" && Number.isFinite(volume) ? Math.min(200, Math.max(0, volume)) : 100,
            }]);
        }
    }
    return Object.fromEntries(results);
}

function syncRules(): void {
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

function save(next: Overrides): void {
    overrides = next;
    storage.set(OVERRIDES_KEY, overrides as unknown as Equicord.Json);
    syncRules();
}

function updateOverride(patch: Partial<Override>): void {
    save({ ...overrides, [activeSound]: { ...defaults, ...overrides[activeSound], ...patch } });
}

function resolveSoundpackTarget(pack: string, sound: (typeof soundTypes)[number], currentName: string): string {
    if (!pack) return currentName;
    if (pack === "classic") return sound.id;
    if (pack === "halloween") return sound.seasonal?.find(name => name.startsWith("halloween_")) ?? sound.id;
    if (pack === "winter_holiday") return sound.seasonal?.find(name => name.startsWith("winter_")) ?? sound.id;
    if (sound.id === "message1") {
        if (pack === "retro") return "bit_message1";
        if (pack === "bop") return "bop_message1";
        if (pack === "ducky") return "ducky_message1";
        if (pack === "lofi") return "lofi_message1";
        if (pack === "asmr") return "asmr_message1";
        if (pack === "discodo") return "discodo";
    }
    return currentName;
}

function rewriteSound({ url, volume }: { url: string; volume: number }) {
    const match = /\/([^/?#]+)\.[a-z0-9]+(?:[?#]|$)/i.exec(url);
    const sound = match && names.get(match[1]);
    if (!match || !sound) return;
    heardUrls.set(sound.id, url);

    const override = overrides[sound.id];
    if (override?.enabled) {
        const nextVolume = (override.volume / 100) * volume;
        if (override.selectedSound === "custom" && override.url) {
            return { url: override.url, volume: nextVolume };
        }
        if (override.selectedSound !== "default" && override.selectedSound !== "custom") {
            return { url: url.replace(`/${match[1]}.`, `/${override.selectedSound}.`), volume: nextVolume };
        }
        if (override.url) {
            return { url: override.url, volume: nextVolume };
        }
        return { url, volume: nextVolume };
    }

    const pack = settings.store.soundpack;
    const target = resolveSoundpackTarget(pack, sound, match[1]);
    if (target !== match[1]) return { url: url.replace(`/${match[1]}.`, `/${target}.`) };
}

async function performAction(action: string, value?: string): Promise<void> {
    switch (action) {
        case "search":
            searchQuery = value ?? "";
            break;
        case "select":
            if (value && names.has(value)) activeSound = value;
            break;
        case "enabled":
            updateOverride({ enabled: value === "true" });
            break;
        case "source":
            if (value) updateOverride({ selectedSound: value });
            break;
        case "url": {
            const url = value?.trim() ?? "";
            if (url && !url.startsWith("https://")) throw new Error("Use an HTTPS audio URL.");
            updateOverride({ url, selectedSound: url ? "custom" : "default" });
            break;
        }
        case "volume": {
            const volume = Number(value);
            if (!value?.trim() || !Number.isFinite(volume) || volume < 0 || volume > 200) {
                throw new Error("Enter a volume from 0 to 200.");
            }
            updateOverride({ volume });
            break;
        }
        case "preview": {
            const override = overrides[activeSound];
            const url = override?.url || heardUrls.get(activeSound);
            if (!url) throw new Error("Set a custom HTTPS URL or let the original sound play first.");
            previewPlayer?.delete();
            previewPlayer = audio.createPlayer(url, { volume: (override?.volume ?? 100) / 100 });
            previewPlayer.play();
            break;
        }
        case "stop":
            previewPlayer?.stop();
            break;
        case "import": {
            const contents = await files.pickJson();
            if (contents !== null) {
                save(normalize(JSON.parse(contents)));
                native.showToast?.("CustomSounds: overrides imported", "success");
            }
            break;
        }
        case "export": {
            const ok = await files.saveJson("customSounds-settings.json", JSON.stringify(overrides, null, 2));
            if (ok) native.showToast?.("CustomSounds: overrides exported", "success");
            break;
        }
        case "reset":
            save({});
            native.showToast?.("All sound overrides reset", "success");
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
            { label: "Retro (8-Bit)", value: "retro" },
            { label: "Bop", value: "bop" },
            { label: "Ducky", value: "ducky" },
            { label: "LoFi", value: "lofi" },
            { label: "ASMR", value: "asmr" },
            { label: "Halloween", value: "halloween" },
            { label: "Winter Holiday", value: "winter_holiday" },
            { label: "Discodo", value: "discodo" },
        ],
    },
    overrides: {
        type: OptionType.COMPONENT,
        description: "Custom sound overrides",
        render(): Equicord.UiNode {
            const q = searchQuery.trim().toLowerCase();
            const filtered = q
                ? soundTypes.filter(s => s.name.toLowerCase().includes(q) || s.id.toLowerCase().includes(q))
                : soundTypes;
            const visibleOptions = (filtered.length ? filtered : soundTypes).map(s => ({ label: s.name, value: s.id }));
            if (!visibleOptions.some(o => o.value === activeSound)) {
                activeSound = visibleOptions[0].value;
            }
            const sound = names.get(activeSound) ?? soundTypes[0];
            const override = overrides[activeSound] ?? defaults;
            const sourceOptions = [
                { label: "Default", value: "default" },
                ...(sound.seasonal?.map(id => ({ label: capitalizeWords(id), value: id })) ?? []),
                { label: "Custom URL", value: "custom" },
            ];
            return {
                type: "stack",
                gap: 8,
                children: [
                    { type: "input", id: "cs-search", value: searchQuery, placeholder: "Search sounds by name or ID", action: "search" },
                    { type: "select", id: "cs-sound", value: activeSound, options: visibleOptions, action: "select" },
                    { type: "switch", id: "cs-enabled", label: `Enable override for ${sound.name}`, value: override.enabled, action: "enabled" },
                    { type: "select", id: "cs-source", value: override.selectedSound, options: sourceOptions, disabled: !override.enabled, action: "source" },
                    { type: "input", id: "cs-url", value: override.url, placeholder: "HTTPS audio URL", action: "url" },
                    { type: "input", id: "cs-volume", value: String(override.volume), placeholder: "Volume percent (0–200)", action: "volume" },
                    {
                        type: "row",
                        gap: 8,
                        wrap: true,
                        children: [
                            { type: "button", id: "cs-preview", label: "Preview", icon: "icons/Play.svg", variant: "positive", action: "preview" },
                            { type: "button", id: "cs-stop", label: "Stop", icon: "icons/Stop.svg", variant: "secondary", action: "stop" },
                            { type: "button", id: "cs-import", label: "Import", icon: "icons/Upload.svg", variant: "primary", action: "import" },
                            { type: "button", id: "cs-export", label: "Export", icon: "icons/Download.svg", variant: "secondary", action: "export" },
                            { type: "button", id: "cs-reset", label: "Reset All", icon: "icons/Trash.svg", variant: "danger", action: "reset" },
                        ],
                    },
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
        try {
            overrides = normalize(storage.get(OVERRIDES_KEY, {}));
        } catch {
            overrides = {};
        }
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
            if (action !== "set" || !name || !url?.startsWith("https://")) {
                return { reply: "Usage: /customsound set <sound> <https-url> [volume]" };
            }
            const volume = level === undefined ? 100 : Number(level);
            if (!Number.isFinite(volume) || volume < 0 || volume > 200) {
                return { reply: "Enter a volume from 0 to 200." };
            }
            save({ ...overrides, [name]: { enabled: true, selectedSound: "custom", url, volume } });
            return { reply: `Custom sound override saved for "${name}".` };
        },
    }],
});
