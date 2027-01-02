import * as DataStore from "@api/DataStore";
import { addMessageAccessory, refreshMessageAccessories, removeMessageAccessory } from "@api/MessageAccessories";
import { definePluginSettings } from "@api/Settings";
import { MessageStore } from "@api/Stores";
import { type CodeSyntaxTheme, type CodeSyntaxToken, registerCodeSyntaxTheme, registerStyle, unregisterStyle } from "@api/Styles";
import { copyToClipboard } from "@utils/clipboard";
import { Devs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const SHIKI_REPO = "shikijs/textmate-grammars-themes";
const SHIKI_REPO_COMMIT = "bc5436518111d87ea58eb56d97b3f9bec30e6b83";
const shikiRepoTheme = (name: string) =>
    `https://cdn.jsdelivr.net/gh/${SHIKI_REPO}@${SHIKI_REPO_COMMIT}/packages/tm-themes/themes/${name}.json`;

const themes = {
    DarkPlus: shikiRepoTheme("dark-plus"),
    MaterialCandy: "https://raw.githubusercontent.com/millsp/material-candy/master/material-candy.json",
    Andromeeda: shikiRepoTheme("andromeeda"),
    AuroraX: shikiRepoTheme("aurora-x"),
    AyuDark: shikiRepoTheme("ayu-dark"),
    CatppuccinLatte: shikiRepoTheme("catppuccin-latte"),
    CatppuccinFrappe: shikiRepoTheme("catppuccin-frappe"),
    CatppuccinMacchiato: shikiRepoTheme("catppuccin-macchiato"),
    CatppuccinMocha: shikiRepoTheme("catppuccin-mocha"),
    DraculaSoft: shikiRepoTheme("dracula-soft"),
    Dracula: shikiRepoTheme("dracula"),
    EverforestDark: shikiRepoTheme("everforest-dark"),
    EverforestLight: shikiRepoTheme("everforest-light"),
    GithubDarkDefault: shikiRepoTheme("github-dark-default"),
    GithubDarkDimmed: shikiRepoTheme("github-dark-dimmed"),
    GithubDarkHighContrast: shikiRepoTheme("github-dark-high-contrast"),
    GithubDark: shikiRepoTheme("github-dark"),
    GithubLightDefault: shikiRepoTheme("github-light-default"),
    GithubLightHighContrast: shikiRepoTheme("github-light-high-contrast"),
    GithubLight: shikiRepoTheme("github-light"),
    GruvBoxDarkHard: shikiRepoTheme("gruvbox-dark-hard"),
    GruvBoxDarkMedium: shikiRepoTheme("gruvbox-dark-medium"),
    GruvBoxDarkSoft: shikiRepoTheme("gruvbox-dark-soft"),
    GruvBoxLightHard: shikiRepoTheme("gruvbox-light-hard"),
    GruvBoxLightMedium: shikiRepoTheme("gruvbox-light-medium"),
    GruvBoxLightSoft: shikiRepoTheme("gruvbox-light-soft"),
    Houston: shikiRepoTheme("houston"),
    KanagawaDragon: shikiRepoTheme("kanagawa-dragon"),
    KanagawaLotus: shikiRepoTheme("kanagawa-lotus"),
    KanagawaWave: shikiRepoTheme("kanagawa-wave"),
    LaserWave: shikiRepoTheme("laserwave"),
    LightPlus: shikiRepoTheme("light-plus"),
    MaterialDarker: shikiRepoTheme("material-theme-darker"),
    MaterialDefault: shikiRepoTheme("material-theme"),
    MaterialLighter: shikiRepoTheme("material-theme-lighter"),
    MaterialOcean: shikiRepoTheme("material-theme-ocean"),
    MaterialPalenight: shikiRepoTheme("material-theme-palenight"),
    MinDark: shikiRepoTheme("min-dark"),
    MinLight: shikiRepoTheme("min-light"),
    Monokai: shikiRepoTheme("monokai"),
    NightOwl: shikiRepoTheme("night-owl"),
    Nord: shikiRepoTheme("nord"),
    OneDarkPro: shikiRepoTheme("one-dark-pro"),
    OneLight: shikiRepoTheme("one-light"),
    Plastic: shikiRepoTheme("plastic"),
    Poimandres: shikiRepoTheme("poimandres"),
    Red: shikiRepoTheme("red"),
    RosePineDawn: shikiRepoTheme("rose-pine-dawn"),
    RosePineMoon: shikiRepoTheme("rose-pine-moon"),
    RosePine: shikiRepoTheme("rose-pine"),
    SlackDark: shikiRepoTheme("slack-dark"),
    SlackOchin: shikiRepoTheme("slack-ochin"),
    SnazzyLight: shikiRepoTheme("snazzy-light"),
    SolarizedDark: shikiRepoTheme("solarized-dark"),
    SolarizedLight: shikiRepoTheme("solarized-light"),
    Synthwave84: shikiRepoTheme("synthwave-84"),
    TokyoNight: shikiRepoTheme("tokyo-night"),
    Vesper: shikiRepoTheme("vesper"),
    VitesseBlack: shikiRepoTheme("vitesse-black"),
    VitesseDark: shikiRepoTheme("vitesse-dark"),
    VitesseLight: shikiRepoTheme("vitesse-light"),
} as const;

function pascalToTitle(name: string): string {
    return name.replace(/([a-z0-9])([A-Z])/g, "$1 $2");
}

const themeOptions = (Object.keys(themes) as (keyof typeof themes)[]).map(themeName => ({
    label: pascalToTitle(themeName),
    value: themes[themeName] as string,
    default: themes[themeName] === themes.DarkPlus,
}));

function isValidThemeUrl(value: string): boolean {
    if (!value) return true;
    try {
        const url = new URL(value);
        return url.protocol === "https:" && url.pathname.endsWith(".json");
    } catch {
        return false;
    }
}

function resolveThemeUrl(override?: { theme?: string; customTheme?: string; }): string {
    const custom = (override?.customTheme ?? settings.store.customTheme ?? "").trim();
    if (custom && isValidThemeUrl(custom)) return custom;
    const selected = (override?.theme ?? settings.store.theme ?? "").trim();
    if (selected.startsWith("https://")) return selected;
    if (selected) return shikiRepoTheme(selected);
    return themes.DarkPlus;
}

type SyntaxClass = Exclude<CodeSyntaxToken, "text-code" | "background-code">;

// TextMate scopes for each class Phoenix's native highlighter draws.
const SCOPES: Record<SyntaxClass, readonly string[]> = {
    addition: ["markup.inserted"],
    builtin: ["support.function", "support.class", "support.type", "support.constant", "constant.language"],
    comment: ["comment"],
    decorator: ["meta.decorator", "entity.name.function.decorator", "punctuation.decorator"],
    deletion: ["markup.deleted"],
    error: ["invalid"],
    escape: ["constant.character.escape"],
    keyword: ["keyword", "storage.type", "storage.modifier", "keyword.control"],
    namespace: ["entity.name.namespace", "entity.name.module"],
    number: ["constant.numeric"],
    operator: ["keyword.operator"],
    property: ["variable.other.property", "support.type.property-name", "meta.object-literal.key"],
    regexp: ["string.regexp"],
    string: ["string"],
    title: ["entity.name.function", "entity.name.type", "entity.name.class"],
    variable: ["variable"],
};

interface Palette {
    bg?: string;
    fg?: string;
    classes: Partial<Record<SyntaxClass, string>>;
}

function toRgb(value: unknown): string | undefined {
    if (typeof value !== "string") return;
    const hex = /^#([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/i.exec(value.trim())?.[1];
    if (!hex) return;
    const rgb = hex.length <= 4 ? hex.slice(0, 3).split("").map(c => c + c).join("") : hex.slice(0, 6);
    return `#${rgb.toLowerCase()}`;
}

// Pick the most specific plain selector for each scope, later rules winning ties like VS Code.
// Descendant and exclusion selectors are skipped rather than approximated.
function paletteFromTheme(json: any): Palette {
    const rules: { selector: string; color: string; }[] = [];
    for (const rule of Array.isArray(json?.tokenColors) ? json.tokenColors : []) {
        const color = toRgb(rule?.settings?.foreground);
        if (!color) continue;
        const scopes = Array.isArray(rule.scope) ? rule.scope : typeof rule.scope === "string" ? rule.scope.split(",") : [];
        for (const scope of scopes) {
            const selector = typeof scope === "string" ? scope.trim() : "";
            if (/^[\w.-]+$/.test(selector)) rules.push({ selector, color });
        }
    }
    const classes: Palette["classes"] = {};
    for (const [name, targets] of Object.entries(SCOPES) as [SyntaxClass, readonly string[]][]) {
        let best: { length: number; color: string; } | undefined;
        for (const target of targets) {
            for (const { selector, color } of rules) {
                if (target !== selector && !target.startsWith(selector + ".")) continue;
                if (!best || selector.length >= best.length) best = { length: selector.length, color };
            }
            if (best) break;
        }
        if (best) classes[name] = best.color;
    }
    const colors = json?.colors ?? {};
    return { bg: toRgb(colors["editor.background"]), fg: toRgb(colors["editor.foreground"]), classes };
}

const THEME_STYLE_ID = "shiki-codeblocks-theme";
const DEVICON_STYLE_ID = "shiki-codeblocks-devicon";
const DEVICON_CSS = `@import url("https://cdn.jsdelivr.net/gh/devicons/devicon@v2.17.0/devicon.min.css");`;
const THEME_CACHE_KEY = "shiki-theme-cache";
const themeCache = new Map<string, Palette>();
let running = false;
let loadSeq = 0;

function syncDeviconStyle(mode?: string): void {
    if (!running) return;
    const val = mode ?? settings.store.useDevIcon ?? "GREYSCALE";
    if (val === "DISABLED") {
        unregisterStyle(DEVICON_STYLE_ID);
    } else {
        registerStyle(DEVICON_STYLE_ID, DEVICON_CSS);
    }
}

function applyThemeStyle(palette: Palette, bgOpacityOverride?: number): void {
    if (!running) return;
    // Phoenix's highlighter takes opaque colors. A translucent background keeps the native one.
    const opacity = Number(bgOpacityOverride ?? settings.store.bgOpacity ?? 100);
    const theme: CodeSyntaxTheme = { ...palette.classes };
    if (palette.fg) theme["text-code"] = palette.fg;
    if (palette.bg && opacity >= 100) theme["background-code"] = palette.bg;
    if (!Object.keys(theme).length) {
        unregisterStyle(THEME_STYLE_ID);
        return;
    }
    registerCodeSyntaxTheme(THEME_STYLE_ID, theme);
}

async function loadAndApplyTheme(override?: { theme?: string; customTheme?: string; bgOpacity?: number; }): Promise<void> {
    if (!running) return;
    const seq = ++loadSeq;
    const url = resolveThemeUrl(override);
    const cached = themeCache.get(url);
    if (cached) {
        applyThemeStyle(cached, override?.bgOpacity);
        return;
    }

    const persisted = await DataStore.get<Record<string, Palette>>(THEME_CACHE_KEY);
    if (seq !== loadSeq || !running) return;
    // Entries cached before native syntax classes have no classes and are fetched again.
    if (persisted?.[url]?.classes) {
        themeCache.set(url, persisted[url]);
        applyThemeStyle(persisted[url], override?.bgOpacity);
        return;
    }

    try {
        const res = await fetch(url);
        if (!res.ok || seq !== loadSeq || !running) return;
        const json = await res.json<any>();
        if (seq !== loadSeq || !running) return;
        const palette = paletteFromTheme(json);
        themeCache.set(url, palette);
        const nextCache = { ...(persisted ?? {}), [url]: palette };
        void DataStore.set(THEME_CACHE_KEY, nextCache);
        applyThemeStyle(palette, override?.bgOpacity);
    } catch {
        // Offline or unreachable theme URL; fall back cleanly.
    }
}

const settings = definePluginSettings({
    theme: {
        type: OptionType.SELECT,
        description: "Default themes",
        options: themeOptions,
        onChange(value: string) {
            void loadAndApplyTheme({ theme: value });
        },
        disabled() { return !!this.store.customTheme; },
    },
    customTheme: {
        type: OptionType.STRING,
        description: "A link to a custom vscode theme",
        default: "",
        onChange(value: string) {
            void loadAndApplyTheme({ customTheme: value.trim() });
        },
        isValid(value: string) {
            if (!value) return true;
            if (!URL.canParse(value)) return "Must be a valid URL";
            return isValidThemeUrl(value.trim()) || "Must be a json file";
        },
        placeholder: themes.MaterialCandy,
    },
    tryDiscordHighlighter: {
        displayName: "Try Discord's highlighter",
        type: OptionType.SELECT,
        description: "Use the more lightweight default Discord highlighter and theme.",
        options: [
            { label: "Never", value: "NEVER" },
            { label: "Prefer Shiki instead of Discord's highlighter", value: "SECONDARY", default: true },
            { label: "Prefer Discord's highlighter instead of Shiki", value: "PRIMARY" },
            { label: "Always", value: "ALWAYS" },
        ],
    },
    ignoredLanguages: {
        type: OptionType.STRING,
        description: "Comma separated list of languages to leave to Discord's default codeblocks",
        default: "ansi",
        onChange: () => refreshMessageAccessories(),
    },
    useDevIcon: {
        type: OptionType.SELECT,
        description: "How to show language icons on codeblocks",
        options: [
            { label: "Disabled", value: "DISABLED" },
            { label: "Colorless", value: "GREYSCALE", default: true },
            { label: "Colored", value: "COLOR" },
        ],
        onChange(value: string) {
            syncDeviconStyle(value);
        },
    },
    bgOpacity: {
        type: OptionType.SLIDER,
        description: "Background opacity",
        markers: [0, 20, 40, 60, 80, 100],
        stickToMarkers: false,
        default: 100,
        onChange(value: number) {
            void loadAndApplyTheme({ bgOpacity: value });
        },
    },
});

const languageNames: Record<string, string> = {
    js: "JavaScript", javascript: "JavaScript", ts: "TypeScript", typescript: "TypeScript",
    py: "Python", python: "Python", rs: "Rust", rust: "Rust", cs: "C#", csharp: "C#",
    cpp: "C++", json: "JSON", css: "CSS", html: "HTML", sql: "SQL", sh: "Shell",
};

function codeBlocks(content: string) {
    if (!content.includes("```")) return [];
    const ignored = settings.store.ignoredLanguages.toLowerCase().split(",").map(lang => lang.trim());
    const blocks: { language: string; code: string; }[] = [];
    for (const match of content.matchAll(/(?<![\\`])(`{3,})(?!`)(?:([a-z0-9_+#.-]*)[ \t]*\r?\n)?([\s\S]*?)\1(?!`)/gi)) {
        const language = match[2]?.toLowerCase() || "";
        if (language && ignored.includes(language)) continue;
        const code = match[3].replace(/\r?\n$/, "");
        if (code) blocks.push({ language, code });
    }
    return blocks;
}

definePlugin({
    name: "ShikiCodeblocks",
    description: "Adds language labels and copy buttons for code blocks.",
    tags: ["Appearance", "Chat", "Customisation"],
    authors: [Devs.Vap],
    isVencord: true,
    settings,

    start() {
        running = true;
        addMessageAccessory("ShikiCodeblocks", ({ message }) => {
            const blocks = codeBlocks(message?.content ?? "");
            if (!blocks.length) return null;
            return {
                type: "row", wrap: true, gap: 6,
                children: blocks.map(({ language }, index) => {
                    const name = Object.hasOwn(languageNames, language) ? languageNames[language] : language || "Code";
                    return {
                        type: "button", id: `copy-code-${index}`, icon: "icons/Copy.svg", size: "small", variant: "secondary",
                        label: blocks.length > 1 ? `Copy ${name} (${index + 1})` : `Copy ${name}`, action: `copy:${index}`,
                    };
                }),
            };
        }, undefined, ({ action, channelId, messageId }) => {
            if (!channelId || !messageId || !action?.startsWith("copy:")) return;
            const message = MessageStore.getMessage(channelId, messageId);
            const block = codeBlocks(message?.content ?? "")[Number(action.slice(5))];
            if (!block) return;
            if (copyToClipboard?.(block.code)) showToast?.("Copied code", "success");
            else showToast?.("Could not copy code", "warning");
        });
        syncDeviconStyle();
        void loadAndApplyTheme();
    },

    stop() {
        running = false;
        removeMessageAccessory("ShikiCodeblocks");
        loadSeq++;
        unregisterStyle(THEME_STYLE_ID);
        unregisterStyle(DEVICON_STYLE_ID);
    },
});
