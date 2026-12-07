const { OptionType, definePlugin, definePluginSettings, styles, dataStore, native } = equicord;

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

function resolveThemeUrl(): string {
    const custom = settings.store.customTheme?.trim() ?? "";
    if (custom && isValidThemeUrl(custom)) return custom;
    const selected = settings.store.theme?.trim() ?? "";
    if (selected.startsWith("https://")) return selected;
    if (selected) return shikiRepoTheme(selected);
    return themes.DarkPlus;
}

function hexToRgba(hex: string, opacityPercent: number): string {
    const clean = hex.trim().replace(/^#/, "");
    const alpha = Math.max(0, Math.min(100, opacityPercent)) / 100;
    if (clean.length === 6 || clean.length === 8) {
        const r = parseInt(clean.slice(0, 2), 16);
        const g = parseInt(clean.slice(2, 4), 16);
        const b = parseInt(clean.slice(4, 6), 16);
        if (Number.isFinite(r) && Number.isFinite(g) && Number.isFinite(b)) {
            return `rgba(${r}, ${g}, ${b}, ${alpha.toFixed(2)})`;
        }
    }
    return hex;
}

const THEME_STYLE_ID = "shiki-codeblocks-theme";
const THEME_CACHE_KEY = "shiki-theme-cache";
const themeCache = new Map<string, { bg: string; fg: string; accent: string; }>();
let running = false;
let loadSeq = 0;

function applyThemeStyle(palette: { bg: string; fg: string; accent: string; }): void {
    if (!running) return;
    const opacity = Number(settings.store.bgOpacity ?? 100);
    const bg = hexToRgba(palette.bg, opacity);
    const css = [
        `:root {`,
        `  --shiki-bg: ${bg};`,
        `  --shiki-fg: ${palette.fg};`,
        `  --shiki-accent: ${palette.accent};`,
        `}`,
        `.shiki-root, pre code { background-color: ${bg}; color: ${palette.fg}; }`,
    ].join("\n");
    styles.register(THEME_STYLE_ID, css);
}

async function loadAndApplyTheme(): Promise<void> {
    if (!running) return;
    const seq = ++loadSeq;
    const url = resolveThemeUrl();
    const cached = themeCache.get(url);
    if (cached) {
        applyThemeStyle(cached);
        return;
    }

    const persisted = await dataStore.get<Record<string, { bg: string; fg: string; accent: string; }>>(THEME_CACHE_KEY);
    if (seq !== loadSeq || !running) return;
    if (persisted?.[url]) {
        themeCache.set(url, persisted[url]);
        applyThemeStyle(persisted[url]);
        return;
    }

    try {
        const res = await fetch(url);
        if (!res.ok || seq !== loadSeq || !running) return;
        const json = await res.json<any>();
        if (seq !== loadSeq || !running) return;
        const colors = json?.colors ?? {};
        const palette = {
            bg: String(colors["editor.background"] || "#1e1e1e"),
            fg: String(colors["editor.foreground"] || "#d4d4d4"),
            accent: String(colors["focusBorder"] || colors["textLink.foreground"] || "#007acc"),
        };
        themeCache.set(url, palette);
        const nextCache = { ...(persisted ?? {}), [url]: palette };
        void dataStore.set(THEME_CACHE_KEY, nextCache);
        applyThemeStyle(palette);
    } catch {
        // Offline or unreachable theme URL; fall back cleanly.
    }
}

const settings = definePluginSettings({
    theme: {
        type: OptionType.SELECT,
        description: "Default themes",
        options: themeOptions,
        onChange() {
            void loadAndApplyTheme();
        },
    },
    customTheme: {
        type: OptionType.STRING,
        description: "A link to a custom vscode theme",
        default: "",
        onChange(value: string) {
            const trimmed = value.trim();
            if (trimmed && !isValidThemeUrl(trimmed)) {
                native.showToast?.("ShikiCodeblocks: custom theme must be a valid https:// URL ending in .json", "warning");
                return;
            }
            void loadAndApplyTheme();
        },
    },
    tryDiscordHighlighter: {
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
    },
    useDevIcon: {
        type: OptionType.SELECT,
        description: "How to show language icons on codeblocks",
        options: [
            { label: "Disabled", value: "DISABLED" },
            { label: "Colorless", value: "GREYSCALE", default: true },
            { label: "Colored", value: "COLOR" },
        ],
    },
    bgOpacity: {
        type: OptionType.SLIDER,
        description: "Background opacity",
        markers: [0, 20, 40, 60, 80, 100],
        default: 100,
        onChange() {
            void loadAndApplyTheme();
        },
    },
});

definePlugin({
    name: "ShikiCodeblocks",
    description: "Brings vscode-style codeblocks into Discord, powered by Shiki",
    tags: ["Appearance", "Chat", "Customisation"],
    authors: [{ name: "Vap0r1ze", id: "454072114492866560" }],
    settings,

    start() {
        running = true;
        void loadAndApplyTheme();
    },

    stop() {
        running = false;
        loadSeq++;
        styles.unregister(THEME_STYLE_ID);
    },
});
